//! Declarative worksheet data-validation serialization, including x14 rules.
use super::{
    state::PlannerState,
    styles,
    xml::{
        self, JsonExt, column_letters, escape_quot, escape_text, find_all_spans, find_span,
        insert_before_or_end, is_match, remove_empty_ext, splice,
    },
};
use chrono::NaiveDate;
use serde_json::{Map, Value};
use std::collections::HashSet;

const URI: &str = "{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}";
const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
const LEGACY_SECTION: &str =
    r"<dataValidations\b[^>]*>[\s\S]*?</dataValidations>|<dataValidations\b[^>]*/>";
const LEGACY_ENTRY: &str =
    r"<dataValidation\b[^>]*?/>|<dataValidation\b[^>]*>[\s\S]*?</dataValidation>";
const X14_SECTION: &str =
    r"<x14:dataValidations\b[^>]*>[\s\S]*?</x14:dataValidations>|<x14:dataValidations\b[^>]*/>";
const X14_ENTRY: &str =
    r"<x14:dataValidation\b[^>]*?/>|<x14:dataValidation\b[^>]*>[\s\S]*?</x14:dataValidation>";

fn escape_attr(s: &str) -> String {
    escape_quot(s).replace('\n', "&#10;")
}
pub(super) fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => jscompat::number_to_string(n.as_f64().unwrap_or(0.0)),
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}
pub(super) fn area(v: &Value, what: &str) -> Result<(i64, i64, i64, i64), String> {
    let err = || format!("A {what} range lies outside the worksheet grid.");
    let get = |key| v.i64_f(key).ok_or_else(err);
    let (r1, r2, c1, c2) = (
        get("startRow")?,
        get("endRow")?,
        get("startColumn")?,
        get("endColumn")?,
    );
    if r1 < 0 || c1 < 0 || r2 < r1 || c2 < c1 || r2 >= 1_048_576 || c2 >= 16_384 {
        return Err(err());
    }
    Ok((r1, r2, c1, c2))
}
pub(super) fn area_ref(v: &Value, what: &str) -> Result<String, String> {
    let (r1, r2, c1, c2) = area(v, what)?;
    let start = format!("{}{}", column_letters(c1), r1 + 1);
    if r1 == r2 && c1 == c2 {
        Ok(start)
    } else {
        Ok(format!("{start}:{}{}", column_letters(c2), r2 + 1))
    }
}
fn normalize_ref(s: &str) -> String {
    let s = s.replace('$', "");
    let Some((a, b)) = s.split_once(':') else {
        return s;
    };
    if a.chars().all(|c| c.is_ascii_uppercase()) && b.chars().all(|c| c.is_ascii_uppercase()) {
        return format!("{a}1:{b}1048576");
    }
    if a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()) {
        return format!("A{a}:XFD{b}");
    }
    if a == b {
        return a.into();
    }
    s
}
fn ranges(v: &Value) -> Result<Vec<String>, String> {
    let r = v
        .as_array()
        .ok_or("A data-validation rule has no ranges.")?;
    if r.is_empty() {
        return Err("A data-validation rule has no ranges.".into());
    }
    r.iter().map(|v| area_ref(v, "data-validation")).collect()
}
fn formula(kind: Option<&str>, raw: Option<&Value>) -> Result<Option<String>, String> {
    let Some(raw) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let text = js_string(raw);
    if text.is_empty() {
        return Ok(None);
    }
    if kind == Some("list") {
        return Ok(Some(if let Some(s) = text.strip_prefix('=') {
            s.into()
        } else {
            format!("\"{}\"", text.replace('"', "\"\""))
        }));
    }
    if kind == Some("date")
        && let Some(v) = date_serial(&text)?
    {
        return Ok(Some(jscompat::number_to_string(v)));
    }
    if kind == Some("time")
        && let Some(v) = time_fraction(&text)
    {
        return Ok(Some(jscompat::number_to_string(v)));
    }
    Ok(Some(text.strip_prefix('=').unwrap_or(&text).into()))
}
fn time_fraction(text: &str) -> Option<f64> {
    let raw = text.trim().split(':').collect::<Vec<_>>();
    if raw
        .iter()
        .any(|s| s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let parts = raw
        .iter()
        .map(|s| s.parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if !(parts.len() == 2 || parts.len() == 3)
        || parts[0] > 23
        || parts[1] > 59
        || parts.get(2).copied().unwrap_or(0) > 59
    {
        return None;
    }
    Some((parts[0] * 3600 + parts[1] * 60 + parts.get(2).copied().unwrap_or(0)) as f64 / 86400.0)
}
fn date_serial(text: &str) -> Result<Option<f64>, String> {
    let s = text.trim();
    let (date, time) = s
        .split_once(['T', ' '])
        .map_or((s, None), |(a, b)| (a, Some(b)));
    let pieces = date.split(['-', '/']).collect::<Vec<_>>();
    if pieces.len() != 3
        || pieces[0].len() != 4
        || pieces[1].len() > 2
        || pieces[2].len() > 2
        || pieces
            .iter()
            .any(|x| x.is_empty() || !x.chars().all(|c| c.is_ascii_digit()))
    {
        return Ok(None);
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        pieces[0].parse::<i32>(),
        pieces[1].parse::<u32>(),
        pieces[2].parse::<u32>(),
    ) else {
        return Ok(None);
    };
    if year < 1900 {
        return Err(format!(
            "Data-validation date \"{s}\" is before 1900, which Excel cannot store."
        ));
    }
    let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else {
        return Ok(None);
    };
    let fraction = match time {
        Some(t) if t == t.trim() => match time_fraction(t) {
            Some(x) => x,
            None => return Ok(None),
        },
        Some(_) => return Ok(None),
        None => 0.0,
    };
    let origin = NaiveDate::from_ymd_opt(1899, 12, 30).ok_or("Invalid date origin.")?;
    let mut days = date.signed_duration_since(origin).num_days();
    if days < 61 {
        days -= 1;
    }
    Ok(Some(days as f64 + fraction))
}
struct Prepared {
    refs: Vec<String>,
    kind: Option<String>,
    rule: Map<String, Value>,
    f1: Option<String>,
    f2: Option<String>,
    x14: bool,
}
fn prepare(wire: &Value) -> Result<Prepared, String> {
    let refs = ranges(wire.get("ranges").unwrap_or(&Value::Null))?;
    let mut rule = wire
        .get("rule")
        .and_then(Value::as_object)
        .cloned()
        .ok_or("Invalid data-validation rule.")?;
    let mut kind = rule
        .get("type")
        .filter(|v| !v.is_null())
        .map(js_string)
        .unwrap_or_default();
    if kind == "listMultiple" {
        return Err("Multi-select list rules are Univer-only and cannot be saved to xlsx — delete the rule before saving.".into());
    }
    if kind == "checkbox" {
        let pair = |k: &str, d: &str| {
            rule.get(k)
                .filter(|v| v.as_str() != Some(""))
                .map(js_string)
                .unwrap_or_else(|| d.into())
        };
        let pair = format!("{},{}", pair("formula1", "1"), pair("formula2", "0"));
        rule.insert("formula1".into(), Value::String(pair));
        rule.remove("formula2");
        rule.remove("operator");
        kind = "list".into();
    }
    let kind = if kind == "any" || kind == "none" {
        None
    } else {
        Some(kind)
    };
    if let Some(t) = &kind
        && !matches!(
            t.as_str(),
            "whole" | "decimal" | "list" | "date" | "time" | "textLength" | "custom"
        )
    {
        return Err(format!("Unsupported data-validation type \"{t}\"."));
    }
    if let Some(op) = rule
        .get("operator")
        .map(js_string)
        .filter(|s| !s.is_empty())
        && !matches!(
            op.as_str(),
            "between"
                | "notBetween"
                | "equal"
                | "notEqual"
                | "greaterThan"
                | "greaterThanOrEqual"
                | "lessThan"
                | "lessThanOrEqual"
        )
    {
        return Err(format!("Unsupported data-validation operator \"{op}\"."));
    }
    error_style(rule.get("errorStyle"))?;
    let f1 = formula(kind.as_deref(), rule.get("formula1"))?;
    let f2 = formula(kind.as_deref(), rule.get("formula2"))?;
    let qualified = |f: &Option<String>| -> Result<bool, String> {
        let Some(f) = f else { return Ok(false) };
        is_match(
            f,
            r"(?:^|[^A-Za-z0-9_.])(?:'[^']+'|[A-Za-z_][A-Za-z0-9_.]*)(?::(?:'[^']+'|[A-Za-z_][A-Za-z0-9_.]*))?!",
        )
    };
    let x14 = if kind.as_deref() == Some("list") {
        rule.get("formula1")
            .map(js_string)
            .is_some_and(|s| s.starts_with('='))
            && qualified(&f1)?
    } else {
        qualified(&f1)? || qualified(&f2)?
    };
    Ok(Prepared {
        refs,
        kind,
        rule,
        f1,
        f2,
        x14,
    })
}
fn error_style(v: Option<&Value>) -> Result<Option<&'static str>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        value => Some(jscompat::to_number(&js_string(value))),
    };
    match n {
        Some(0.0) => Ok(Some("information")),
        Some(1.0) => Ok(None),
        Some(2.0) => Ok(Some("warning")),
        _ => Err(format!(
            "Unsupported data-validation error style \"{}\".",
            js_string(v)
        )),
    }
}
fn attributes(p: &Prepared) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    if let Some(t) = &p.kind {
        out.push(format!("type=\"{t}\""));
    }
    if let Some(op) = p
        .rule
        .get("operator")
        .map(js_string)
        .filter(|s| !s.is_empty() && s != "between")
        && p.kind
            .as_deref()
            .is_some_and(|t| t != "list" && t != "custom")
    {
        out.push(format!("operator=\"{op}\""));
    }
    for (key, attr) in [
        ("allowBlank", "allowBlank"),
        ("showInputMessage", "showInputMessage"),
        ("showErrorMessage", "showErrorMessage"),
    ] {
        if p.rule.get(key) == Some(&Value::Bool(true)) {
            out.push(format!("{attr}=\"1\""));
        }
    }
    if p.kind.as_deref() == Some("list") && p.rule.get("showDropDown") == Some(&Value::Bool(false))
    {
        let at = usize::from(p.rule.get("allowBlank") == Some(&Value::Bool(true)))
            + usize::from(p.kind.is_some());
        out.insert(at.min(out.len()), "showDropDown=\"1\"".into());
    }
    if let Some(style) = error_style(p.rule.get("errorStyle"))? {
        out.push(format!("errorStyle=\"{style}\""));
    }
    for key in ["errorTitle", "error", "promptTitle", "prompt"] {
        if let Some(s) = p
            .rule
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            out.push(format!("{key}=\"{}\"", escape_attr(s)));
        }
    }
    Ok(out)
}
fn entry(p: &Prepared) -> Result<String, String> {
    let mut attrs = attributes(p)?;
    let mut body = String::new();
    for (name, f) in [("formula1", &p.f1), ("formula2", &p.f2)] {
        if let Some(f) = f {
            let escaped = escape_text(f);
            if p.x14 {
                body.push_str(&format!("<x14:{name}><xm:f>{escaped}</xm:f></x14:{name}>"));
            } else {
                body.push_str(&format!("<{name}>{escaped}</{name}>"));
            }
        }
    }
    let refs = p.refs.join(" ");
    if p.x14 {
        return Ok(format!(
            "<x14:dataValidation {}>{body}<xm:sqref>{refs}</xm:sqref></x14:dataValidation>",
            attrs.join(" ")
        ));
    }
    attrs.push(format!("sqref=\"{refs}\""));
    Ok(if body.is_empty() {
        format!("<dataValidation {}/>", attrs.join(" "))
    } else {
        format!(
            "<dataValidation {}>{body}</dataValidation>",
            attrs.join(" ")
        )
    })
}
fn replace_sqref(entry: &str, refs: &[&str], x14: bool) -> Result<String, String> {
    if x14 {
        let start = entry
            .find("<xm:sqref>")
            .ok_or("Invalid x14 validation range.")?
            + "<xm:sqref>".len();
        let end = entry[start..]
            .find("</xm:sqref>")
            .ok_or("Invalid x14 validation range.")?
            + start;
        Ok(splice(entry, start, end, &refs.join(" ")))
    } else {
        let (start, end) =
            find_span(entry, r#"\bsqref="[^"]*""#)?.ok_or("Invalid validation range.")?;
        Ok(splice(
            entry,
            start,
            end,
            &format!("sqref=\"{}\"", refs.join(" ")),
        ))
    }
}
fn insert_legacy(xml: &str, body: &str) -> Result<String, String> {
    insert_before_or_end(
        xml,
        body,
        r"<hyperlinks\b|<printOptions\b|<pageMargins\b|<pageSetup\b|<headerFooter\b|<rowBreaks\b|<colBreaks\b|<drawing\b|<legacyDrawing\b|<picture\b|<oleObjects\b|<tableParts\b|<extLst\b",
        "</worksheet>",
        "Worksheet has no closing element.",
    )
}
fn reconcile_x14(xml: &str, entries: &[String]) -> Result<String, String> {
    let mut out = xml.to_owned();
    for (start, end) in find_all_spans(xml, X14_SECTION)?.into_iter().rev() {
        let containing = xml::root_elements(&out, "ext")?
            .into_iter()
            .rfind(|e| e.start < start && e.end >= end);
        out.replace_range(start..end, "");
        if let Some(ext) = containing {
            let delta = end - start;
            if !out[ext.open_end..ext.close_start - delta].contains('<') {
                out = remove_empty_ext(&out, ext.start, ext.end - delta)?;
            }
        }
    }
    if entries.is_empty() {
        return Ok(out);
    }
    let block = format!(
        "<x14:dataValidations xmlns:x14=\"{X14}\" xmlns:xm=\"{XM}\" count=\"{}\">{}</x14:dataValidations>",
        entries.len(),
        entries.concat()
    );
    let ext = format!("<ext uri=\"{URI}\" xmlns:x14=\"{X14}\">{block}</ext>");
    if let Some(existing) = xml::root_elements(&out, "ext")?.into_iter().find(|e| {
        e.attribute("uri")
            .is_some_and(|v| v.eq_ignore_ascii_case(URI))
    }) {
        if existing.close_start == existing.end {
            out.replace_range(existing.start..existing.end, &ext);
        } else {
            out.insert_str(existing.close_start, &block);
        }
        return Ok(out);
    }
    let data_end = out.rfind("</sheetData>").unwrap_or(0);
    if let Some(list) = xml::root_elements(&out, "extLst")?
        .into_iter()
        .rev()
        .find(|e| e.start > data_end)
    {
        if list.close_start == list.end {
            out.replace_range(list.start..list.end, &format!("<extLst>{ext}</extLst>"));
        } else {
            out.insert_str(list.close_start, &ext);
        }
        return Ok(out);
    }
    let at = out
        .rfind("</worksheet>")
        .ok_or("Worksheet has no closing element.")?;
    out.insert_str(at, &format!("<extLst>{ext}</extLst>"));
    Ok(out)
}
fn filter_existing(
    item: &str,
    sqref: &str,
    claimed: &HashSet<String>,
    x14: bool,
) -> Result<Option<String>, String> {
    let refs: Vec<_> = sqref.split_whitespace().collect();
    let keep: Vec<_> = refs
        .iter()
        .copied()
        .filter(|r| !claimed.contains(&normalize_ref(r)))
        .collect();
    if keep.is_empty() {
        Ok(None)
    } else if keep.len() == refs.len() {
        Ok(Some(item.to_owned()))
    } else {
        Ok(Some(replace_sqref(item, &keep, x14)?))
    }
}
fn apply_rules(
    xml: &str,
    rules: &[Value],
    append: bool,
    remove: &[Value],
) -> Result<String, String> {
    let prepared = rules.iter().map(prepare).collect::<Result<Vec<_>, _>>()?;
    let mut claimed = HashSet::new();
    if append {
        for p in &prepared {
            claimed.extend(p.refs.iter().map(|r| normalize_ref(r)));
        }
        for r in remove {
            claimed.insert(normalize_ref(&area_ref(r, "data-validation")?));
        }
    }
    let sections = find_all_spans(xml, LEGACY_SECTION)?;
    let section = sections.first().copied();
    let (mut legacy, mut x14) = (Vec::new(), Vec::new());
    if append {
        if let Some((s, e)) = section {
            for (a, b) in find_all_spans(&xml[s..e], LEGACY_ENTRY)? {
                let item = &xml[s + a..s + b];
                if let Some(kept) = filter_existing(
                    item,
                    styles::attr(item, "sqref").unwrap_or(""),
                    &claimed,
                    false,
                )? {
                    legacy.push(kept);
                }
            }
        }
        for (s, e) in find_all_spans(xml, X14_ENTRY)? {
            let item = &xml[s..e];
            let sqref = item
                .split_once("<xm:sqref>")
                .and_then(|(_, tail)| tail.split_once("</xm:sqref>"))
                .map_or("", |(v, _)| v);
            if let Some(kept) = filter_existing(item, sqref, &claimed, true)? {
                x14.push(kept);
            }
        }
    }
    for p in &prepared {
        if p.x14 {
            x14.push(entry(p)?);
        } else {
            legacy.push(entry(p)?);
        }
    }
    let block = (!legacy.is_empty()).then(|| {
        format!(
            "<dataValidations count=\"{}\">{}</dataValidations>",
            legacy.len(),
            legacy.concat()
        )
    });
    let mut out = xml.to_owned();
    if append && let Some((s, e)) = section {
        out.replace_range(s..e, block.as_deref().unwrap_or(""));
    } else {
        if !append {
            for (s, e) in sections.into_iter().rev() {
                out.replace_range(s..e, "");
            }
        }
        if let Some(b) = &block {
            out = insert_legacy(&out, b)?;
        }
    }
    reconcile_x14(&out, &x14)
}
pub(super) fn apply(state: &mut PlannerState, resolved: &Value) -> Result<(), String> {
    state.patch_sheets(
        resolved,
        "dvStates",
        Some("Data validation needs sheetName."),
        |xml, item| {
            let rules = item.req_arr("rules", "Data-validation rules are missing.")?;
            apply_rules(
                xml,
                rules,
                item.is_true("append"),
                item.arr_or_empty("remove"),
            )
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rewrites_and_reranges_validation() {
        let xml = "<worksheet><sheetData/><dataValidations count=\"1\"><dataValidation type=\"whole\" sqref=\"A1 B2\"/></dataValidations><pageMargins/></worksheet>";
        let r = json!([{"ranges":[{"startRow":0,"endRow":0,"startColumn":0,"endColumn":0}],"rule":{"type":"list","formula1":"one,two"}}]);
        let out = apply_rules(xml, r.as_array().unwrap(), true, &[]).unwrap();
        assert!(out.contains("sqref=\"B2\""));
        assert!(out.contains("<formula1>\"one,two\"</formula1>"));
        assert!(out.find("dataValidations").unwrap() < out.find("pageMargins").unwrap());
    }
    #[test]
    fn cross_sheet_rules_use_the_validation_extension() {
        let r = json!([{"ranges":[{"startRow":0,"endRow":0,"startColumn":0,"endColumn":0}],"rule":{"type":"list","formula1":"='Other'!A1:A3"}}]);
        let out = apply_rules(
            "<worksheet><sheetData/></worksheet>",
            r.as_array().unwrap(),
            false,
            &[],
        )
        .unwrap();
        assert!(out.contains(URI));
        assert!(out.contains("<xm:f>'Other'!A1:A3</xm:f>"));
        assert!(!out.contains("<dataValidations "));
    }
    #[test]
    fn date_and_time_values_follow_excel_serials() {
        assert_eq!(date_serial("1900-01-01").unwrap(), Some(1.0));
        assert_eq!(date_serial("1900-03-01").unwrap(), Some(61.0));
        assert_eq!(time_fraction("12:00"), Some(0.5));
        assert!(date_serial("1899-12-31").is_err());
        assert_eq!(date_serial("2024-02-30").unwrap(), None);
    }
    #[test]
    fn append_removes_only_claimed_x14_ranges() {
        let xml = format!(
            "<worksheet><sheetData/><extLst><ext uri=\"{URI}\"><x14:dataValidations><x14:dataValidation><xm:sqref>A1 B2</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst></worksheet>"
        );
        let remove = json!([{"startRow":0,"endRow":0,"startColumn":0,"endColumn":0}]);
        let out = apply_rules(&xml, &[], true, remove.as_array().unwrap()).unwrap();
        assert!(out.contains("<xm:sqref>B2</xm:sqref>"));
        assert!(out.contains(URI));
    }
}
