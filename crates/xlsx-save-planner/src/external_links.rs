//! Final-package external workbook link rewrites.
use super::{
    package::PackageEditor,
    state::PlannerState,
    xml::{
        JsonExt, escape_quot, find_attr_dq, find_cap, find_caps, parse_rels, regex, rels_path,
        remove_matches, remove_rel_by_id, replace_matches,
    },
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const EXT_PATS: [(&str, &str); 2] = [
    (r"'\[(\d+)\]((?:[^']|'')*)'", "'"),
    (r#"\[(\d+)\]([^\s!(),;"'^&*<>=+\-*/\[\]]+)"#, ""),
];
fn refs(body: &str) -> Result<HashSet<usize>, String> {
    let mut found = HashSet::new();
    for (pattern, _) in EXT_PATS {
        for cap in find_caps(body, pattern, 1)? {
            if let Ok(n) = cap.parse() {
                found.insert(n);
            }
        }
    }
    Ok(found)
}
fn broken_ref(body: &str, broken: &HashSet<usize>) -> Result<bool, String> {
    Ok(refs(body)?.iter().any(|n| broken.contains(n)))
}
fn renumber(body: &str, broken: &HashSet<usize>) -> Result<String, String> {
    let mut out = body.to_owned();
    for (pattern, q) in EXT_PATS {
        out = replace_matches(&out, pattern, |whole, g| {
            let n = g[0].unwrap_or("").parse::<usize>().unwrap_or(0);
            if broken.contains(&n) {
                return Ok(whole.into());
            }
            let next = n.saturating_sub(broken.iter().filter(|&&b| b < n).count());
            Ok(format!("{q}[{next}]{}{q}", g[1].unwrap_or("")))
        })?;
    }
    Ok(out)
}
fn literal(cell: &str) -> Result<String, String> {
    let opening = find_cap(cell, r"^<c\b([^>]*)>", 1)?.unwrap_or_default();
    let attrs = remove_matches(
        &remove_matches(&opening, r#"\s+t="[^"]*""#)?,
        r#"\s+cm="[^"]*""#,
    )?;
    let kind = find_attr_dq(cell, "t")?.unwrap_or_default();
    match find_cap(cell, r"<v\b[^>]*>([\s\S]*?)</v>", 1)? {
        None => Ok(format!("<c{attrs} t=\"e\"><v>#REF!</v></c>")),
        Some(value) if matches!(kind.as_str(), "str" | "s" | "inlineStr") => Ok(format!(
            "<c{attrs} t=\"inlineStr\"><is><t xml:space=\"preserve\">{value}</t></is></c>"
        )),
        Some(value) if matches!(kind.as_str(), "b" | "e") => {
            Ok(format!("<c{attrs} t=\"{kind}\"><v>{value}</v></c>"))
        }
        Some(value) if value.is_empty() => Ok(format!("<c{attrs} t=\"e\"><v>#REF!</v></c>")),
        Some(value) => Ok(format!("<c{attrs}><v>{value}</v></c>")),
    }
}
const FORMULA: &str = r"<(f|formula|formula1|formula2|xm:f)\b([^>]*)>([\s\S]*?)</\1>";
pub(super) fn sheet(xml: &str, broken: &HashSet<usize>) -> Result<String, String> {
    let mut shared = HashMap::new();
    for m in regex(r#"<f t="shared"[^>]*\bsi="(\d+)"[^>]*>([\s\S]*?)</f>"#)?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        shared.insert(
            m.get(1).unwrap_or("").to_owned(),
            m.get(2).unwrap_or("").to_owned(),
        );
    }
    for m in regex(r#"<f t="shared"[^>]*\bsi="(\d+)"[^>]*/>"#)?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        if let Some(body) = shared.get(m.get(1).unwrap_or(""))
            && broken_ref(body, broken)?
        {
            return Err("a shared formula references the link to break; re-enter that cell as a literal first (edit the formula, then break the link)".into());
        }
    }
    let transformed = replace_matches(
        xml,
        r"<c\b[^>]*?(?:/>|>(?:(?!</c>)[\s\S])*</c>)",
        |cell, _| {
            if !cell.ends_with("/>")
                && let Some(body) = find_cap(cell, r"<f\b[^>]*>([\s\S]*?)</f>", 1)?
                && broken_ref(&body, broken)?
            {
                return literal(cell);
            }
            Ok(cell.into())
        },
    )?;
    for m in regex(FORMULA)?.try_find_iter(&transformed) {
        let m = m.map_err(|e| e.to_string())?;
        if broken_ref(m.get(3).unwrap_or(""), broken)? {
            let location = match m.get(1).unwrap_or("") {
                "formula" => "a conditional-formatting rule",
                "f" => "a cell formula",
                "xm:f" => "an extension-list (x14) rule",
                _ => "a data-validation rule",
            };
            return Err(format!(
                "the sheet has {location} that references the external link to break; remove or rewrite that reference first"
            ));
        }
    }
    let mut rest = transformed.clone();
    for (p, r) in [
        (r"<is>[\s\S]*?</is>", "<is/>"),
        (r"<v\b[^>]*>[\s\S]*?</v>", ""),
        (r"<t\b[^>]*>[\s\S]*?</t>", ""),
        (FORMULA, ""),
    ] {
        rest = replace_matches(&rest, p, |_, _| Ok(r.into()))?;
    }
    if broken_ref(&rest, broken)? {
        return Err("the sheet references the external link to break outside cell formulas, conditional formatting and data validation; remove or rewrite that reference first".into());
    }
    replace_matches(&transformed, FORMULA, |whole, g| {
        let body = g[2].unwrap_or("");
        let next = renumber(body, broken)?;
        if body == next {
            Ok(whole.into())
        } else {
            let tag = g[0].unwrap_or("");
            Ok(format!("<{tag}{}>{next}</{tag}>", g[1].unwrap_or("")))
        }
    })
}
fn rewrite_tag_refs(
    xml: &str,
    tag: &str,
    broken: &HashSet<usize>,
    err: &str,
) -> Result<String, String> {
    replace_matches(
        xml,
        &format!(r"<{tag}\b([^>]*)>([\s\S]*?)</{tag}>"),
        |whole, g| {
            let body = g[1].unwrap_or("");
            if broken_ref(body, broken)? {
                return Err(err.into());
            }
            let next = renumber(body, broken)?;
            if next == body {
                Ok(whole.into())
            } else {
                Ok(format!("<{tag}{}>{next}</{tag}>", g[0].unwrap_or("")))
            }
        },
    )
}
pub(super) fn workbook(xml: &str, broken: &HashSet<usize>) -> Result<String, String> {
    rewrite_tag_refs(
        xml,
        "definedName",
        broken,
        "a defined name references the external link to break; rewrite or remove that name first",
    )
}
pub(super) fn chart(xml: &str, broken: &HashSet<usize>) -> Result<String, String> {
    rewrite_tag_refs(
        xml,
        "c:f",
        broken,
        "a chart range references the external link to break; remove the chart or rewrite its data range first",
    )
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    _state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(ops) = resolved.non_null("externalLinkOps") else {
        return Ok(());
    };
    const WP: &str = "xl/workbook.xml";
    const RP: &str = "xl/_rels/workbook.xml.rels";
    let (mut w, mut r) = ((*pkg.read_text(WP)?).clone(), (*pkg.read_text(RP)?).clone());
    let parsed_rels = parse_rels(&r)?;
    let mut links = Vec::new();
    for m in regex(r#"<externalReference\b[^>]*\br:id="([^"]+)""#)?.try_find_iter(&w) {
        let id = m
            .map_err(|e| e.to_string())?
            .get(1)
            .unwrap_or("")
            .to_owned();
        let part = parsed_rels
            .iter()
            .find(|rel| rel.id == id && rel.kind.ends_with("/externalLink"))
            .map(|rel| {
                rel.target
                    .strip_prefix('/')
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("xl/{}", rel.target))
            });
        links.push((id, part));
    }
    for item in ops.arr_or_empty("retargets") {
        let index = item.usize_f("index").unwrap_or(0);
        let part = links
            .get(index.wrapping_sub(1))
            .and_then(|v| v.1.as_ref())
            .ok_or_else(|| format!("no external link {index} to point at a new source"))?;
        let path = rels_path(part);
        let xml = pkg.read_text(&path)?;
        let target = escape_quot(item.req_str("target", "external link target missing")?);
        let mut changed = false;
        let next = replace_matches(
            &xml,
            r#"<Relationship\b[^>]*\bType="[^"]*/externalLinkPath"[^>]*>"#,
            |whole, _| {
                if changed {
                    return Ok(whole.into());
                }
                changed = true;
                if find_attr_dq(whole, "Target")?.is_some() {
                    replace_matches(whole, r#"\bTarget="[^"]*""#, |_, _| {
                        Ok(format!("Target=\"{target}\""))
                    })
                } else {
                    Ok(whole
                        .strip_suffix("/>")
                        .map(|s| format!("{s} Target=\"{target}\"/>"))
                        .unwrap_or_else(|| whole.into()))
                }
            },
        )?;
        if !changed {
            return Err(
                "the external link has no source-path relationship to point elsewhere".into(),
            );
        }
        pkg.write_touched(&path, next, touched)?;
    }
    let broken: HashSet<usize> = ops
        .arr_or_empty("broken")
        .iter()
        .map(|v| v.as_u64().unwrap_or(0) as usize)
        .collect();
    if broken.is_empty() {
        return Ok(());
    }
    let mut ordered: Vec<_> = broken.iter().copied().collect();
    ordered.sort_unstable();
    for n in ordered {
        let (id, part) = links
            .get(n.wrapping_sub(1))
            .and_then(|(id, p)| p.as_ref().map(|p| (id, p)))
            .ok_or_else(|| format!("no external link {n} to break"))?;
        w = replace_matches(&w, r"<externalReference\b[^>]*/>", |whole, _| {
            Ok(
                if find_attr_dq(whole, "r:id")?.as_deref() == Some(id.as_str()) {
                    String::new()
                } else {
                    whole.into()
                },
            )
        })?;
        r = remove_rel_by_id(&r, id)?;
        pkg.remove_part_with_override(part, false, touched)?;
    }
    if !w.contains("<externalReference ") && !w.contains("<externalReference/") {
        w = remove_matches(
            &w,
            r"<externalReferences\b[^>]*>[\s\S]*?</externalReferences>",
        )?;
    }
    w = workbook(&w, &broken)?;
    for path in pkg.paths()? {
        let parent = path.rsplit_once('/').map_or("", |p| p.0);
        if !path.ends_with(".xml") || !matches!(parent, "xl/worksheets" | "xl/charts") {
            continue;
        }
        let xml = pkg.read_text(&path)?;
        let next = if parent == "xl/worksheets" {
            sheet(&xml, &broken)?
        } else {
            chart(&xml, &broken)?
        };
        pkg.write_if_changed(&path, &xml, next, touched)?;
    }
    pkg.write_touched(WP, w, touched)?;
    pkg.write_touched(RP, r, touched)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_values_become_literals_and_survivors_renumber() {
        let b = HashSet::from([1]);
        let x=sheet(r#"<worksheet><c r="A1" t="str"><f>'[1]S'!A1</f><v>hello</v></c><c r="A2"><f>[2]S!A1</f><v>4</v></c></worksheet>"#,&b).unwrap();
        assert!(x.contains("t=\"inlineStr\""));
        assert!(x.contains("[1]S!A1"));
    }
    #[test]
    fn broken_defined_name_is_rejected() {
        assert!(workbook("<definedName>[1]S!A1</definedName>", &HashSet::from([1])).is_err());
    }
}
