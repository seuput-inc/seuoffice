//! Chart references, range interpretation and in-memory chart edits.
use super::*;
use crate::dsl::geometry::{bounds, point};
use jscompat::try_js_regex;

mod data;
mod edit;
mod recommend;

const NO_NUMBERS: &str = "The chart dataRange needs at least one numeric column.";

pub(super) fn call(name: &str, a: &Value, b: &Value, c: &Value) -> Reply {
    match name {
        "domain.chartDataFromValues" => data::parse(a, b["numericCategoryColumn"] == true, None),
        "domain.chartDataFromColumns" => data::parse(a, false, Some((array(b), c))),
        "domain.buildChartVisual" => build(a),
        "domain.hasNumericYearAxis" => Ok(json!(recommend::years(a))),
        "domain.recommendCharts" => recommend::recommend(a),
        "domain.applyChartStateEdit" => edit::apply(a, b),
        "domain.transposeChartSeries" => edit::transpose(array(a), array(b), array(c)),
        "domain.splitSheetRef" => split(text(a)),
        "domain.renameRefSheet" => {
            let parsed = split(text(a))?;
            if parsed["sheetName"] != *b || parsed.is_null() {
                return Ok(a.clone());
            }
            let suffix = text(a).split_once('!').map_or("", |(_, suffix)| suffix);
            Ok(Value::String(format!(
                "'{}'!{suffix}",
                text(c).replace('\'', "''")
            )))
        }
        "domain.refIntersects" => {
            let parsed = split(text(a))?;
            if parsed["sheetName"] != *b {
                return Ok(json!(false));
            }
            let Ok(area) = bounds(text(&parsed["range"])) else {
                return Ok(json!(false));
            };
            let within = |lo: u32, hi: u32, start: &str, end: &str| {
                js_number(&c[start]).is_some_and(|n| n <= f64::from(hi))
                    && js_number(&c[end]).is_some_and(|n| n >= f64::from(lo))
            };
            Ok(json!(
                within(area.row, area.end_row, "startRow", "endRow")
                    && within(area.col, area.end_col, "startColumn", "endColumn")
            ))
        }
        _ => Err(format!("Unknown domain function {name}")),
    }
}

fn split(reference: &str) -> Reply {
    let pattern = try_js_regex!(
        r"^'?((?:[^'!]|'')+?)'?!(\$?[A-Z]{1,3}\$?[0-9]+(?::\$?[A-Z]{1,3}\$?[0-9]+)?|\$?[A-Z]{1,3}:\$?[A-Z]{1,3}|\$?[0-9]+:\$?[0-9]+)$",
        "i"
    );
    let Some(m) = pattern
        .try_exec(trim(reference))
        .map_err(|e| e.to_string())?
    else {
        return Ok(Value::Null);
    };
    Ok(
        json!({"sheetName":m.get(1).unwrap_or_default().replace("''","'"),"range":m.get(2).unwrap_or_default().to_ascii_uppercase().replace('$',"")}),
    )
}

fn build(input: &Value) -> Reply {
    let area = bounds(text(&input["dataRange"]))?;
    if area.count() > 2000 {
        return Err("add_chart dataRange covers more than 2000 cells.".into());
    }
    let dimensions = area.json();
    let named = input["columns"]
        .as_array()
        .map(|cols| (cols.as_slice(), &dimensions));
    let parsed = data::parse(&input["values"], false, named)?;
    if parsed.is_null() {
        return Err(NO_NUMBERS.into());
    }
    let (row, col) = if let Some(anchor) = input["anchorCell"].as_str() {
        point(trim(anchor))?
    } else {
        (area.row, area.end_col + 2)
    };
    let anchor = json!({"fromRow":row,"fromColumn":col,"fromRowOffset":0,"fromColumnOffset":0,
        "toRow":row+15,"toColumn":col+7,"toRowOffset":0,"toColumnOffset":0});
    let by_row = parsed["byRow"] == true;
    let header = u32::from(parsed["hasHeaderRow"] == true);
    let sheet = text(&input["sheetName"]).replace('\'', "''");
    if sheet.len() > 65536
        || array(&parsed["categories"])
            .iter()
            .map(|v| text(v).len())
            .sum::<usize>()
            > 1_048_576
    {
        return Err("Chart labels too long".into());
    }
    let reference = |index: &Value| {
        let offset = i64::from(
            index
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or_default(),
        );
        if by_row {
            let row = i64::from(area.row) + offset + 1;
            let from = formula::label(i64::from(area.col + header));
            let to = formula::label(i64::from(area.end_col));
            format!("'{sheet}'!${from}${row}:${to}${row}")
        } else {
            let col = formula::label(i64::from(area.col) + offset);
            let from = area.row + header + 1;
            let to = area.end_row + 1;
            format!("'{sheet}'!${col}${from}:${col}${to}")
        }
    };
    let series=array(&parsed["series"]).iter().map(|s|{
        let mut item=json!({"name":s["name"],"values":s["values"],"categories":parsed["categories"],"valuesRef":reference(&s["column"])});
        if parsed["hasCategoryColumn"]==true{
            item["categoriesRef"]=reference(&parsed["categoryColumnOffset"]).into();
        }
        item
    }).collect::<Vec<_>>();
    let kind = text(&input["chartType"]);
    let types = match kind {
        "column" | "bar" => json!(["barChart"]),
        "combo" => json!(["barChart", "lineChart"]),
        "pie" | "doughnut" | "line" | "area" | "scatter" | "radar" => {
            json!([format!("{kind}Chart")])
        }
        _ => return Err("Invalid chart kind".into()),
    };
    let title = input["title"]
        .as_str()
        .unwrap_or_else(|| match series.as_slice() {
            [one] => text(&one["name"]),
            _ => "Chart Title",
        });
    let mut chart = json!({"title":title,"chartTypes":types,"series":series});
    if matches!(kind, "column" | "bar" | "combo") {
        chart["barDirection"] = json!(if kind == "bar" { "bar" } else { "col" });
        if kind != "combo" {
            chart["dataLabels"] = json!("value")
        }
    }
    Ok(
        json!({"id":input["id"],"sheetId":input["sheetId"],"kind":"chart","anchor":anchor,"chart":chart}),
    )
}
