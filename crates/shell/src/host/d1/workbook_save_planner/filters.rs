use super::{
    package::PackageEditor,
    state::PlannerState,
    tables::{self, Area},
    xml::{self, JsonExt, escape, first_element, insert_at, set_el_attr, splice},
};
use serde_json::Value;
use std::collections::HashSet;

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        _ => v.to_string(),
    }
}
fn columns(filter: &Value, offset: i64, width: Option<i64>) -> Result<String, String> {
    let mut cols: Vec<_> = filter
        .req_arr("columns", "Filter columns are missing.")?
        .iter()
        .collect();
    cols.sort_by_key(|v| v.i64_f("colId").unwrap_or(0));
    let mut out = String::new();
    for col in cols {
        let id = col.req_i64("colId", "Filter column needs colId.")? + offset;
        if id < 0 || width.is_some_and(|w| id >= w) {
            return Err(if width.is_some() {
                "A filter column falls outside its table and cannot be saved."
            } else {
                "A filter column falls outside its range and cannot be saved."
            }
            .into());
        }
        let mut body = String::new();
        if col.non_null("values").is_some() || col.is_true("blank") {
            let blank = if col.is_true("blank") {
                " blank=\"1\""
            } else {
                ""
            };
            let values: String = col
                .arr_or_empty("values")
                .iter()
                .map(|item| format!("<filter val=\"{}\"/>", escape(&text(item))))
                .collect();
            body.push_str(&format!("<filters{blank}>{values}</filters>"));
        }
        if let Some(custom) = col.non_null("customs") {
            let and = if custom.is_true("and") {
                " and=\"1\""
            } else {
                ""
            };
            let mut filters = String::new();
            for item in custom.req_arr("filters", "Custom filters are missing.")? {
                let operator = item.str_f("operator").unwrap_or("equal");
                if !matches!(
                    operator,
                    "equal"
                        | "notEqual"
                        | "greaterThan"
                        | "greaterThanOrEqual"
                        | "lessThan"
                        | "lessThanOrEqual"
                ) {
                    return Err(format!(
                        "Filter condition \"{operator}\" cannot be saved as XLSX yet."
                    ));
                }
                let attr = if operator == "equal" {
                    String::new()
                } else {
                    format!(" operator=\"{operator}\"")
                };
                filters.push_str(&format!(
                    "<customFilter{attr} val=\"{}\"/>",
                    escape(&text(item.get("val").unwrap_or(&Value::Null)))
                ));
            }
            body.push_str(&format!("<customFilters{and}>{filters}</customFilters>"));
        }
        if !body.is_empty() {
            out.push_str(&format!(
                "<filterColumn colId=\"{id}\">{body}</filterColumn>"
            ));
        }
    }
    Ok(out)
}
fn filter_element(
    range: Area,
    filter: Option<&Value>,
    offset: i64,
    width: Option<i64>,
) -> Result<String, String> {
    let cols = match filter {
        Some(v) => columns(v, offset, width)?,
        None => String::new(),
    };
    Ok(if cols.is_empty() {
        format!("<autoFilter ref=\"{}\"/>", range.reference())
    } else {
        format!(
            "<autoFilter ref=\"{}\">{cols}</autoFilter>",
            range.reference()
        )
    })
}
fn insert_after_data(xml_text: &str, element: &str) -> Result<String, String> {
    let mut end = None;
    for name in [
        "sheetData",
        "sheetProtection",
        "protectedRanges",
        "scenarios",
    ] {
        if let Some(e) = first_element(xml_text, name)? {
            end = Some(end.unwrap_or(0usize).max(e.end));
        }
    }
    let at = end.ok_or("Worksheet has no sheetData element.")?;
    Ok(insert_at(xml_text, at, element))
}
fn visibility(xml_text: &str, range: Area, hidden: &HashSet<i64>) -> Result<String, String> {
    let mut result = xml_text.to_owned();
    let rows = xml::root_elements(xml_text, "row")?;
    let mut seen = HashSet::new();
    for row in rows.iter().rev() {
        let Some(number) = row.attribute("r").and_then(|v| v.parse::<i64>().ok()) else {
            continue;
        };
        let index = number - 1;
        if index <= range.r1 || index > range.r2 {
            continue;
        }
        seen.insert(index);
        result = set_el_attr(
            &result,
            row,
            "hidden",
            hidden.contains(&index).then(|| "1".into()),
        );
    }
    let mut missing: Vec<_> = hidden
        .iter()
        .copied()
        .filter(|r| *r > range.r1 && *r <= range.r2 && !seen.contains(r))
        .collect();
    missing.sort_unstable();
    for row in missing {
        let number = row + 1;
        let item = format!("<row r=\"{number}\" hidden=\"1\"/>");
        let at = xml::root_elements(&result, "row")?
            .into_iter()
            .find(|e| {
                e.attribute("r")
                    .and_then(|n| n.parse::<i64>().ok())
                    .is_some_and(|n| n > number)
            })
            .map(|e| e.start);
        if let Some(at) = at {
            result = insert_at(&result, at, &item);
        } else {
            let data = first_element(&result, "sheetData")?
                .ok_or("Worksheet has no sheetData element.")?;
            result = if data.open_end == data.end {
                splice(
                    &result,
                    data.start,
                    data.end,
                    &format!("<sheetData>{item}</sheetData>"),
                )
            } else {
                insert_at(&result, data.close_start, &item)
            };
        }
    }
    Ok(result)
}
fn apply_state(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
    state: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let filter = state.non_null("filter");
    let visibility_range = Area::from_value(
        state
            .get("visibilityRange")
            .ok_or("Filter needs visibilityRange.")?,
    )?;
    let match_area = match filter {
        Some(f) => Area::from_value(f.get("range").ok_or("Filter needs range.")?)?,
        None => visibility_range,
    };
    let hidden = state
        .req_arr("hiddenRows", "Filter needs hiddenRows.")?
        .iter()
        .map(|v| v.as_i64().ok_or_else(|| "Invalid hidden row.".to_owned()))
        .collect::<Result<HashSet<_>, _>>()?;
    let mut route = None;
    for table in tables::sheet_tables(pkg, worksheet)? {
        let Some(root) = first_element(&table.xml, "table")? else {
            continue;
        };
        let Some(area) = root
            .attribute("ref")
            .and_then(|r| tables::parse_ref(r).ok())
        else {
            continue;
        };
        if area.contains(match_area) {
            let header = root
                .attribute("headerRowCount")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(1);
            let totals = root
                .attribute("totalsRowCount")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            route = Some((table, area, header, totals));
        } else if area.overlaps(match_area) {
            return Err(format!(
                "The filter range overlaps Excel table {} without sitting inside it — filter within the table, or clear the table first.",
                area.reference()
            ));
        }
    }
    let sheet = pkg.read_text(worksheet)?;
    let sheet_xml = if let Some((table, mut area, header, totals)) = route {
        let mut xml_text = table.xml.clone();
        let old = first_element(&xml_text, "autoFilter")?;
        let element = if header == 0 {
            String::new()
        } else {
            area.r2 -= totals;
            filter_element(
                area,
                filter,
                match_area.c1 - area.c1,
                Some(area.c2 - area.c1 + 1),
            )?
        };
        if let Some(old) = old {
            xml_text = splice(&xml_text, old.start, old.end, &element);
        } else if !element.is_empty() {
            let root = first_element(&xml_text, "table")?.ok_or("Malformed table.")?;
            xml_text = insert_at(&xml_text, root.open_end, &element);
        }
        pkg.write_touched(&table.path, xml_text, touched)?;
        sheet.as_ref().clone()
    } else {
        let element = match filter {
            Some(f) => filter_element(match_area, Some(f), 0, None)?,
            None => String::new(),
        };
        if let Some(old) = first_element(&sheet, "autoFilter")? {
            splice(&sheet, old.start, old.end, &element)
        } else if !element.is_empty() {
            insert_after_data(&sheet, &element)?
        } else {
            sheet.as_ref().clone()
        }
    };
    pkg.write_touched(
        worksheet,
        visibility(&sheet_xml, visibility_range, &hidden)?,
        touched,
    )
}
pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for filter in resolved.arr_or_empty("filterStates") {
        let name = filter.req_str("sheetName", "Filter needs sheetName.")?;
        let path = state.path_for(pkg, name)?;
        apply_state(pkg, &path, filter, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn serializes_value_and_custom_filter_columns() {
        let filter = json!({"columns":[{"colId":1,"customs":{"and":true,"filters":[{"operator":"greaterThan","val":10}]}},{"colId":0,"values":["A&B"],"blank":true}]});
        let xml = filter_element(
            Area {
                r1: 0,
                c1: 0,
                r2: 9,
                c2: 1,
            },
            Some(&filter),
            0,
            None,
        )
        .unwrap();
        assert_eq!(
            xml,
            "<autoFilter ref=\"A1:B10\"><filterColumn colId=\"0\"><filters blank=\"1\"><filter val=\"A&amp;B\"/></filters></filterColumn><filterColumn colId=\"1\"><customFilters and=\"1\"><customFilter operator=\"greaterThan\" val=\"10\"/></customFilters></filterColumn></autoFilter>"
        );
        assert!(columns(&json!({"columns":[{"colId":0,"customs":{"filters":[{"operator":"bogus","val":0}]}}]}),0,None).is_err());
    }
    #[test]
    fn updates_visibility_and_creates_missing_rows() {
        let sheet = "<worksheet><sheetData><row r=\"1\"/><row r=\"2\" hidden=\"1\"/><row r=\"4\"/></sheetData></worksheet>";
        let result = visibility(
            sheet,
            Area {
                r1: 0,
                c1: 0,
                r2: 3,
                c2: 0,
            },
            &HashSet::from([2]),
        )
        .unwrap();
        assert!(result.contains("<row r=\"2\"/>"));
        assert!(result.contains("<row r=\"3\" hidden=\"1\"/>"));
        assert!(result.find("r=\"3\"").unwrap() < result.find("r=\"4\"").unwrap());
    }
    #[test]
    fn routes_table_filter_and_updates_sheet_visibility() {
        let mut source = super::super::package::MemSource::new([
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData><row r=\"1\"/><row r=\"2\"/></sheetData></worksheet>",
            ),
            (
                "xl/worksheets/_rels/sheet1.xml.rels",
                "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/table\" Target=\"../tables/table1.xml\"/></Relationships>",
            ),
            (
                "xl/tables/table1.xml",
                "<table name=\"Sales\" ref=\"A1:C4\" totalsRowCount=\"1\"><autoFilter ref=\"A1:C3\"/></table>",
            ),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        let snapshot = json!({"filter":{"range":{"startRow":0,"startColumn":1,"endRow":2,"endColumn":2},"columns":[{"colId":0,"values":["x"]}]},"visibilityRange":{"startRow":0,"startColumn":0,"endRow":2,"endColumn":2},"hiddenRows":[1]});
        apply_state(
            &mut pkg,
            "xl/worksheets/sheet1.xml",
            &snapshot,
            &mut touched,
        )
        .unwrap();
        let table = pkg.read_text("xl/tables/table1.xml").unwrap();
        assert!(table.contains("<autoFilter ref=\"A1:C3\">"));
        assert!(table.contains("<filterColumn colId=\"1\">"));
        let sheet = pkg.read_text("xl/worksheets/sheet1.xml").unwrap();
        assert!(sheet.contains("<row r=\"2\" hidden=\"1\"/>"));
        assert!(!sheet.contains("<autoFilter"));
        assert!(touched.contains("xl/tables/table1.xml"));
    }
}
