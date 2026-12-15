//! PivotChart data (pivot-chart): categories and series from a pivot's layout
//! and its output cells. A series points at output cells (absolute A1
//! references) when its data rows are one run, so a refresh that rewrites the
//! output moves the chart in Excel; otherwise it carries literal values.
//! Subtotal and grand-total lines stay out, as Excel draws them.
use serde::Deserialize;
use serde_json::{Value, json};

use crate::js::{at, num_str, to_number, trim};
use crate::model::{Definition, Line};
use crate::wire::{Cell, JsNum, PivotError, Result, num};

/// The cap on points: a larger pivot is cut to its first data rows and columns.
const MAX_ROWS: usize = 500;
const MAX_SERIES: usize = 20;

/// The output area, 0-based.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub start_row: JsNum,
    pub start_column: JsNum,
}

/// A member's caption on a layout line: its shared item, blank as ''.
fn member_caption(definition: &Definition, field: f64, member: f64) -> String {
    at(definition.items(field), member)
        .and_then(|item| item.x)
        .and_then(|x| definition.shared(field, x))
        .map_or_else(String::new, Cell::string_or_empty)
}

/// A data line's caption: its members joined by " - "; the data-field
/// position (-2) writes the data field's name.
fn line_label(definition: &Definition, axis: &[f64], line: &Line) -> String {
    let mut parts = Vec::new();
    for (level, field) in axis.iter().enumerate() {
        let Some(member) = line.members.get(level).copied().flatten() else {
            continue;
        };
        parts.push(if *field == -2.0 {
            at(&definition.data_fields, member).map_or_else(String::new, |data| data.name.clone())
        } else {
            member_caption(definition, *field, member)
        });
    }
    parts.retain(|part| !part.is_empty());
    parts.join(" - ")
}

fn to_chart_number(value: Option<&Cell>) -> f64 {
    if let Some(Cell::Num(number)) = value
        && number.is_finite()
    {
        return *number;
    }
    let text = value.map_or_else(String::new, Cell::string_or_empty);
    let text = trim(&text);
    let numeric = to_number(text);
    if !text.is_empty() && numeric.is_finite() {
        numeric
    } else {
        0.0
    }
}

/// `columnLabel(column)` of cell-address: 0 is A.
fn column_label(column: f64) -> Result<String> {
    if column.fract() != 0.0 || column < 0.0 || !column.is_finite() {
        return Err(PivotError::Range(format!(
            "RangeError: Invalid column index: {}",
            num_str(column)
        )));
    }
    let mut label = Vec::new();
    let mut remaining = column + 1.0;
    while remaining > 0.0 {
        remaining -= 1.0;
        label.push((b'A' + (remaining % 26.0) as u8) as char);
        remaining = (remaining / 26.0).floor();
    }
    Ok(label.into_iter().rev().collect())
}

/// An absolute A1 reference down one column; the sheet name always quoted.
fn column_ref(sheet: &str, column: f64, from_row: f64, to_row: f64) -> Result<String> {
    let col = column_label(column)?;
    Ok(format!(
        "'{}'!${col}${}:${col}${}",
        sheet.replace('\'', "''"),
        num_str(from_row + 1.0),
        num_str(to_row + 1.0)
    ))
}

/// `buildPivotChartData(definition, sheetName, bounds, outputValues)`:
/// `values` is the whole output area, header rows and label columns included.
pub fn build(
    definition: &Definition,
    sheet: &str,
    bounds: &Bounds,
    values: &[Vec<Cell>],
) -> Result<Value> {
    let data_lines = |lines: &[Line]| -> Vec<usize> {
        lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.t == "data")
            .map(|(index, _)| index)
            .collect()
    };
    let all_rows = data_lines(&definition.row_lines);
    let all_cols = data_lines(&definition.col_lines);
    let truncated = all_rows.len() > MAX_ROWS || all_cols.len() > MAX_SERIES;
    let rows = &all_rows[..all_rows.len().min(MAX_ROWS)];
    let cols = &all_cols[..all_cols.len().min(MAX_SERIES)];
    let first_name = definition.data_fields.first().map(|data| data.name.clone());
    if rows.is_empty() || cols.is_empty() {
        return Ok(json!({
            "title": first_name.unwrap_or_else(|| "PivotChart".into()),
            "series": [],
            "truncated": truncated,
        }));
    }
    // one reference needs one run of data rows (a trailing grand total is fine)
    let contiguous = rows.iter().enumerate().all(|(i, row)| *row == rows[0] + i);
    let (start_row, start_column) = (bounds.start_row.0, bounds.start_column.0);
    let first_out = start_row + definition.first_data_row + rows[0] as f64;
    let last_out = start_row + definition.first_data_row + rows[rows.len() - 1] as f64;
    let categories: Vec<String> = rows
        .iter()
        .map(|row| {
            let label = line_label(
                definition,
                &definition.row_fields,
                &definition.row_lines[*row],
            );
            if label.is_empty() {
                "Total".to_owned()
            } else {
                label
            }
        })
        .collect();
    // one label column only: labels spread over columns are not one range
    let categories_ref = if contiguous && definition.first_data_col == 1.0 {
        Some(column_ref(sheet, start_column, first_out, last_out)?)
    } else {
        None
    };
    let mut series = Vec::new();
    for (series_index, col) in cols.iter().enumerate() {
        let line = &definition.col_lines[*col];
        let label = line_label(definition, &definition.col_fields, line);
        let name = if !label.is_empty() {
            label
        } else {
            at(&definition.data_fields, line.data_field).map_or_else(
                || format!("Series {}", series_index + 1),
                |data| data.name.clone(),
            )
        };
        let out_column = start_column + definition.first_data_col + *col as f64;
        let points: Vec<Value> = rows
            .iter()
            .map(|row| {
                let cell = at(values, definition.first_data_row + *row as f64)
                    .and_then(|line| at(line, definition.first_data_col + *col as f64));
                num(to_chart_number(cell))
            })
            .collect();
        let mut entry = json!({ "name": name, "categories": categories, "values": points });
        if contiguous {
            entry["valuesRef"] = json!(column_ref(sheet, out_column, first_out, last_out)?);
        }
        if let Some(reference) = &categories_ref {
            entry["categoriesRef"] = json!(reference);
        }
        series.push(entry);
    }
    let title = if definition.data_fields.len() == 1 {
        first_name.unwrap_or_default()
    } else {
        "PivotChart".to_owned()
    };
    Ok(json!({ "title": title, "series": series, "truncated": truncated }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_labels() {
        assert_eq!(column_label(0.0).unwrap(), "A");
        assert_eq!(column_label(25.0).unwrap(), "Z");
        assert_eq!(column_label(26.0).unwrap(), "AA");
        assert_eq!(column_label(701.0).unwrap(), "ZZ");
        assert_eq!(column_label(702.0).unwrap(), "AAA");
        assert!(column_label(-1.0).is_err());
    }
}
