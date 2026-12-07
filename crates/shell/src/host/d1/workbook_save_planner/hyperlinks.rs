//! Surgical worksheet hyperlink and relationship edits.
use super::{
    cells,
    package::PackageEditor,
    sheets,
    state::PlannerState,
    xml::{
        EMPTY_RELS, JsonExt, REL_NS, ensure_root_xmlns_r, escape_quot, find_cap, find_span,
        insert_before_or_end, parse_rels, regex, rels_path, replace_first, splice,
    },
};
use serde_json::Value;
use std::{collections::HashSet, sync::Arc};

fn apply_edits(
    xml: &str,
    rels: Option<&str>,
    edits: &[Value],
) -> Result<(String, Option<String>, bool), String> {
    let (mut xml, mut rels, mut changed) = (xml.to_owned(), rels.map(str::to_owned), false);
    for edit in edits {
        let address = cells::address(
            cells::coordinate(edit, "row")? + 1,
            cells::coordinate(edit, "column")?,
        );
        if let Some((a, b)) = find_span(
            &xml,
            &format!(r#"<hyperlink\b[^>]*?\bref="{address}"[^>]*/>"#),
        )? {
            let id = find_cap(&xml[a..b], r#"\br:id="([^"]+)""#, 1)?;
            xml = splice(&xml, a, b, "");
            if let (Some(id), Some(current)) = (id, rels.as_mut()) {
                let mut used = false;
                for m in regex(r#"<hyperlink\b[^>]*?\br:id="([^"]+)""#)?.try_find_iter(&xml) {
                    if m.map_err(|e| e.to_string())?.get(1) == Some(id.as_str()) {
                        used = true;
                        break;
                    }
                }
                if !used && let Some(rel) = parse_rels(current)?.into_iter().find(|r| r.id == id) {
                    *current = splice(current, rel.start, rel.end, "");
                    changed = true;
                }
            }
        }
        let Some(target) = edit.str_f("target") else {
            continue;
        };
        let element = if let Some(location) = target.strip_prefix('#') {
            format!(
                "<hyperlink ref=\"{address}\" location=\"{}\"/>",
                escape_quot(location)
            )
        } else {
            let current = rels.get_or_insert_with(|| EMPTY_RELS.into());
            let id = sheets::next_free_relationship_id(current);
            let rel = format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_NS}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
                escape_quot(target)
            );
            if current.contains("</Relationships>") {
                *current =
                    current.replacen("</Relationships>", &format!("{rel}</Relationships>"), 1);
            } else if let Some(m) = regex(r"<Relationships\b([^>]*)/>")?
                .try_exec(current)
                .map_err(|e| e.to_string())?
            {
                let replacement = format!(
                    "<Relationships{}>{rel}</Relationships>",
                    m.get(1).unwrap_or("")
                );
                *current = splice(current, m.start(), m.end(), &replacement);
            }
            changed = true;
            format!("<hyperlink ref=\"{address}\" r:id=\"{id}\"/>")
        };
        xml = if xml.contains("</hyperlinks>") {
            xml.replacen("</hyperlinks>", &format!("{element}</hyperlinks>"), 1)
        } else {
            insert_before_or_end(
                &xml,
                &format!("<hyperlinks>{element}</hyperlinks>"),
                r"<printOptions\b|<pageMargins\b|<pageSetup\b|<headerFooter\b|<rowBreaks\b|<colBreaks\b|<drawing\b|<legacyDrawing\b|<picture\b|<oleObjects\b|<tableParts\b|<extLst\b",
                "</worksheet>",
                "Worksheet has no closing element.",
            )?
        };
    }
    xml = replace_first(&xml, r"<hyperlinks>\s*<\/hyperlinks>", "")?;
    Ok((ensure_root_xmlns_r(&xml, REL_NS)?, rels, changed))
}
pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    request: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for item in request.arr_or_empty("hyperlinkEdits") {
        let Some(edits) = item.arr_f("edits").filter(|v| !v.is_empty()) else {
            continue;
        };
        let Some(sheet) = item.str_f("sheetName").and_then(|n| state.worksheet_mut(n)) else {
            continue;
        };
        if !sheet
            .path
            .strip_prefix("xl/worksheets/")
            .is_some_and(|p| !p.contains('/'))
        {
            continue;
        }
        let rel_path = rels_path(&sheet.path);
        let rels = pkg.read_optional(&rel_path)?;
        let (xml, next, changed) =
            apply_edits(&sheet.xml, rels.as_deref().map(String::as_str), edits)?;
        sheet.xml = Arc::new(xml);
        if changed && let Some(next) = next {
            pkg.upsert_touched(&rel_path, next, rels.is_some(), touched)?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_link_is_removed_and_internal_inserted() {
        let xml = "<worksheet><sheetData/><hyperlinks><hyperlink ref=\"A1\" r:id=\"rId1\"/></hyperlinks></worksheet>";
        let rel = "<Relationships><Relationship Id=\"rId1\" Target=\"x\"/></Relationships>";
        let (xml, rels, changed) = apply_edits(
            xml,
            Some(rel),
            &[serde_json::json!({"row":0,"column":0,"target":"#S!B2"})],
        )
        .unwrap();
        assert!(changed && xml.contains("location=\"S!B2\"") && !rels.unwrap().contains("rId1"));
    }
}
