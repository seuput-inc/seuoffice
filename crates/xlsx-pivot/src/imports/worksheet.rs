//! Minimal workbooks for CSV and HTML. The archive receives bounded row batches.
use super::{
    COLS, ROWS,
    csv::{numeric, quoted},
};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn cell_text(text: &str) -> String {
    let mut out = String::new();
    for (index, c) in text.char_indices() {
        let tail = text.as_bytes().get(index..).unwrap_or_default();
        if c == '_'
            && tail.get(1) == Some(&b'x')
            && tail.get(6) == Some(&b'_')
            && tail
                .get(2..6)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
        {
            out.push_str("_x005F_");
        } else if (c < ' ' && !matches!(c, '\n' | '\t')) || matches!(c, '\u{fffe}' | '\u{ffff}') {
            let _ = write!(out, "_x{:04X}_", c as u32);
        } else {
            out.push(c);
        }
    }
    escape(&out)
}

pub(super) fn address(row: usize, column: usize) -> String {
    let mut result = String::new();
    let mut value = column + 1;
    while value > 0 {
        value -= 1;
        result.insert(0, char::from(b'A' + (value % 26) as u8));
        value /= 26;
    }
    result.push_str(&(row + 1).to_string());
    result
}

fn corner(value: &str) -> Option<(usize, usize)> {
    let split = value.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = value.split_at(split);
    if letters.is_empty()
        || letters.len() > 3
        || !letters.bytes().all(|b| b.is_ascii_uppercase())
        || digits.starts_with('0')
    {
        return None;
    }
    let col = letters
        .bytes()
        .fold(0usize, |n, b| n * 26 + usize::from(b - b'A' + 1));
    let row = digits.parse::<usize>().ok()?;
    (row <= ROWS && col <= COLS).then_some((row, col))
}

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
pub(super) fn frame(shape: &Value, merges: &[Value]) -> Result<Value, String> {
    let mut columns = shape
        .get("columns")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let mut rows = shape
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    if rows > ROWS as u64 || columns > COLS as u64 || merges.len() > 1_000_000 {
        return Err("Worksheet exceeds grid limits.".into());
    }
    let mut end = String::from("</sheetData>");
    if !merges.is_empty() {
        let _ = write!(end, "<mergeCells count=\"{}\">", merges.len());
        for item in merges {
            let range = item.as_str().ok_or("Invalid merge reference.")?;
            let last = match range.split_once(':') {
                Some((start, last)) if corner(start).is_some() => last,
                _ => range,
            };
            let (r, c) = corner(last).ok_or("Invalid merge reference.")?;
            columns = columns.max(c as u64);
            rows = rows.max(r as u64);
            let _ = write!(end, "<mergeCell ref=\"{range}\"/>");
        }
        end.push_str("</mergeCells>");
    }
    end.push_str("</worksheet>");
    let last = address(rows as usize - 1, columns as usize - 1);
    let start = format!(
        r#"{DECL}<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:{last}"/><sheetData>"#
    );
    Ok(json!([start, end]))
}

pub(super) fn rows(batch: &[Value], offset: u64) -> Result<Value, String> {
    if offset.saturating_add(batch.len() as u64) > ROWS as u64 {
        return Err("Too many worksheet rows.".into());
    }
    let mut out = Vec::new();
    let mut size = 0;
    let mut columns = 1;
    for (i, row) in batch.iter().enumerate() {
        let values = row.as_array().ok_or("Invalid worksheet row.")?;
        if values.len() > COLS {
            return Err("Too many worksheet columns.".into());
        }
        let mut xml = String::new();
        for (col, cell) in values.iter().enumerate() {
            let Some(value) = cell.as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if value.len() > 16 * 1024 * 1024 || size > 64 * 1024 * 1024 {
                return Err("Worksheet batch too large.".into());
            }
            let row_id = offset as usize + i;
            columns = columns.max(col + 1);
            if xml.is_empty() {
                let _ = write!(xml, "<row r=\"{}\">", row_id + 1);
            }
            let reference = address(row_id, col);
            let start = xml.len();
            if numeric(value) {
                let number = jscompat::number_to_string(jscompat::to_number(value));
                let _ = write!(xml, r#"<c r="{reference}"><v>{number}</v></c>"#);
            } else {
                let text = cell_text(quoted(value).as_deref().unwrap_or(value));
                let _ = write!(
                    xml,
                    r#"<c r="{reference}" t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c>"#
                );
            }
            size += xml.len() - start;
        }
        if !xml.is_empty() {
            xml.push_str("</row>");
        }
        out.push(Value::String(xml));
    }
    Ok(Value::Object(serde_json::Map::from_iter([
        ("xml".into(), Value::Array(out)),
        ("columns".into(), Value::from(columns)),
    ])))
}

pub(super) fn workbook(names: &[Value]) -> Result<Value, String> {
    if names.is_empty() || names.len() > 16384 {
        return Err("Invalid worksheet count.".into());
    }
    let (mut overrides, mut sheets, mut rels) = (String::new(), String::new(), String::new());
    for (index, name) in names.iter().enumerate() {
        let name = escape(
            name.as_str()
                .filter(|s| {
                    s.len() <= 124
                        && !s.chars().any(|c| {
                            (c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
                                || matches!(c, '\u{fffe}' | '\u{ffff}')
                        })
                })
                .ok_or("Invalid sheet name.")?,
        );
        let i = index + 1;
        let _ = write!(
            overrides,
            r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        );
        let _ = write!(
            sheets,
            r#"<sheet name="{name}" sheetId="{i}" r:id="rId{i}"/>"#
        );
        let _ = write!(
            rels,
            r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#
        );
    }
    let theme = names.len() + 1;
    let styles = names.len() + 2;
    Ok(json!({
        "[Content_Types].xml": format!(r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}<Override PartName="/xl/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#),
        "_rels/.rels": format!(r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        "xl/workbook.xml": format!(r#"{DECL}<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheets}</sheets></workbook>"#),
        "xl/_rels/workbook.xml.rels": format!(r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId{theme}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/><Relationship Id="rId{styles}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#),
    }))
}
