//! Basic workbook snapshots and optimistic edits. The caller compares each
//! current cell against the expected state before requesting its patch.
use crate::{cells, structure::decode_cell_text, styles::attr, xml};
use file_parse::xlsx::workbook_decode_xml_entities as decode;
use jscompat::to_number;
use serde_json::{Value, json};

const CELL: &str = r"<c\b([^>]*?)(?:/>|>([\s\S]*?)</c>)";
const TEXT: &str = r"<(?:[^<>:/\s]+:)?t(?:\s[^>]*)?>([\s\S]*?)</(?:[^<>:/\s]+:)?t>";
const FORMULA: &str = r"<(?:[^<>:/\s]+:)?f(?:\s[^>]*[^/>])?>([\s\S]*?)</(?:[^<>:/\s]+:)?f>";
const VALUE: &str = r"<(?:[^<>:/\s]+:)?v(?:\s[^>]*)?>([\s\S]*?)</(?:[^<>:/\s]+:)?v>";

fn address(s: &str) -> Option<(usize, usize)> {
    let (row, col) = xml::parse_a1(s)?;
    if !(0..1_048_576).contains(&row)
        || !(0..16384).contains(&col)
        || s.trim_start_matches(|c: char| c.is_ascii_uppercase())
            .starts_with('0')
    {
        return None;
    }
    Some((row as usize, col as usize))
}
fn text(body: &str) -> Result<String, String> {
    let mut result = String::new();
    for m in xml::regex(TEXT)?.try_find_iter(body) {
        let m = m.map_err(|e| e.to_string())?;
        result.push_str(&decode_cell_text(m.get(1).unwrap_or_default()));
    }
    Ok(result)
}
pub(super) fn shared(xml: &str) -> Result<Value, String> {
    let mut result = Vec::new();
    for m in xml::regex(r"<si(?:\s[^>]*)?>([\s\S]*?)</si>")?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        result.push(Value::String(text(m.get(1).unwrap_or_default())?));
    }
    Ok(Value::Array(result))
}
fn shared_at(strings: &[Value], raw: &str) -> String {
    let i = to_number(raw);
    if i < 0.0 || i.fract() != 0.0 {
        return String::new();
    }
    strings
        .get(i as usize)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn state(
    addr: &str,
    kind: Option<&str>,
    body: &str,
    strings: Option<&[Value]>,
) -> Result<Value, String> {
    if let Some(f) = xml::find_cap(body, FORMULA, 1)? {
        return Ok(json!({"value":null,"formula":format!("={}",decode(&f))}));
    }
    let value = if kind == Some("inlineStr") {
        Value::String(if strings.is_none() {
            decode_cell_text(&xml::find_cap(body, TEXT, 1)?.unwrap_or_default())
        } else {
            text(body)?
        })
    } else if strings.is_none() && kind == Some("s") {
        return Err(format!(
            "Shared-string cell {addr} is not writable in this PoC."
        ));
    } else if let Some(raw) = xml::find_cap(body, VALUE, 1)? {
        match (kind, strings) {
            (Some("b"), _) => Value::Bool(raw == "1"),
            (Some("s"), Some(strings)) => Value::String(shared_at(strings, &raw)),
            (Some("str"), Some(_)) => Value::String(decode_cell_text(&raw)),
            _ => {
                let n = to_number(&raw);
                if n.is_finite() {
                    json!(n)
                } else if strings.is_none() {
                    return Err(format!("Cell {addr} has an unsupported numeric value."));
                } else {
                    Value::String(decode(&raw))
                }
            }
        }
    } else {
        Value::Null
    };
    Ok(json!({"value":value}))
}
pub(super) fn snapshot(xml: &str, strings: &[Value]) -> Result<Value, String> {
    let mut result = serde_json::Map::new();
    let mut budget = 64usize * 1024 * 1024;
    for cell in xml::regex(CELL)?.try_find_iter(xml) {
        let cell = cell.map_err(|e| e.to_string())?;
        let attrs = cell.get(1).unwrap_or_default();
        let Some(addr) = attr(attrs, "r").filter(|s| address(s).is_some()) else {
            continue;
        };
        let v = state(
            addr,
            attr(attrs, "t"),
            cell.get(2).unwrap_or_default(),
            Some(strings),
        )?;
        budget = budget
            .checked_sub(128 + v["value"].as_str().map_or(0, str::len))
            .ok_or("Workbook snapshot too large.")?;
        result.insert(addr.into(), v);
    }
    Ok(Value::Object(result))
}
// Only qualify freshly serialized tags. Their text and attributes have already
// been escaped, so every literal '<' introduces a tag.
fn qualify(fragment: String, anchor: &xml::Element) -> Result<String, String> {
    let Some((prefix, _)) = anchor.name.split_once(':') else {
        return Ok(fragment);
    };
    if prefix.len() > 1024 {
        return Err("Worksheet prefix too long.".into());
    }
    let mut out = String::new();
    for tag in fragment.split('<').skip(1) {
        out.push('<');
        let name = if let Some(rest) = tag.strip_prefix('/') {
            out.push('/');
            rest
        } else {
            tag
        };
        out.push_str(prefix);
        out.push(':');
        out.push_str(name);
    }
    Ok(out)
}

pub(super) fn edit(xml: &str, addr: &str, change: Option<&Value>) -> Result<Value, String> {
    let (row, _) = address(addr).ok_or_else(|| format!("Invalid cell address: {addr}"))?;
    let existing = xml::root_elements(xml, "c")?
        .into_iter()
        .find(|el| el.attribute("r") == Some(addr));
    if let Some(el) = &existing
        && el.close_start >= el.end
        && !xml
            .get(el.start..el.open_end)
            .is_some_and(|s| s.ends_with("/>"))
    {
        return Err("Invalid worksheet cell.".into());
    }
    let Some(change) = change else {
        return match existing {
            Some(el) => state(
                addr,
                el.attribute("t"),
                xml.get(el.open_end..el.close_start)
                    .ok_or("Invalid cell.")?,
                None,
            ),
            None => Ok(json!({"value":null})),
        };
    };
    let cell = cells::serialize_styled_cell(addr, change, None, None, None)?;
    if let Some(el) = existing {
        let cell = qualify(cell, &el)?;
        return Ok(Value::String(xml::splice(xml, el.start, el.end, &cell)));
    }
    if cell.is_empty() {
        return Ok(Value::String(xml.to_owned()));
    }
    let number = (row + 1).to_string();
    let rows = xml::root_elements(xml, "row")?;
    let (el, payload) = if let Some(el) = rows
        .into_iter()
        .find(|el| el.attribute("r") == Some(&number))
    {
        (el, cell)
    } else {
        let el =
            xml::first_element(xml, "sheetData")?.ok_or("Worksheet has no sheetData element.")?;
        (el, format!(r#"<row r="{number}">{cell}</row>"#))
    };
    let payload = qualify(payload, &el)?;
    if el.open_end == el.end {
        let opening = xml
            .get(el.start..el.open_end)
            .and_then(|s| s.strip_suffix("/>"))
            .ok_or("Invalid worksheet element.")?;
        return Ok(Value::String(xml::splice(
            xml,
            el.start,
            el.end,
            &format!("{opening}>{payload}</{}>", el.name),
        )));
    }
    if el.close_start >= el.end {
        return Err("Invalid worksheet element.".into());
    }
    Ok(Value::String(xml::insert_at(xml, el.close_start, &payload)))
}

pub(super) fn date_format(code: &str) -> Result<bool, String> {
    let mut bare = code.to_owned();
    for pattern in [r#""[^"]*""#, r"\[[^\]]*\]", r"\\."] {
        bare = xml::remove_matches(&bare, pattern)?;
    }
    Ok(bare.contains(['Y', 'y', 'M', 'm', 'D', 'd', 'H', 'h'])
        || (!bare.contains(['#', '0', '?', '@']) && bare.contains('s')))
}
pub(super) fn date_styles(xml: &str) -> Result<Value, String> {
    use crate::style_entries::resolved;
    let custom_section =
        xml::find_cap(xml, r"<numFmts\b[^>]*>([\s\S]*?)</numFmts>", 1)?.unwrap_or_default();
    let mut custom = std::collections::HashSet::new();
    for fmt in resolved(&custom_section, "numFmt") {
        if let Some(id) = attr(fmt, "numFmtId").and_then(|s| s.parse::<u64>().ok())
            && date_format(&decode(attr(fmt, "formatCode").unwrap_or_default()))?
        {
            custom.insert(id);
        }
    }
    let section =
        xml::find_cap(xml, r"<cellXfs\b[^>]*>([\s\S]*?)</cellXfs>", 1)?.unwrap_or_default();
    let mut dates = Vec::new();
    for (i, xf) in resolved(&section, "xf").iter().enumerate() {
        if let Some(id) = attr(xf, "numFmtId").and_then(|s| s.parse::<u64>().ok())
            && (matches!(id,14..=22|27..=36|45..=47|50..=58) || custom.contains(&id))
        {
            dates.push(i);
        }
    }
    Ok(json!(dates))
}
pub(super) fn serial(n: f64, date1904: bool) -> String {
    let days = if !date1904 && n < 60.0 { n + 1.0 } else { n };
    let epoch = if date1904 { 24107.0 } else { 25569.0 };
    let ms = (days * 86_400_000.0 + 0.5).floor() - epoch * 86_400_000.0;
    let Some(date) =
        chrono::DateTime::from_timestamp_millis(ms as i64).filter(|_| ms.abs() <= 8.64e15)
    else {
        return jscompat::number_to_string(n);
    };
    let day = date.format("%Y-%m-%d");
    let time = date.format("%H:%M:%S").to_string();
    if n < 1.0 {
        time
    } else if time == "00:00:00" {
        day.to_string()
    } else {
        format!("{day} {time}")
    }
}
pub(super) fn rows(
    xml: &str,
    strings: &[Value],
    dates: &[Value],
    date1904: bool,
) -> Result<Value, String> {
    let mut rows = Vec::new();
    let mut remaining = 64usize * 1024 * 1024;
    let date_styles: std::collections::HashSet<_> =
        dates.iter().filter_map(Value::as_u64).collect();
    let cell_pattern = xml::regex(CELL)?;
    for row in xml::regex(r"<row\b([^>]*?)(?:/>|>([\s\S]*?)</row>)")?.try_find_iter(xml) {
        let row = row.map_err(|e| e.to_string())?;
        let index = attr(row.get(1).unwrap_or_default(), "r")
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|i| i.checked_sub(1))
            .unwrap_or(rows.len() as u64);
        if index >= 1_048_576 {
            return Err("Row is outside the worksheet.".into());
        }
        let mut cells = Vec::new();
        for cell in cell_pattern.try_find_iter(row.get(2).unwrap_or_default()) {
            let cell = cell.map_err(|e| e.to_string())?;
            let attrs = cell.get(1).unwrap_or_default();
            let body = cell.get(2).unwrap_or_default();
            let col = if let Some(s) = attr(attrs, "r").filter(|s| !s.is_empty()) {
                let Some((_, c)) = address(&s.replace('$', "")) else {
                    continue;
                };
                c
            } else {
                cells.len()
            };
            if col >= 16384 {
                return Err("Column is outside the worksheet.".into());
            }
            let kind = attr(attrs, "t");
            let value = if kind == Some("inlineStr") {
                text(body)?
            } else if let Some(raw) = xml::find_cap(body, VALUE, 1)? {
                match kind {
                    Some("s") => shared_at(strings, &raw),
                    Some("b") => {
                        if raw == "1" {
                            "TRUE".into()
                        } else {
                            "FALSE".into()
                        }
                    }
                    _ => {
                        let text = decode_cell_text(&raw);
                        if matches!(kind, None | Some("n"))
                            && attr(attrs, "s")
                                .and_then(|s| s.parse::<u64>().ok())
                                .is_some_and(|id| date_styles.contains(&id))
                            && to_number(&text).is_finite()
                        {
                            serial(to_number(&text), date1904)
                        } else {
                            text
                        }
                    }
                }
            } else {
                String::new()
            };
            remaining = remaining
                .checked_sub(value.len() + 32 * (col + 1).saturating_sub(cells.len()))
                .ok_or("Worksheet text too large.")?;
            if col >= cells.len() {
                cells.resize_with(col, || Value::String(String::new()));
                cells.push(Value::String(value));
            } else if let Some(old) = cells.get_mut(col) {
                *old = Value::String(value);
            }
        }
        let index = index as usize;
        if index >= rows.len() {
            rows.resize_with(index, || Value::Array(Vec::new()));
            rows.push(Value::Array(cells));
        } else if let Some(old) = rows.get_mut(index) {
            *old = Value::Array(cells);
        }
    }
    Ok(Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_the_worksheet_prefix_and_skip_commented_cells() -> Result<(), String> {
        let xml = r#"<s:worksheet xmlns:s="urn:sheet"><s:sheetData><!--<s:c r="A1"/>--></s:sheetData></s:worksheet>"#;
        let inserted = edit(xml, "A1", Some(&json!({"value":7})))?;
        let row = r#"<s:row r="1"><s:c r="A1"><s:v>7</s:v></s:c></s:row>"#;
        assert_eq!(
            inserted,
            xml.replace("</s:sheetData>", &format!("{row}</s:sheetData>"))
        );
        assert_eq!(
            edit(inserted.as_str().ok_or("Expected XML")?, "A1", None)?["value"].as_f64(),
            Some(7.0)
        );
        let replaced = edit(
            inserted.as_str().ok_or("Expected XML")?,
            "A1",
            Some(&json!({"formula":"=B1"})),
        )?;
        assert_eq!(
            replaced,
            inserted
                .as_str()
                .ok_or("Expected XML")?
                .replace("<s:v>7</s:v>", "<s:f>B1</s:f>")
        );
        Ok(())
    }

    #[test]
    fn refuses_to_splice_an_unclosed_cell() {
        let xml =
            r#"<worksheet><sheetData><row r="1"><c r="A1"><v>7</v></row></sheetData></worksheet>"#;
        assert!(edit(xml, "A1", Some(&json!({"value":9}))).is_err());
    }
}
