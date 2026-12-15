//! Validation that depends on multiple fields of a command or multiple
//! commands of a transaction. Zod owns the public single-field schema.
use super::{
    Result, Value, array,
    geometry::{Bounds, bounds},
    list, text,
};
use crate::wire::js_number;
use std::collections::HashSet;

pub(super) fn origin(op: &Value, values: &[Value]) -> Result<Bounds> {
    let width = values.first().map_or(0, |v| array(v).len());
    for (index, row) in values.iter().enumerate() {
        let len = array(row).len();
        if width != len {
            return Err(format!(
                "set_range values must be rectangular: values[0] has {width} cell(s) but values[{index}] has {len}. Use null for cells that should be cleared, or split into separate set_range operations."
            ));
        }
    }
    let (start, range) = (text(op, "start"), text(op, "range"));
    if start.is_empty() && range.is_empty() {
        return Err(r#"set_range needs "start" — the top-left target cell, like "B2"."#.into());
    }
    let result = bounds(if range.is_empty() { start } else { range })?;
    if !range.is_empty() {
        if !start.is_empty() {
            let first = bounds(start)?;
            if first.row != result.row || first.col != result.col {
                return Err(format!(
                    "set_range received both start {start} and range {range}, which disagree on the top-left cell — pass only one of them."
                ));
            }
        }
        let (rows, columns, height) = (result.rows(), result.cols(), values.len());
        if rows as usize != height || columns as usize != width {
            return Err(format!(
                "set_range range {range} spans {rows}×{columns} cells but values is {height} row(s) × {width} cell(s) — make them match, or give \"start\" (the top-left cell) instead."
            ));
        }
    }
    Ok(result)
}

fn formula_writes(op: &Value) -> Result<Option<Bounds>> {
    let result = match text(op, "op") {
        "set_formula" => bounds(text(op, "address"))?,
        "set_range" => {
            let values = list(op, "values");
            let anchor = op
                .get("range")
                .or_else(|| op.get("start"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if anchor.is_empty()
                || !values
                    .iter()
                    .flat_map(array)
                    .any(|v| v.as_str().is_some_and(|t| t.starts_with('=')))
            {
                return Ok(None);
            }
            let base = bounds(anchor)?;
            let width = values.first().map_or(1, |r| array(r).len());
            Bounds {
                end_row: base
                    .row
                    .saturating_add(values.len().saturating_sub(1) as u32),
                end_col: base.col.saturating_add(width.saturating_sub(1) as u32),
                ..base
            }
        }
        "fill_range" => bounds(text(op, "target"))?,
        "copy_range" | "move_range" => {
            bounds(text(op, "target"))?.pasted(bounds(text(op, "source"))?)
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}

/// The live grid cannot see formulas written by the same batch until
/// recalculation. Visit possible writers in input order for stable errors.
pub(super) fn batch(operations: &[Value]) -> Result<Option<String>> {
    let mut writes = vec![None; operations.len()];
    for convert in operations
        .iter()
        .filter(|op| text(op, "op") == "convert_to_values")
    {
        let range = text(convert, "range");
        let area = bounds(range)?;
        for (op, cache) in operations.iter().zip(writes.iter_mut()) {
            if op.get("sheetId") != convert.get("sheetId") {
                continue;
            }
            let writer = match *cache {
                Some(span) => span,
                None => {
                    let span = formula_writes(op)?;
                    *cache = Some(span);
                    span
                }
            };
            if writer.is_some_and(|span| area.overlaps(span)) {
                let kind = text(op, "op");
                return Ok(Some(format!(
                    "convert_to_values on {range} cannot share a batch with a {kind} that writes formulas into that range — the writes would land after (or invisibly to) the convert. Propose the formula writes first, verify the results, then convert in a separate batch."
                )));
            }
        }
    }
    Ok(None)
}

fn fields<'a>(op: &'a Value, key: &str) -> Vec<&'a str> {
    match op.get(key) {
        Some(Value::String(value)) => vec![value],
        _ => list(op, key).iter().filter_map(Value::as_str).collect(),
    }
}

fn duplicates(items: &[&str]) -> bool {
    let mut seen = HashSet::new();
    items.iter().any(|item| !seen.insert(*item))
}

fn pivot(op: &Value) -> Result<()> {
    let columns = fields(op, "columnField");
    let rows = fields(op, "rowFields");
    let values = list(op, "values");
    if !columns.is_empty() && values.len() != 1 {
        return Err("With a columnField the pivot supports exactly one values entry.".into());
    }
    if duplicates(&columns) {
        return Err("columnField must not repeat a field.".into());
    }
    if duplicates(&rows) {
        return Err("rowFields must not repeat a field.".into());
    }
    if columns.iter().any(|name| rows.contains(name)) {
        return Err("A field cannot be both a row and a column dimension.".into());
    }
    let axes: HashSet<_> = columns.into_iter().chain(rows).collect();
    let pages: HashSet<_> = list(op, "pageFields")
        .iter()
        .map(|p| p.as_str().unwrap_or_else(|| text(p, "field")))
        .collect();
    if values
        .iter()
        .any(|value| axes.contains(text(value, "field")) || pages.contains(text(value, "field")))
    {
        return Err("A values field cannot also be a row, column, or page filter field.".into());
    }
    if values
        .iter()
        .any(|v| v.get("formula").is_some() && text(v, "agg") != "sum")
    {
        return Err("A calculated field must use agg \"sum\".".into());
    }
    for (key, name, description) in [
        ("groupings", "grouping", "grouping rule"),
        ("filters", "filter", "filter"),
    ] {
        let fields: Vec<_> = list(op, key)
            .iter()
            .map(|item| text(item, "field"))
            .collect();
        if fields.iter().any(|field| !axes.contains(field)) {
            return Err(format!(
                "A {name} field must be a row or column dimension field."
            ));
        }
        if duplicates(&fields) {
            return Err(format!("A field can only have one {description}."));
        }
    }
    for filter in list(op, "filters")
        .iter()
        .filter(|f| text(f, "kind") == "value")
    {
        if let Some(index) = filter.get("valueIndex").and_then(js_number)
            && index >= values.len() as f64
        {
            return Err(format!("Filter valueIndex {index} is out of range."));
        }
        match text(filter, "op") {
            "top" if filter.get("count").is_none() => {
                return Err("A top-N value filter needs \"count\".".into());
            }
            "greaterThan" if filter.get("from").is_none() => {
                return Err("A greaterThan value filter needs \"from\".".into());
            }
            "between" if filter.get("from").is_none() || filter.get("to").is_none() => {
                return Err("A between value filter needs \"from\" and \"to\".".into());
            }
            _ => {}
        }
    }
    Ok(())
}

fn missing(op: &Value, fields: &[&str]) -> bool {
    fields.iter().all(|key| op.get(key).is_none())
}

pub(super) fn layout(op: &Value) -> Result<()> {
    match text(op, "op") {
        "add_pivot" => pivot(op)?,
        "edit_shape" if missing(op, &["text", "fillColor", "anchorCell"]) => {
            return Err("edit_shape needs at least one of text / fillColor / anchorCell.".into());
        }
        "edit_chart" => {
            let series = list(op, "seriesData");
            if missing(
                op,
                &[
                    "title",
                    "chartType",
                    "legend",
                    "axisTitles",
                    "dataLabels",
                    "grouping",
                ],
            ) && op
                .get("seriesColors")
                .and_then(Value::as_object)
                .is_none_or(|colors| colors.is_empty())
                && series.is_empty()
            {
                return Err("edit_chart needs at least one of title / chartType / seriesColors / legend / dataLabels / grouping / axisTitles / seriesData.".into());
            }
            for entry in series {
                if missing(entry, &["name", "valuesRange", "categoriesRange"]) {
                    let index = entry.get("index").and_then(js_number).unwrap_or_default();
                    return Err(format!(
                        "seriesData[index={index}] needs a name or a data range."
                    ));
                }
            }
        }
        "add_conditional_format" => {
            if let Some(rule) = op.get("rule") {
                let operator = text(rule, "operator");
                if text(rule, "kind") == "number"
                    && matches!(operator, "between" | "notBetween")
                    && rule.get("value2").is_none()
                {
                    return Err(format!(
                        "add_conditional_format with operator \"{operator}\" needs value2."
                    ));
                }
            }
        }
        "set_data_validation" => {
            if let Some(rule) = op.get("validation") {
                match text(rule, "kind") {
                    "numberBetween"
                        if rule.get("min").and_then(js_number)
                            > rule.get("max").and_then(js_number) =>
                    {
                        return Err("set_data_validation numberBetween needs min ≤ max.".into());
                    }
                    "dateBetween" if text(rule, "start") > text(rule, "end") => {
                        return Err("set_data_validation dateBetween needs start ≤ end.".into());
                    }
                    _ => {}
                }
            }
        }
        "set_page_setup" => {
            if op
                .as_object()
                .is_none_or(|map| map.keys().all(|k| matches!(k.as_str(), "sheetId" | "op")))
            {
                return Err("set_page_setup needs at least one setting.".into());
            }
            if op.get("scale").is_some() && !missing(op, &["fitToWidth", "fitToHeight"]) {
                return Err(
                    "set_page_setup: scale and fitToWidth/fitToHeight are mutually exclusive."
                        .into(),
                );
            }
        }
        _ => {}
    }
    Ok(())
}
