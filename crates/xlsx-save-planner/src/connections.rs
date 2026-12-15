//! Read-only workbook query metadata and the grid plan for a web refresh.
//! Only internal relationships are followed. Database connection strings,
//! which may contain credentials, never cross back to the host.
use crate::{
    resolve_rel_target,
    xml::{self, Element},
};
use jscompat::{prefix_utf16, to_number, trim};
use serde_json::{Value, json};
use std::collections::HashMap;

const MAX_CONNECTIONS: usize = 1000;
const MAX_QUERIES: usize = 500;
const MAX_CELLS: u64 = 1_000_000;
const WORKBOOK: &str = "xl/workbook.xml";

fn clip(text: &str, limit: usize) -> String {
    if prefix_utf16(text, limit).len() < text.len() {
        format!("{}…", prefix_utf16(text, limit - 1))
    } else {
        text.to_owned()
    }
}

fn parse(xml: &str) -> Result<Vec<Value>, String> {
    if xml.len() > 16 * 1024 * 1024 {
        return Err("Connections part exceeds limits.".into());
    }
    let mut out = Vec::new();
    let mut end = 0;
    let location = xml::regex_flags(r#"(?:^|;)\s*Location=(?:"([^"]*)"|([^;]*))"#, "i")?;
    for element in xml::root_elements(xml, "connection")? {
        if element.start < end {
            continue;
        }
        end = element.end;
        let Some(id) = element.attribute("id") else {
            continue;
        };
        let Some(body) = xml.get(element.start..element.end) else {
            continue;
        };
        let mut name = element.attribute("name").map_or_else(
            || clip(&format!("Connection {id}"), 1000),
            |v| clip(v, 1000),
        );
        let property = |local: &str| {
            if element.open_end == element.end {
                Ok(None)
            } else {
                xml::first_element(body, local)
            }
        };
        let db = property("dbPr")?;
        let connection = db
            .as_ref()
            .and_then(|e| e.attribute("connection"))
            .unwrap_or("");
        let (kind, source) = if connection
            .to_ascii_lowercase()
            .contains("provider=microsoft.mashup.oledb")
        {
            if let Some(found) = location.try_exec(connection).map_err(|e| e.to_string())?
                && let Some(text) = found
                    .get(1)
                    .or_else(|| found.get(2))
                    .map(trim)
                    .filter(|s| !s.is_empty())
            {
                name = clip(text, 1000);
            }
            ("powerQuery", None)
        } else if let Some(web) = property("webPr")? {
            ("web", web.attribute("url").map(|s| clip(s, 4000)))
        } else if let Some(text) = property("textPr")? {
            ("text", text.attribute("sourceFile").map(|s| clip(s, 4000)))
        } else if db.is_some() {
            ("database", None)
        } else {
            ("other", None)
        };
        let mut query = json!({"name":name,"kind":kind});
        if let Some(source) = source.filter(|s| !s.is_empty()) {
            query["source"] = Value::String(source);
        }
        if let Some(description) = element.attribute("description").filter(|s| !s.is_empty()) {
            query["description"] = Value::String(clip(description, 4000));
        }
        out.push(json!({"id":id,"query":query}));
        if out.len() >= MAX_CONNECTIONS {
            break;
        }
    }
    Ok(out)
}

fn target(range: &str, sheet: &str) -> Option<Value> {
    let point = |cell: &str| {
        let cell = trim(cell);
        let letters = cell.bytes().take_while(u8::is_ascii_alphabetic).count();
        let digits = cell.get(letters..)?;
        if !(1..=3).contains(&letters) || digits.starts_with('0') || digits.len() > 7 {
            return None;
        }
        xml::parse_a1(&cell.to_ascii_uppercase())
    };
    let mut endpoints = range.split(':');
    let (row, col) = point(endpoints.next()?)?;
    let (last_row, last_col) = endpoints.next().and_then(point).unwrap_or((row, col));
    if last_row < row || last_col < col || last_row >= 1_048_576 || last_col >= 16_384 {
        return None;
    }
    let (width, height) = (last_col - col + 1, last_row - row + 1);
    if width * height > MAX_CELLS as i64 {
        return None;
    }
    Some(json!({
        "sheetName":sheet, "startRow":row, "startColumn":col,
        "width":width, "height":height
    }))
}

fn cell(text: Option<&str>) -> Value {
    let Some(text) = text.filter(|s| !s.is_empty()) else {
        return Value::Null;
    };
    if let Ok(number) = trim(text).parse::<f64>()
        && number.is_finite()
    {
        json!(number)
    } else {
        Value::String(text.to_owned())
    }
}

fn plan(target: &Value, table: &Value, shape: &Value) -> Result<Value, String> {
    let width = target["width"].as_u64().ok_or("Invalid target width.")?;
    let height = target["height"].as_u64().ok_or("Invalid target height.")?;
    let start = target["startRow"].as_u64().ok_or("Invalid target row.")?;
    if width == 0
        || height == 0
        || width > 16384
        || height > 1_048_576
        || width * height > MAX_CELLS
        || start.saturating_add(height) > 1_048_576
        || target["startColumn"]
            .as_u64()
            .is_none_or(|col| col.saturating_add(width) > 16_384)
    {
        return Err("Query refresh target exceeds grid limits.".into());
    }
    let header = shape["headerRows"].as_u64().unwrap_or(0);
    let preserve = shape["hasTable"] == true && header > 0;
    let top = if preserve { header.min(height) } else { 0 };
    let capacity = height
        .saturating_sub(shape["totalsRows"].as_u64().unwrap_or(0))
        .saturating_sub(top) as usize;
    let rows = table["rows"].as_array().ok_or("Invalid query data.")?;
    let mut all = std::iter::once(&table["headers"])
        .chain(rows)
        .filter_map(Value::as_array);
    let source_width = all.clone().map(Vec::len).max().unwrap_or_default();
    if preserve {
        all.next();
    }
    let mut values = Vec::with_capacity(capacity);
    for _ in 0..capacity {
        let row = all.next();
        let cells = (0..width as usize)
            .map(|i| cell(row.and_then(|r| r.get(i)).and_then(Value::as_str)))
            .collect();
        values.push(Value::Array(cells));
    }
    let mut result = json!({"startRow":start+top,"droppedRows":all.count(),"droppedColumns":source_width.saturating_sub(width as usize)});
    result["values"] = Value::Array(values);
    Ok(result)
}

fn count(element: &Element, key: &str, fallback: u64) -> u64 {
    element
        .attribute(key)
        .map(to_number)
        .filter(|n| n.fract() == 0. && (0.0..=9_007_199_254_740_991.).contains(n))
        .map_or(fallback, |n| n as u64)
}

fn local_links(xml: &str) -> Result<impl Iterator<Item = Element>, String> {
    Ok(xml::root_elements(xml, "Relationship")?
        .into_iter()
        .filter(|e| {
            e.attribute("TargetMode") != Some("External")
                && e.attribute("Target").is_some()
                && e.attribute("Type").is_some()
        }))
}

fn sheets(workbook: &str, rels: &str) -> Result<Value, String> {
    let mut paths = HashMap::new();
    for rel in local_links(rels)? {
        let Some(target) = rel.attribute("Target") else {
            continue;
        };
        if let Ok(path) = resolve_rel_target(WORKBOOK, target) {
            paths
                .entry(rel.attribute("Id").map(str::to_owned))
                .or_insert(path);
        }
    }
    let mut result = vec![];
    let mut size = 0;
    for (index, sheet) in xml::root_elements(workbook, "sheet")?
        .into_iter()
        .filter(|e| e.attribute("name").is_some())
        .enumerate()
    {
        if let Some(path) = paths.get(&xml::sheet_rel_id(&sheet)) {
            size += path.len();
            if size > 8 * 1024 * 1024 || result.len() >= 10000 {
                return Err("Too many worksheet links.".into());
            }
            result.push(json!({"index":index,"sheet":sheet.attribute("name"),"part":path,"rels":xml::rels_path(path)}));
        }
    }
    Ok(Value::Array(result))
}

fn links(part: &str, rels: &str, table: bool) -> Result<Value, String> {
    let mut result = vec![];
    let mut size = 0;
    for link in local_links(rels)? {
        let kind = link.attribute("Type").unwrap_or_default();
        let is_table = !table && kind.ends_with("/table");
        if !(is_table || kind.ends_with("/queryTable")) {
            continue;
        }
        let Some(target) = link.attribute("Target") else {
            continue;
        };
        let Ok(path) = resolve_rel_target(part, target) else {
            continue;
        };
        size += path.len();
        if size > 8 * 1024 * 1024 || result.len() >= 10000 {
            return Err("Too many query links.".into());
        }
        result.push(json!({"part":path,"rels":xml::rels_path(&path),"table":is_table}));
    }
    Ok(Value::Array(result))
}

fn host(xml: &str) -> Result<Value, String> {
    let Some(table) = xml::first_element(xml, "table")? else {
        return Ok(Value::Null);
    };
    let Some(range) = table.attribute("ref").filter(|v| !v.is_empty()) else {
        return Ok(Value::Null);
    };
    Ok(
        json!({"range":range,"name":table.attribute("displayName").or_else(||table.attribute("name")),"header":count(&table,"headerRowCount",1),"totals":count(&table,"totalsRowCount",0)}),
    )
}

fn query(xml: &str) -> Result<Value, String> {
    let Some(query) = xml::first_element(xml, "queryTable")? else {
        return Ok(Value::Null);
    };
    Ok(
        json!({"id":query.attribute("connectionId"),"name":query.attribute("name"),"header":u8::from(count(&query,"headers",1)>0)}),
    )
}

fn list(
    connections: &str,
    workbook: &str,
    queries: &[Value],
    refresh: bool,
) -> Result<Value, String> {
    let pattern = xml::regex_flags(r"^[A-Z]{1,3}\d{1,7}(?::[A-Z]{1,3}\d{1,7})?$", "i")?;
    let valid = |s: &str| pattern.try_test(s).map_err(|e| e.to_string());
    let mut ranges = vec![];
    for element in xml::root_elements(workbook, "definedName")? {
        let Some(name) = element.attribute("name") else {
            continue;
        };
        let Some(text) = workbook.get(element.open_end..element.close_start) else {
            continue;
        };
        let text = file_parse::xlsx::workbook_decode_xml_entities(text);
        let range = text.rsplit('!').next().unwrap_or_default().replace('$', "");
        if valid(&range)? {
            ranges.push((
                name.to_owned(),
                element.attribute("localSheetId").map(to_number),
                range,
            ));
        }
        if ranges.len() > 100_000 {
            return Err("Too many workbook names.".into());
        }
    }
    let mut destinations = HashMap::new();
    for entry in queries.iter().take(MAX_QUERIES) {
        let q = &entry["query"];
        let Some(id) = q["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if destinations.contains_key(id) {
            continue;
        }
        let table = &entry["table"];
        let has_table = !table.is_null();
        let (range, header, totals) = if has_table {
            (table["range"].as_str(), &table["header"], &table["totals"])
        } else {
            let Some(name) = q["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let range = ranges
                .iter()
                .find(|(n, scope, _)| {
                    n == name && (scope.is_none() || *scope == entry["index"].as_f64())
                })
                .map(|(_, _, r)| r.as_str());
            (range, &q["header"], &Value::Null)
        };
        let Some(range) = range else { continue };
        if !valid(range)? {
            continue;
        }
        let mut endpoints = range.split(':').filter_map(|s| {
            s.trim_start_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<u64>()
                .ok()
        });
        let first = endpoints.next().unwrap_or_default();
        let height = first.abs_diff(endpoints.next().unwrap_or(first)) + 1;
        let header = header.as_u64().unwrap_or(1);
        let totals = totals.as_u64().unwrap_or(0);
        let mut value = json!({"sheet":entry["sheet"],"hasTable":has_table,"range":range,"headerRows":header,"totalsRows":totals,"rows":height.saturating_sub(header).saturating_sub(totals)});
        if let Some(name) = table["name"].as_str().filter(|s| !s.is_empty()) {
            value["table"] = name.into();
        }
        destinations.insert(id, value);
    }
    let mut results = vec![];
    let mut size = 0usize;
    for entry in parse(connections)? {
        let id = entry["id"].as_str().unwrap_or_default();
        let mut query = entry["query"].clone();
        if let Some(destination) = destinations.get(id) {
            size += destination["sheet"].as_str().map_or(0, str::len)
                + destination["table"].as_str().map_or(0, str::len);
            if size > 8 * 1024 * 1024 {
                return Err("Query names exceed limits.".into());
            }
            if refresh {
                if query["kind"] == "web" && query["source"].is_string() {
                    results.push(json!({"id":id,"name":query["name"],"kind":"web","source":query["source"],"sheetName":destination["sheet"],"range":destination["range"],"headerRows":destination["headerRows"],"totalsRows":destination["totalsRows"],"hasTable":destination["hasTable"]}));
                }
                continue;
            }
            query["destination"] = destination.clone();
        }
        if !refresh {
            results.push(query);
        }
    }
    Ok(Value::Array(results))
}

pub(super) fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    let arg = |i| args.get(i).unwrap_or(&Value::Null);
    let text = |i| arg(i).as_str().unwrap_or_default();
    match name {
        "connections.parse" => Ok(Value::Array(parse(text(0))?)),
        "connections.sheets" => sheets(text(0), text(1)),
        "connections.links" => links(text(0), text(1), arg(2) == true),
        "connections.host" => host(text(0)),
        "connections.query" => query(text(0)),
        "connections.list" => list(
            text(0),
            text(1),
            arg(2).as_array().ok_or("Expected query tables.")?,
            arg(3) == true,
        ),
        "connections.source" => Ok(parse(text(0))?
            .into_iter()
            .find(|e| e["id"] == *arg(1))
            .filter(|e| e["query"]["kind"] == "web")
            .map_or(Value::Null, |e| e["query"]["source"].clone())),
        "connections.target" => Ok(target(text(0), text(1)).unwrap_or(Value::Null)),
        "connections.plan" => plan(arg(0), arg(1), arg(2)),
        _ => Err("Unknown connection operation.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_database_strings_and_reads_only_real_web_properties() -> Result<(), String> {
        let connections = r#"<connections>
            <connection id="1"><dbPr connection="Provider=Example;Location=Private;"/></connection>
            <connection id="2"><!-- <webPr url="comment"/> --><webPr url="a&gt;b&amp;c"/></connection>
            </connections>"#;
        assert_eq!(
            parse(connections)?,
            vec![
                json!({"id":"1","query":{"name":"Connection 1","kind":"database"}}),
                json!({"id":"2","query":{"name":"Connection 2","kind":"web","source":"a>b&c"}})
            ]
        );
        Ok(())
    }

    #[test]
    fn checks_the_refresh_budget_before_expanding_a_range() {
        let table = json!({"headers":[],"rows":[]});
        let target = json!({"startRow":0,"startColumn":0,"height":1048576,"width":16384});
        assert!(plan(&target, &table, &Value::Null).is_err());
    }
}
