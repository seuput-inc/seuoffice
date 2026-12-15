//! Spreadsheet command expansion. Static edits are planned in input order.
//! A read step is a synchronization point with the live worksheet. Preserve
//! the original index for unchanged commands so omitted properties, decoded
//! values, and host objects need not be reconstructed from the wire.
use crate::js::{lower, trim};
use geometry::{Bounds, address, bounds};
use serde_json::{Value, json};
use std::collections::HashSet;

mod find;
pub(crate) mod geometry;
mod memory;
mod validate;

type Result<T> = std::result::Result<T, String>;
const MAX_RANGE: u64 = 200_000;
const MAX_EDITS: u64 = 2000;
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
const LIMIT: &str = "The batch expands to more than 2000 cell edits.";

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn text<'a>(op: &'a Value, key: &str) -> &'a str {
    op.get(key).map_or("", string)
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn list<'a>(op: &'a Value, key: &str) -> &'a [Value] {
    op.get(key).map_or(&[], array)
}

fn copy_target(op: &Value) -> Result<Bounds> {
    let source = bounds(text(op, "source"))?;
    Ok(bounds(text(op, "target"))?.pasted(source))
}

fn range(op: &Value) -> Result<Bounds> {
    let area = bounds(text(op, "range"))?;
    if area.count() > MAX_RANGE {
        let kind = text(op, "op");
        let suffix = match kind {
            "clear_range" => " — clear it in several ranges.",
            "convert_to_values" => " — convert it in several ranges.",
            "find_replace" => " — replace in several ranges.",
            "sort_range" => " — sort a smaller range.",
            _ => ".",
        };
        return Err(format!("{kind} covers more than 200,000 cells{suffix}"));
    }
    Ok(area)
}

#[derive(Default)]
struct Plan {
    steps: Vec<Value>,
    cells: u64,
    id_bytes: usize,
}

impl Plan {
    // A short command can expand the same sheet id two thousand times.
    fn count(&mut self, n: u64, sheet: &str) -> Result<()> {
        if n > MAX_EDITS - self.cells {
            return Err(LIMIT.into());
        }
        self.cells += n;
        self.id_bytes = self
            .id_bytes
            .saturating_add(sheet.len().saturating_mul(n as usize));
        if self.id_bytes > MAX_OUTPUT {
            return Err("Expanded sheet identifiers exceed the memory limit.".into());
        }
        Ok(())
    }

    fn clear(&mut self, area: Bounds, sheet: &str) -> Result<()> {
        self.count(area.count(), sheet)?;
        for (r, c) in area.points() {
            self.steps
                .push(json!({"write":{"op":"clear_cell","sheetId":sheet,"address":address(r,c)}}));
        }
        Ok(())
    }

    fn expand(&mut self, index: usize, op: &Value) -> Result<()> {
        let kind = text(op, "op");
        let sheet = text(op, "sheetId");
        match kind {
            "set_range" => {
                let values = list(op, "values");
                let first = validate::origin(op, values)?;
                for (r, row) in values.iter().enumerate() {
                    self.count(array(row).len() as u64, sheet)?;
                    for (c, value) in array(row).iter().enumerate() {
                        let addr = address(first.row + r as u32, first.col + c as u32);
                        let write = if string(value).starts_with('=') {
                            json!({"op":"set_formula","sheetId":sheet,"address":addr,"formula":value})
                        } else {
                            json!({"op":"set_cell","sheetId":sheet,"address":addr,"value":value})
                        };
                        self.steps.push(json!({"write":write}));
                    }
                }
                return Ok(());
            }
            "clear_range" | "find_replace" | "sort_range" | "convert_to_values"
            | "format_range" => {
                let area = range(op)?;
                if area.count() <= MAX_EDITS {
                    match kind {
                        "clear_range" => return self.clear(area, sheet),
                        "find_replace" | "sort_range" => {
                            self.steps.push(json!({"read":index}));
                            return Ok(());
                        }
                        _ => {}
                    }
                }
            }
            "fill_range" => geometry::fill(op)?,
            "copy_range" => geometry::copy(op)?,
            "move_range" => {
                geometry::copy(op)?;
                let source = text(op, "source");
                let origin = op
                    .get("sourceSheetId")
                    .and_then(Value::as_str)
                    .unwrap_or(sheet);
                let area = bounds(source)?;
                self.steps.push(json!({"copy":index}));
                if area.count() <= MAX_EDITS {
                    return self.clear(area, origin);
                }
                self.steps
                    .push(json!({"write":{"op":"clear_range","sheetId":origin,"range":source}}));
                return Ok(());
            }
            "add_pivot"
            | "edit_chart"
            | "edit_shape"
            | "add_conditional_format"
            | "set_data_validation"
            | "set_page_setup" => {
                validate::layout(op)?;
                if kind == "add_pivot" {
                    self.steps.push(json!({"pivot":index}));
                    return Ok(());
                }
            }
            "rename_sheet" | "insert_rows" | "delete_rows" | "insert_cols" | "delete_cols"
            | "add_sheet" | "delete_sheet" | "duplicate_sheet" | "set_sheet_hidden"
            | "move_sheet" => {}
            _ => {
                self.count(1, "")?;
                self.steps.push(json!({"pass":index,"count":true}));
                return Ok(());
            }
        }
        self.steps.push(json!({"pass":index}));
        Ok(())
    }
}

fn expand(ops: &[Value]) -> Result<Value> {
    if let Some(error) = validate::batch(ops)? {
        return Ok(json!([{"error":error}]));
    }
    let mut plan = Plan::default();
    for (index, op) in ops.iter().enumerate() {
        if let Err(error) = plan.expand(index, op) {
            // Earlier read steps may still fail first; do not throw past them.
            plan.steps.push(json!({"error":error}));
            break;
        }
    }
    Ok(Value::Array(plan.steps))
}

fn filtered(op: &Value, values: &[Value]) -> Result<Value> {
    let area = bounds(text(op, "source"))?;
    if area.count() > MAX_RANGE {
        return Err(
            "copy_range source covers more than 200,000 cells — copy it in several blocks.".into(),
        );
    }
    let all = op.get("filterColumn").is_none();
    let wanted: HashSet<_> = list(op, "filterValues")
        .iter()
        .map(|value| lower(trim(string(value))))
        .collect();
    let rows: Vec<_> = (area.row..=area.end_row)
        .enumerate()
        .filter_map(|(index, row)| {
            (all || wanted.contains(string(arg(values, index)))).then_some(Value::from(row))
        })
        .collect();
    Ok(if rows.is_empty() {
        Value::Null
    } else {
        Value::Array(rows)
    })
}

pub fn call(name: &str, args: &[Value]) -> Result<Value> {
    let a = arg(args, 0);
    let b = arg(args, 1);
    match name {
        "dsl.expand" | "dsl.batchError" => {
            let ops = array(a);
            if ops.len() > 10_000 {
                return Err("Too many workbook operations.".into());
            }
            if name == "dsl.expand" {
                expand(ops)
            } else {
                Ok(json!(validate::batch(ops)?))
            }
        }
        "dsl.preview" | "dsl.commit" => memory::call(name, args),
        "dsl.copyTarget" => Ok(copy_target(a)?.json()),
        "dsl.filtered" => filtered(a, array(b)),
        "dsl.find" => find::changes(a, array(b)),
        "dsl.replace" => find::replace(
            string(a),
            string(b),
            string(arg(args, 2)),
            arg(args, 3) == true,
            MAX_OUTPUT,
        )
        .map(Value::String),
        _ => Err(format!("Unknown workbook operation: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_overflowing_grids_before_expansion() -> Result<()> {
        let full = bounds("XFD1048576:A1")?;
        assert_eq!(full.count(), 17_179_869_184);
        let op = json!({"op":"clear_range","range":"A1:XFD1048576","sheetId":"s"});
        let steps = expand(&[op])?;
        assert_eq!(
            steps,
            json!([{"error":"clear_range covers more than 200,000 cells — clear it in several ranges."}])
        );
        assert!(bounds("A0").is_err());
        assert!(bounds("A1:B2:C3").is_err());
        assert!(bounds("A4294967295").is_err());
        Ok(())
    }

    #[test]
    fn convert_detects_writes_past_the_paste_anchor() -> Result<()> {
        let paste = json!({"op":"copy_range","sheetId":"s","source":"B1:C2","target":"F4"});
        let convert = json!({"op":"convert_to_values","sheetId":"s","range":"G5"});
        assert!(validate::batch(&[paste.clone(), convert])?.is_some());
        assert!(
            validate::batch(&[
                paste,
                json!({"op":"convert_to_values","sheetId":"s","range":"H5"})
            ])?
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn literal_replacement_respects_utf16_case_and_a_bounded_output() -> Result<()> {
        assert_eq!(find::replace("ıIişΣς", "i", "$1", false, 128)?, "ı$1$1şΣς");
        assert_eq!(find::replace("ÀaΣς", "σ", "$", false, 128)?, "Àa$$");
        assert!(find::replace("xxx", "x", "long", false, 11).is_err());
        let changes = call(
            "dsl.find",
            &[
                json!({"range":"A1:B2","find":"foo","replace":"ok","wholeCell":true}),
                json!([
                    {"value":" Foo "},{"value":"foo","rawValue":12},{"value":"foo","formula":"=A1"},{"value":"foo\n"}
                ]),
            ],
        )?;
        assert_eq!(changes, json!([{"address":"A1","value":"ok"}]));
        Ok(())
    }

    #[test]
    fn preview_tracks_earlier_edits_without_mutating_the_source() -> Result<()> {
        let sheets = json!([{"id":"s","name":"Data","cells":{"A1":{"value":5}}}]);
        let edits = call(
            "dsl.preview",
            &[
                sheets.clone(),
                json!([
                    {"op":"set_formula","sheetId":"s","address":"B1","formula":"=$A1+A$1"},
                    {"op":"fill_range","sheetId":"s","source":"B1","target":"B1:B2"}
                ]),
            ],
        )?;
        let changes = list(&edits, "cellChanges");
        assert_eq!(changes.len(), 3);
        assert_eq!(
            arg(changes, 2).get("after"),
            Some(&json!({"value":null,"formula":"=$A2+A$1"}))
        );
        assert_eq!(
            arg(array(&sheets), 0).get("cells"),
            Some(&json!({"A1":{"value":5}}))
        );
        let next = call("dsl.commit", &[sheets, edits])?;
        assert_eq!(
            arg(array(&next), 0)
                .get("cells")
                .and_then(|cells| cells.get("B2")),
            Some(&json!({"value":null,"formula":"=$A2+A$1"}))
        );
        Ok(())
    }

    #[test]
    fn structural_changes_move_merged_ranges_and_styles_together() -> Result<()> {
        let sheets = json!([{"id":"s","name":"Data","cells":{"A3":{"value":5}},"merges":["A2:B3"],"styles":{"A3":{"bold":true}},"rowHeights":{"3":30}}]);
        let result = call(
            "dsl.commit",
            &[
                sheets,
                json!({"structuralChanges":[{"op":{"op":"delete_rows","sheetId":"s","row":2,"count":1}}]}),
            ],
        )?;
        assert_eq!(
            result,
            json!([{"id":"s","name":"Data","cells":{"A2":{"value":5}},"merges":["A2:B2"],"styles":{"A2":{"bold":true}},"rowHeights":{"2":30}}])
        );
        Ok(())
    }
}
