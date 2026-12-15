//! Execute on an isolated copy. Preview follows the command order. Commit
//! replays the approved changes in the same lanes as the workbook adapter:
//! renames, structural edits, cell writes, and finally formatting.
use super::*;
use crate::{
    domain,
    wire::{Cell, js_number},
};
use geometry::{column, label, point};
use serde_json::Map;

mod layout;
mod structure;
type Object = Map<String, Value>;
const TOO_LARGE: &str = "Workbook changes exceed the memory limit.";

fn get<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}
fn object(value: &mut Value) -> Result<&mut Object> {
    value
        .as_object_mut()
        .ok_or_else(|| "Invalid workbook object.".into())
}
fn record<'a>(value: &'a mut Value, key: &str) -> Result<&'a mut Object> {
    object(
        object(value)?
            .entry(key)
            .or_insert_with(|| Value::Object(Object::new())),
    )
}

fn lookup<'a>(sheets: &'a [Value], id: &str) -> Result<&'a Value> {
    sheets
        .iter()
        .find(|s| text(s, "id") == id)
        .ok_or_else(|| format!("Unknown sheet: {id}"))
}
fn sheet_mut<'a>(sheets: &'a mut [Value], id: &str) -> Result<&'a mut Value> {
    sheets
        .iter_mut()
        .find(|s| text(s, "id") == id)
        .ok_or_else(|| format!("Unknown sheet: {id}"))
}
fn cell(sheet: &Value, addr: &str) -> Value {
    get(sheet, "cells")
        .get(addr)
        .cloned()
        .unwrap_or_else(|| json!({"value":null}))
}
fn unsupported(kind: &str) -> String {
    format!("{kind} needs an imported xlsx file — the demo workbook does not support it.")
}
const CONVERT_UNSUPPORTED: &str = concat!(
    "convert_to_values reaches the in-memory adapter only above the 2000-cell demo limit — ",
    "convert smaller ranges, or work on an imported xlsx file."
);

fn demo_limit(kind: &str) -> String {
    format!(
        "{kind} on an in-memory workbook is limited to 2000 cells per operation (imported xlsx files allow up to 200,000)."
    )
}

// A small input can repeat large source values or style objects many times.
fn cost(value: &Value) -> usize {
    let children = match value {
        Value::Array(values) => values.iter().map(cost).fold(0usize, usize::saturating_add),
        Value::Object(map) => map
            .iter()
            .map(|(key, item)| key.len().saturating_add(cost(item)))
            .fold(0usize, usize::saturating_add),
        Value::String(s) => s.len(),
        _ => 0,
    };
    32usize.saturating_add(children)
}

struct Book<'a> {
    sheets: Vec<Value>,
    changed: Vec<Value>,
    renames: Vec<Value>,
    warnings: Vec<String>,
    options: &'a Value,
    budget: usize,
}

impl Book<'_> {
    fn reserve(&mut self, size: usize) -> Result<()> {
        self.budget = self.budget.checked_sub(size).ok_or(TOO_LARGE)?;
        Ok(())
    }

    fn write(&mut self, id: &str, addr: &str, after: Value) -> Result<()> {
        let before = cell(lookup(&self.sheets, id)?, addr);
        self.reserve(cost(&before) + cost(&after) + addr.len() + id.len() + 96)?;
        record(sheet_mut(&mut self.sheets, id)?, "cells")?.insert(addr.to_owned(), after.clone());
        self.changed
            .push(json!({"sheetId":id,"address":addr,"before":before,"after":after}));
        Ok(())
    }

    fn transfer(&mut self, op: &Value) -> Result<()> {
        let kind = text(op, "op");
        let target = if kind == "fill_range" {
            bounds(text(op, "target"))?
        } else {
            copy_target(op)?
        };
        if target.count() > MAX_EDITS {
            return Err(demo_limit(kind));
        }
        let source = bounds(text(op, "source"))?;
        if source.count() > MAX_EDITS {
            return Err(demo_limit(kind));
        }
        let id = text(op, "sheetId");
        let from = op
            .get("sourceSheetId")
            .and_then(Value::as_str)
            .unwrap_or(id);
        let original = lookup(&self.sheets, from)?;
        lookup(&self.sheets, id)?;
        let filter = op.get("filterColumn").and_then(Value::as_str);
        let rows = if let Some(key) = filter {
            let col = column(key)?;
            let wanted: HashSet<_> = list(op, "filterValues")
                .iter()
                .map(|v| lower(trim(string(v))))
                .collect();
            let matches: Vec<_> = (source.row..=source.end_row)
                .filter(|row| {
                    let current = cell(original, &address(*row, col));
                    wanted.contains(&lower(trim(
                        &Cell::from_json(get(&current, "value")).string_or_empty(),
                    )))
                })
                .collect();
            if matches.is_empty() {
                let values = list(op, "filterValues")
                    .iter()
                    .map(string)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "copy_range filter matched no source rows — none of the {key} cells equal {values} (matching is trimmed and case-insensitive)."
                ));
            }
            matches
        } else {
            (0..target.rows())
                .map(|offset| source.row + offset % source.rows())
                .collect()
        };
        // Fill overlap is allowed only at the shared top-left corner. Reading
        // and writing the first tile does not change subsequent source values.
        for (offset, r) in rows.into_iter().enumerate() {
            for delta in 0..target.cols() {
                let c = source.col + delta % source.cols();
                let current = cell(lookup(&self.sheets, from)?, &address(r, c));
                let row = target.row + offset as u32;
                let col = target.col + delta;
                let after = if filter.is_none() && !text(&current, "formula").is_empty() {
                    let formula = domain::call(
                        "domain.offsetFormulaRefs",
                        &[
                            get(&current, "formula").clone(),
                            json!(i64::from(row) - i64::from(r)),
                            json!(i64::from(col) - i64::from(c)),
                        ],
                    )?;
                    json!({"value":null,"formula":formula})
                } else {
                    json!({"value":get(&current,"value")})
                };
                self.write(id, &address(row, col), after)?;
            }
        }
        Ok(())
    }

    fn edit_cell(&mut self, op: &Value) -> Result<()> {
        let id = text(op, "sheetId");
        let addr = text(op, "address");
        let sheet = lookup(&self.sheets, id)?;
        let before = cell(sheet, addr);
        let name = text(sheet, "name");
        let after = match text(op, "op") {
            "set_cell" => {
                if let Some(expected) = op.get("expectedValue")
                    && Cell::from_json(get(&before, "value")) != Cell::from_json(expected)
                {
                    return Err(format!("{name}!{addr} no longer has the expected value."));
                }
                json!({"value":get(op,"value")})
            }
            "set_formula" => {
                if op.get("expectedFormula").is_some()
                    && op.get("expectedFormula") != before.get("formula")
                {
                    return Err(format!("{name}!{addr} no longer has the expected formula."));
                }
                json!({"value":null,"formula":get(op,"formula")})
            }
            _ => json!({"value":null}),
        };
        self.write(id, addr, after)
    }

    fn clear(&mut self, op: &Value) -> Result<()> {
        let area = range(op)?;
        let id = text(op, "sheetId");
        let sheet = lookup(&self.sheets, id)?;
        let mut addresses = vec![];
        for (addr, value) in get(sheet, "cells").as_object().ok_or("Invalid cells.")? {
            let (r, c) = point(trim(addr))?;
            if (area.row..=area.end_row).contains(&r)
                && (area.col..=area.end_col).contains(&c)
                && (!get(value, "value").is_null() || value.get("formula").is_some())
            {
                addresses.push(addr.clone());
            }
        }
        for addr in addresses {
            self.write(id, &addr, json!({"value":null}))?;
        }
        Ok(())
    }

    fn preview(mut self, ops: &[Value]) -> Result<Value> {
        for op in ops {
            let kind = text(op, "op");
            match kind {
                "copy_range" | "fill_range" => self.transfer(op)?,
                "clear_range" => self.clear(op)?,
                "convert_to_values" => return Err(CONVERT_UNSUPPORTED.into()),
                "sort_range" | "find_replace" => return Err(demo_limit(kind)),
                "set_cell" | "clear_cell" | "set_formula" => self.edit_cell(op)?,
                "format_range" => {
                    lookup(&self.sheets, text(op, "sheetId"))?;
                }
                "rename_sheet" => {
                    let id = text(op, "sheetId");
                    let name = text(op, "name");
                    let sheet = lookup(&self.sheets, id)?;
                    self.check_name(name)?;
                    self.renames
                        .push(json!({"sheetId":id,"before":text(sheet,"name"),"after":name}));
                    object(sheet_mut(&mut self.sheets, id)?)?.insert("name".into(), name.into());
                }
                _ => self.structural(op, true)?,
            }
        }
        let mut edits = Object::new();
        edits.insert("cellChanges".into(), Value::Array(self.changed));
        edits.insert("sheetRenames".into(), Value::Array(self.renames));
        edits.insert(
            "warnings".into(),
            Value::Array(self.warnings.into_iter().map(Value::String).collect()),
        );
        Ok(Value::Object(edits))
    }

    fn commit(mut self, plan: &Value) -> Result<Value> {
        for change in list(plan, "sheetRenames") {
            object(sheet_mut(&mut self.sheets, text(change, "sheetId"))?)?
                .insert("name".into(), get(change, "after").clone());
        }
        for change in list(plan, "structuralChanges") {
            let op = get(change, "op");
            match text(op, "op") {
                "fill_range" | "copy_range" | "convert_to_values" | "clear_range"
                | "find_replace" | "sort_range" => {}
                _ => self.structural(op, false)?,
            }
        }
        for change in list(plan, "cellChanges") {
            record(
                sheet_mut(&mut self.sheets, text(change, "sheetId"))?,
                "cells",
            )?
            .insert(
                text(change, "address").to_owned(),
                get(change, "after").clone(),
            );
        }
        for change in list(plan, "formatChanges") {
            self.format(change)?;
        }
        Ok(Value::Array(self.sheets))
    }
}

pub(super) fn call(name: &str, args: &[Value]) -> Result<Value> {
    let sheets = array(arg(args, 0));
    if sheets.len() > 10_000
        || cost(arg(args, 0)) > 128 * 1024 * 1024
        || array(arg(args, 1)).len() > 10_000
        || list(arg(args, 1), "structuralChanges").len() > 10_000
        || list(arg(args, 1), "formatChanges").len() > 10_000
    {
        return Err(TOO_LARGE.into());
    }
    let book = Book {
        sheets: sheets.to_vec(),
        changed: vec![],
        renames: vec![],
        warnings: vec![],
        options: arg(args, 2),
        budget: 128 * 1024 * 1024,
    };
    if name == "dsl.preview" {
        book.preview(array(arg(args, 1)))
    } else {
        book.commit(arg(args, 1))
    }
}
