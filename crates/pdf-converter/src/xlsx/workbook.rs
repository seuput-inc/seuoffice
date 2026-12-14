use super::*;
use jscompat::number_to_string;
use std::collections::BTreeMap;

pub fn label(mut n: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    name
}
pub(super) fn address(row: usize, col: usize) -> String {
    format!("{}{}", label(col), row + 1)
}
fn valid(s: &str) -> bool {
    let letters = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&letters) {
        return false;
    }
    let (col, row) = s.split_at(letters);
    let col = col.bytes().fold(0usize, |n, c| {
        n * 26 + usize::from(c.to_ascii_uppercase() - 64)
    });
    col <= 16384 && !row.starts_with(['0', '+']) && row.parse::<usize>().is_ok_and(|r| r <= 1048576)
}
fn truncate(s: &mut String, max: usize) -> bool {
    let mut n = 0;
    let before = s.len();
    s.retain(|c| {
        n += c.len_utf16();
        n <= max
    });
    before != s.len()
}
fn index(v: &Value, limit: usize) -> Option<usize> {
    let n = v.as_f64()?;
    (n >= 0. && n < limit as f64 && n.fract() == 0.).then_some(n as usize)
}
pub fn normalize(sheet: &mut Value) -> Vec<String> {
    let mut dropped = false;
    let mut cut = false;
    let mut feeds = false;
    let mut headers = false;
    let mut widths = false;
    let mut heights = false;
    let mut invalid = false;
    let mut merges = false;
    if let Some(cells) = sheet.get_mut("cells").and_then(Value::as_array_mut) {
        cells.retain_mut(|cell| {
            if index(&cell["row"], 1048576).is_none()
                || index(&cell["col"], 16384).is_none()
                || (cell["value"]["kind"] == "number" && !cell["value"]["value"].is_number())
            {
                dropped = true;
                return false;
            }
            if cell["value"]["kind"] == "text"
                && let Some(Value::String(s)) = cell.pointer_mut("/value/text")
            {
                cut |= truncate(s, 32767);
                let mut count = 0;
                s.retain(|c| {
                    if c != '\n' {
                        return true;
                    }
                    count += 1;
                    feeds |= count > 253;
                    count <= 253
                });
            }
            true
        })
    }
    if let Some(cols) = sheet.get_mut("colWidths").and_then(Value::as_array_mut) {
        widths = cols.len() > 16384;
        cols.truncate(16384);
        for w in cols {
            if let Some(n) = w.as_f64() {
                let bounded = n.clamp(0., 255.);
                widths |= bounded != n;
                *w = json!(bounded)
            } else if !w.is_null() {
                widths = true;
                *w = Value::Null
            }
        }
    }
    if let Some(rows) = sheet.get_mut("rowHeightsPt").and_then(Value::as_array_mut) {
        rows.retain_mut(|pair| {
            let Some((_, n)) = pair
                .get(0)
                .and_then(|v| index(v, 1048576))
                .zip(pair.get(1).and_then(Value::as_f64))
            else {
                invalid = true;
                return false;
            };
            let bounded = n.clamp(0., 409.);
            heights |= n != bounded;
            if let Some(h) = pair.get_mut(1) {
                *h = json!(bounded)
            }
            true
        });
    }
    if let Some(items) = sheet.get_mut("merges").and_then(Value::as_array_mut) {
        items.retain(|m| {
            let ok = m
                .as_str()
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(a, b)| valid(a) && valid(b));
            merges |= !ok;
            ok
        })
    }
    for path in ["/headerFooter/oddHeader", "/headerFooter/oddFooter"] {
        if let Some(Value::String(s)) = sheet.pointer_mut(path) {
            headers |= truncate(s, 255)
        }
    }
    [
        (
            dropped,
            "dropped cells outside the 1048576-row by 16384-column worksheet",
        ),
        (cut, "truncated cell text to 32767 characters"),
        (feeds, "removed cell line feeds beyond 253"),
        (headers, "truncated header/footer text to 255 characters"),
        (widths, "clamped column widths to 255 characters"),
        (
            invalid,
            "dropped row heights outside the 1048576-row worksheet",
        ),
        (heights, "clamped row heights to 409 points"),
        (
            merges,
            "dropped merges outside the 1048576-row by 16384-column worksheet",
        ),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, s)| format!("Excel limits: {s}"))
    .collect()
}
fn fixed(n: f64) -> String {
    // Exact half-cent ties in binary have a denominator of eight.
    let v = if (n * 8.).fract() == 0. {
        (n * 100.).round() / 100.
    } else {
        format!("{n:.2}").parse().unwrap_or(n)
    };
    number_to_string(v)
}
pub fn worksheet(sheet: &Value) -> Result<String, String> {
    let mut rows: BTreeMap<usize, Vec<(usize, &Value)>> = BTreeMap::new();
    let mut max_col = 0;
    for c in sheet["cells"].as_array().into_iter().flatten() {
        let row = index(&c["row"], 1048576).ok_or("Invalid row")?;
        let col = index(&c["col"], 16384).ok_or("Invalid column")?;
        max_col = max_col.max(col);
        rows.entry(row).or_default().push((col, c))
    }
    let heights: BTreeMap<_, _> = sheet["rowHeightsPt"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((index(p.get(0)?, 1048576)?, p.get(1)?.as_f64()?)))
        .collect();
    let mut cols = String::new();
    for (i, width) in sheet["colWidths"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(v) = width.as_f64() {
            max_col = max_col.max(i);
            let n = i + 1;
            cols += &format!(
                r#"<col min="{n}" max="{n}" width="{}" customWidth="1"/>"#,
                fixed(v)
            );
        }
    }
    let dim = address(rows.keys().next_back().copied().unwrap_or(0), max_col);
    let mut xml = format!(r#"{DECL}<worksheet xmlns="{MAIN}"><dimension ref="A1:{dim}"/>"#);
    if !cols.is_empty() {
        xml += &format!("<cols>{cols}</cols>")
    }
    xml += "<sheetData>";
    for (row, mut cells) in rows {
        xml += &format!(r#"<row r="{}""#, row + 1);
        if let Some(h) = heights.get(&row) {
            xml += &format!(r#" ht="{}" customHeight="1""#, fixed(*h))
        }
        xml += ">";
        cells.sort_by_key(|(col, _)| *col);
        for (col, c) in cells {
            xml += &format!(r#"<c r="{}""#, address(row, col));
            if let Some(id) = c["styleId"].as_u64().filter(|id| *id != 0) {
                xml += &format!(r#" s="{id}""#)
            }
            if let Some(n) = c["value"]["value"].as_f64() {
                xml += &format!("><v>{}</v></c>", number_to_string(n))
            } else if let Some(t) = c["value"]["text"].as_str() {
                let sanitized: String = t
                    .chars()
                    .filter(|c| *c >= ' ' || matches!(c, '\t' | '\n' | '\r'))
                    .collect();
                xml += &format!(
                    r#" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                    escape(&sanitized)
                )
            } else {
                xml += "/>"
            }
        }
        xml += "</row>";
    }
    xml += "</sheetData>";
    if let Some(ranges) = sheet["merges"].as_array().filter(|v| !v.is_empty()) {
        xml += &format!(r#"<mergeCells count="{}">"#, ranges.len());
        for item in ranges.iter().filter_map(Value::as_str) {
            xml += &format!(r#"<mergeCell ref="{item}"/>"#)
        }
        xml += "</mergeCells>"
    }
    if let Some(setup) = sheet.get("pageSetup") {
        xml += "<pageSetup";
        for key in ["paperSize", "orientation", "firstPageNumber"] {
            if let Some(v) = setup.get(key) {
                let s = v
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string());
                xml += &format!(r#" {key}="{}""#, escape(&s));
                if key == "firstPageNumber" {
                    xml += r#" useFirstPageNumber="1""#
                }
            }
        }
        xml += "/>"
    }
    if let Some(hf) = sheet.get("headerFooter") {
        xml += "<headerFooter>";
        for key in ["oddHeader", "oddFooter"] {
            if let Some(t) = hf[key].as_str().filter(|s| !s.is_empty()) {
                xml += &format!("<{key}>{}</{key}>", escape(t))
            }
        }
        xml += "</headerFooter>"
    }
    Ok(xml + "</worksheet>")
}

pub fn package(sheets: &[Value], styles: String, now: f64) -> Result<Vec<u8>, String> {
    use ooxml_pkg::{Package, write::generate};
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let relationships = format!(
        r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
    );
    let ct = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let mut types = format!(
        r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{ct}.sheet.main+xml"/>"#
    );
    let mut book = format!(r#"{DECL}<workbook xmlns="{MAIN}" xmlns:r="{rel}"><sheets>"#);
    let mut rels = relationships.clone();
    let mut parts = vec![];
    let mut size = styles.len();
    for (i, sheet) in sheets.iter().enumerate() {
        let n = i + 1;
        let name = escape(sheet["name"].as_str().unwrap_or_default());
        book += &format!(r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#);
        types += &format!(
            r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="{ct}.worksheet+xml"/>"#
        );
        rels += &format!(
            r#"<Relationship Id="rId{n}" Type="{rel}/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        );
        let xml = worksheet(sheet)?;
        size = size.saturating_add(xml.len());
        if size > 64 << 20 {
            return Err("PDF workbook exceeds output limit".into());
        }
        parts.push((format!("xl/worksheets/sheet{n}.xml"), xml));
    }
    types +=
        &format!(r#"<Override PartName="/xl/styles.xml" ContentType="{ct}.styles+xml"/></Types>"#);
    rels += &format!(
        r#"<Relationship Id="rId{}" Type="{rel}/styles" Target="styles.xml"/></Relationships>"#,
        sheets.len() + 1
    );
    book += "</sheets></workbook>";
    parts.extend([
 ("[Content_Types].xml".into(),types),
 ("_rels/.rels".into(),format!(r#"{relationships}<Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#)),
 ("xl/workbook.xml".into(),book),("xl/_rels/workbook.xml.rels".into(),rels),("xl/styles.xml".into(),styles)]);
    generate(&Package::from_parts(parts), now).map_err(|e| e.to_string())
}
