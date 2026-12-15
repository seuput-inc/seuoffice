//! The redaction record follows sheet copies, renames and structural moves.
use super::{
    package::PackageEditor,
    sheets::next_free_relationship_id,
    structure::{Axis, Span, move_range, parse_shift},
    xml::{self, JsonExt, append_defined_names, escape_text, regex},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const PART: &str = "xl/gxRedactions.json";
const RELS: &str = "xl/_rels/workbook.xml.rels";
const TYPES: &str = "[Content_Types].xml";
const REL_TYPE: &str = "https://schemas.genspark.ai/genoffice/2026/relationships/redactions";

/// A coordinate of a mark: a whole number, which the record reader answers
/// as a float (`1.0`) and a caller's state as an integer.
fn integer(value: &Value, key: &str) -> Result<i64, String> {
    value
        .i64_f(key)
        .or_else(|| {
            value
                .get(key)
                .and_then(Value::as_f64)
                .filter(|number| number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0)
                .map(|number| number as i64)
        })
        .ok_or_else(|| format!("Invalid redaction coordinate {key}."))
}
pub(super) fn moved_mark(mark: &Value, ops: &[Value]) -> Result<Option<Value>, String> {
    let mut value = mark.clone();
    for op in ops.iter().filter(|op| op.get("index").is_some()) {
        if integer(op, "index")? < 0 || integer(op, "count")? <= 0 {
            return Err("Invalid structural operation.".into());
        }
        let kind = op.req_str("kind", "Invalid structural operation.")?;
        let (axis, shift) =
            parse_shift(op)?.ok_or_else(|| format!("Unknown structural operation {kind}."))?;
        let (from, to) = if axis == Axis::Column {
            ("startColumn", "endColumn")
        } else {
            ("startRow", "endRow")
        };
        let span = Span {
            start: integer(&value, from)?,
            end: integer(&value, to)?,
        };
        let Some(moved) = move_range(span, shift)? else {
            return Ok(None);
        };
        let object = value.as_object_mut().ok_or("Invalid redaction mark.")?;
        object.insert(from.into(), json!(moved.start));
        object.insert(to.into(), json!(moved.end));
    }
    Ok(Some(value))
}
fn moved_marks(marks: &[Value], sheet: &str, structural: &[Value]) -> Result<Vec<Value>, String> {
    let ops = match structural
        .iter()
        .find(|op| op.str_f("sheetName") == Some(sheet))
    {
        Some(entry) => entry.opt_arr("ops")?,
        None => &[],
    };
    let mut result = Vec::new();
    for mark in marks {
        if let Some(mark) = moved_mark(mark, ops)? {
            result.push(mark);
        }
    }
    Ok(result)
}
/// Input states are validated by the original redaction record reader.
pub(super) fn rekey(
    states: &[Value],
    plan: Option<&Value>,
    structural: &[Value],
) -> Result<Vec<Value>, String> {
    let plan_arr = |k| match plan {
        Some(p) => p.opt_arr(k),
        None => Ok(&[][..]),
    };
    let (renames, removals, additions) = (
        plan_arr("renames")?,
        plan_arr("removals")?,
        plan_arr("additions")?,
    );
    let renamed: HashMap<&str, &str> = renames
        .iter()
        .filter_map(|v| Some((v.str_f("sheetName")?, v.str_f("newName")?)))
        .collect();
    let removed: HashSet<&str> = removals.iter().filter_map(Value::as_str).collect();
    let added: HashSet<&str> = additions.iter().filter_map(|v| v.str_f("name")).collect();
    let is_added = |state: &Value| {
        state.str_f("sheetName").is_some_and(|name| {
            added.contains(name) && !removed.contains(name) && !renamed.contains_key(name)
        })
    };
    let mut result = Vec::new();
    for state in states.iter().filter(|state| !is_added(state)) {
        let name = state.req_str("sheetName", "Invalid redaction sheet.")?;
        if !removed.contains(name) {
            result.push(json!({
                "sheetName": renamed.get(name).copied().unwrap_or(name),
                "marks": moved_marks(state.opt_arr("marks")?, name, structural)?
            }));
        }
    }
    for addition in additions {
        let name = addition.req_str("name", "Invalid added sheet.")?;
        let source = addition.str_f("sourceSheetName");
        let (mut seen, mut marks) = (HashSet::new(), Vec::new());
        for state in states.iter().filter(|state| {
            (!is_added(state) && source.is_some() && state.str_f("sheetName") == source)
                || (is_added(state) && state.str_f("sheetName") == Some(name))
        }) {
            for mark in state.opt_arr("marks")? {
                let key = serde_json::to_string(&json!([
                    mark.get("startRow"),
                    mark.get("endRow"),
                    mark.get("startColumn"),
                    mark.get("endColumn"),
                    mark.get("label")
                ]))
                .map_err(|e| e.to_string())?;
                if seen.insert(key) {
                    marks.push(mark.clone());
                }
            }
        }
        if !marks.is_empty() {
            result.push(json!({
                "sheetName": name,
                "marks": moved_marks(&marks, name, structural)?
            }));
        }
    }
    Ok(result)
}

/// Prepare the withheld-cell record before cell mutation, as in gateway stage 1457.
pub(super) fn prepare(
    pkg: &mut PackageEditor<'_>,
    touched: &mut HashSet<String>,
    request: &Value,
    original_workbook: &str,
) -> Result<Option<Vec<Value>>, String> {
    let structural = request.opt_arr("structuralOps")?;
    let plan = request.non_null("sheetPlan");
    let mut moves = false;
    for sheet in structural {
        if sheet
            .opt_arr("ops")?
            .iter()
            .any(|op| op.get("index").is_some())
        {
            moves = true;
            break;
        }
    }
    if let Some(plan) = plan {
        let names: Vec<_> = xml::root_elements(original_workbook, "sheet")?
            .into_iter()
            .filter_map(|el| el.attribute("name").map(str::to_owned))
            .collect();
        let order = plan.opt_arr("order")?;
        moves |= !plan.opt_arr("renames")?.is_empty()
            || !plan.opt_arr("removals")?.is_empty()
            || !plan.opt_arr("additions")?.is_empty()
            || order.len() != names.len()
            || order
                .iter()
                .zip(&names)
                .any(|(name, original)| name.as_str() != Some(original.as_str()));
    }
    let states = if let Some(value) = request.non_null("redactionStates") {
        Some(
            value
                .as_array()
                .ok_or("redactionStates must be an array")?
                .clone(),
        )
    } else if moves {
        recorded(pkg, original_workbook)?
    } else {
        None
    };
    let Some(states) = states else {
        return Ok(None);
    };
    let result = rekey(&states, plan, structural)?;
    apply_part(pkg, touched, &result)?;
    Ok(Some(result))
}

fn write_order(states: &[Value]) -> Result<Vec<&Value>, String> {
    let mut result = Vec::new();
    for state in states {
        if !state.opt_arr("marks")?.is_empty() {
            state.req_str("sheetName", "Invalid redaction sheet.")?;
            result.push(state);
        }
    }
    result.sort_by(|left, right| {
        left.str_or("sheetName")
            .encode_utf16()
            .cmp(right.str_or("sheetName").encode_utf16())
    });
    Ok(result)
}

pub(super) fn serialize(states: &[Value]) -> Result<String, String> {
    let mut sheets = Vec::new();
    for state in write_order(states)? {
        let mut marks = state.opt_arr("marks")?.to_vec();
        marks.sort_by_key(|mark| {
            ["startRow", "startColumn", "endRow", "endColumn"]
                .map(|key| mark.i64_f(key).unwrap_or(0))
        });
        let mut output = Vec::new();
        for mark in marks {
            let mut object = serde_json::Map::new();
            for key in ["startRow", "endRow", "startColumn", "endColumn", "label"] {
                object.insert(
                    key.into(),
                    mark.get(key).cloned().ok_or("Invalid redaction mark.")?,
                );
            }
            if let Some(fill) = mark.get("previousFill") {
                object.insert("previousFill".into(), fill.clone());
            }
            output.push(Value::Object(object));
        }
        sheets.push(json!({"name": state.req_str("sheetName", "Invalid redaction sheet.")?, "marks": output}));
    }
    serde_json::to_string_pretty(&json!({"version":1,"sheets":sheets}))
        .map(|s| format!("{s}\n"))
        .map_err(|e| e.to_string())
}

/// The record readers of file-parse answer coordinates as floats (`2.0`);
/// JSON.stringify writes a whole number without its fraction (`2`), and so
/// must a record written back.
fn whole_numbers(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if let Some(float) = number.as_f64().filter(|_| number.is_f64())
                && float.fract() == 0.0
                && float.abs() < 9_007_199_254_740_992.0
            {
                *value = Value::from(float as i64);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(whole_numbers),
        Value::Object(map) => map.values_mut().for_each(whole_numbers),
        _ => {}
    }
}

/// Read an existing record or its defined-name mirror; damaged records fail closed.
pub(super) fn recorded(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
) -> Result<Option<Vec<Value>>, String> {
    let mut damage = None;
    match pkg.has(PART) {
        Ok(true) => match pkg
            .read_text(PART)
            .and_then(|text| file_parse::xlsx::workbook_redaction_part(&text))
        {
            Ok(Value::Array(mut states)) => {
                states.iter_mut().for_each(whole_numbers);
                return Ok(states
                    .iter()
                    .any(|s| s.opt_arr("marks").is_ok_and(|m| !m.is_empty()))
                    .then_some(states));
            }
            Ok(_) => damage = Some("Invalid redaction record.".to_owned()),
            Err(error) => damage = Some(error),
        },
        Ok(false) => {}
        Err(error) => damage = Some(error),
    }
    let result = match file_parse::xlsx::workbook_redaction_mirror(workbook) {
        Ok(Value::Array(states)) if damage.is_none() || !states.is_empty() => Ok(states),
        Ok(_) => Err(damage.unwrap_or_else(|| "Invalid redaction mirror.".into())),
        Err(error) => Err(error),
    }.map_err(|error| format!("The record of the cells hidden from AI cannot be read, so this save cannot move rows, columns or sheets: the hidden cells would no longer be covered. Undo the row, column and sheet changes and save again. ({error})"))?;
    let mut result = result;
    result.iter_mut().for_each(whole_numbers);
    Ok(result
        .iter()
        .any(|s| s.opt_arr("marks").is_ok_and(|m| !m.is_empty()))
        .then_some(result))
}

/// Write or remove the authoritative JSON part and its package declarations.
pub(super) fn apply_part(
    pkg: &mut PackageEditor<'_>,
    touched: &mut HashSet<String>,
    states: &[Value],
) -> Result<(), String> {
    let empty = states.iter().try_fold(true, |empty, state| {
        Ok::<_, String>(empty && state.opt_arr("marks")?.is_empty())
    })?;
    if empty {
        if !pkg.has(PART)? {
            return Ok(());
        }
        pkg.remove_touched(PART, touched);
        let rels = pkg.read_text(RELS)?;
        let matches: Vec<_> = xml::root_elements(&rels, "Relationship")?
            .into_iter()
            .filter(|el| el.attribute("Type") == Some(REL_TYPE))
            .collect();
        pkg.write_if_changed(RELS, &rels, xml::remove_elements(&rels, &matches), touched)?;
        return pkg.remove_override(PART, touched);
    }
    let content = serialize(states)?;
    let exists = pkg.has(PART)?;
    pkg.upsert_touched(PART, content, exists, touched)?;
    let rels = pkg.read_text(RELS)?;
    if !xml::root_elements(&rels, "Relationship")?
        .iter()
        .any(|el| el.attribute("Type") == Some(REL_TYPE))
    {
        let id = next_free_relationship_id(&rels);
        let updated = xml::append_to_root(&rels, "Relationships", |prefix| {
            format!(
                "<{prefix}Relationship Id=\"{id}\" Type=\"{REL_TYPE}\" Target=\"gxRedactions.json\"/>"
            )
        })?;
        pkg.write_touched(RELS, updated, touched)?;
    }
    let types = pkg.read_text(TYPES)?;
    if !xml::root_elements(&types, "Override")?
        .iter()
        .any(|el| el.attribute("PartName") == Some("/xl/gxRedactions.json"))
    {
        let updated = xml::append_to_root(&types, "Types", |prefix| {
            format!(
                "<{prefix}Override PartName=\"/xl/gxRedactions.json\" ContentType=\"application/json\"/>"
            )
        })?;
        pkg.write_touched(TYPES, updated, touched)?;
    }
    Ok(())
}

fn mirror_formula(sheet: usize, mark: &Value, label: &str) -> Result<String, String> {
    let payload = json!({"v":1,"sheet":sheet,"from":[integer(mark,"startRow")?,integer(mark,"startColumn")?],"to":[integer(mark,"endRow")?,integer(mark,"endColumn")?],"label":label});
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    Ok(format!("\"{}\"", json.replace('"', "\"\"")))
}

/// Replace the hidden defined-name mirror without changing unrelated workbook XML.
pub(super) fn apply_mirror(
    workbook: &str,
    states: &[Value],
    sheet_order: &[String],
) -> Result<String, String> {
    let mirror_re = regex(r"^_gxRedaction_\d+$")?;
    let mut removed = Vec::new();
    for element in xml::root_elements(workbook, "definedName")? {
        if let Some(name) = element.attribute("name")
            && mirror_re.try_test(name).map_err(|e| e.to_string())?
        {
            removed.push(element);
        }
    }
    let stripped = xml::remove_elements(workbook, &removed);
    let mut additions = Vec::new();
    for state in write_order(states)? {
        let Some(sheet) = sheet_order
            .iter()
            .position(|name| Some(name.as_str()) == state.str_f("sheetName"))
        else {
            continue;
        };
        for mark in state.opt_arr("marks")? {
            let label = mark.req_str("label", "Invalid redaction label.")?;
            let overhead = mirror_formula(sheet, mark, "")?.chars().count();
            let room = 255usize.saturating_sub(overhead);
            let label = if label.chars().count() <= room {
                label.to_owned()
            } else {
                let mut shortened: String = label.chars().take(room.saturating_sub(1)).collect();
                shortened.push('…');
                shortened
            };
            let formula = escape_text(&mirror_formula(sheet, mark, &label)?);
            additions.push(format!(
                "<definedName name=\"_gxRedaction_{}\" hidden=\"1\">{formula}</definedName>",
                additions.len() + 1
            ));
        }
    }
    if additions.is_empty() {
        return Ok(stripped);
    }
    append_defined_names(&stripped, &additions.concat())
}

#[cfg(test)]
mod tests {
    use super::super::package::MemSource;
    use super::*;
    #[test]
    fn a_recorded_mark_keeps_whole_coordinates_whole() {
        let record = r#"{"version":1,"sheets":[{"name":"S","marks":[{"startRow":1,"endRow":3,"startColumn":2,"endColumn":2,"label":"l"}]}]}"#;
        let mut source = MemSource::new([(PART, record)]);
        let mut pkg = PackageEditor::new(&mut source);
        let states = recorded(&mut pkg, "<workbook><sheets/></workbook>")
            .unwrap()
            .unwrap();
        // JSON.stringify writes the column 2 as 2: a record the planner did not
        // move keeps its bytes
        assert_eq!(
            serde_json::to_string(&states[0]["marks"][0]).unwrap(),
            r#"{"startRow":1,"endRow":3,"startColumn":2,"endColumn":2,"label":"l"}"#
        );
    }
    #[test]
    fn a_recorded_mark_moves_with_an_inserted_row() {
        // the record reader of file-parse answers its coordinates as numbers
        // with a fraction part, as JSON.parse does: 1.0 is the row 1
        let record = r#"{"version":1,"sheets":[{"name":"S","marks":[{"startRow":1,"endRow":3,"startColumn":2,"endColumn":2,"label":"l"}]}]}"#;
        let states = file_parse::xlsx::workbook_redaction_part(record).unwrap();
        let marks = states[0]["marks"].as_array().unwrap();
        let structural = [
            json!({ "sheetName": "S", "ops": [{ "kind": "insert-rows", "index": 0, "count": 2 }] }),
        ];
        let moved = moved_marks(marks, "S", &structural).unwrap();
        assert_eq!(moved[0]["startRow"], json!(3));
        assert_eq!(moved[0]["endRow"], json!(5));
    }
    #[test]
    fn clearing_last_mark_removes_part_and_only_its_declarations() {
        let rels = format!(
            "<Relationships><Relationship Id=\"rId1\" Type=\"{REL_TYPE}\" Target=\"gxRedactions.json\"/><Relationship Id=\"rId2\" Type=\"other\" Target=\"other.xml\"/></Relationships>"
        );
        let types = "<Types><Override PartName=\"/xl/gxRedactions.json\" ContentType=\"application/json\"/><Override PartName=\"/other\" ContentType=\"x\"/></Types>";
        let mut source = MemSource::new([(PART, "{}"), (RELS, rels.as_str()), (TYPES, types)]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        apply_part(&mut pkg, &mut touched, &[]).unwrap();
        let plan = pkg.into_plan(touched);
        assert_eq!(plan.removed_entries, vec![PART]);
        assert!(
            plan.replaced.iter().any(|(path, text)| path == RELS
                && text.contains("rId2")
                && !text.contains(REL_TYPE))
        );
        assert!(plan.replaced.iter().any(|(path, text)| path == TYPES
            && text.contains("/other")
            && !text.contains("/xl/gxRedactions.json")));
    }
    #[test]
    fn mirror_roundtrips_withheld_coordinates_without_exposing_text() {
        let workbook = r#"<workbook><sheets><sheet name="Data" r:id="rId1"/></sheets></workbook>"#;
        let states = vec![
            json!({"sheetName":"Data","marks":[{"startRow":2,"endRow":4,"startColumn":0,"endColumn":1,"label":"private"}]}),
        ];
        let written = apply_mirror(workbook, &states, &["Data".into()]).unwrap();
        let read = file_parse::xlsx::workbook_redaction_mirror(&written).unwrap();
        assert_eq!(read[0]["marks"][0]["startRow"], 2.0);
        assert_eq!(read[0]["marks"][0]["endColumn"], 1.0);
    }
    #[test]
    fn copied_mark_keeps_previous_fill_and_uses_copy_operations() {
        let states = vec![
            json!({"sheetName":"Old","marks":[{"startRow":1,"endRow":1,"startColumn":0,"endColumn":0,"label":"secret","previousFill":"#abc"}]}),
        ];
        let plan = json!({"renames":[{"sheetName":"Old","newName":"New"}],"additions":[{"name":"Copy","sourceSheetName":"Old"}]});
        let ops =
            vec![json!({"sheetName":"Copy","ops":[{"kind":"insert-rows","index":0,"count":2}]})];
        let result = rekey(&states, Some(&plan), &ops).unwrap();
        assert_eq!(result[0]["sheetName"], "New");
        assert_eq!(result[1]["marks"][0]["startRow"], 3);
        assert_eq!(result[1]["marks"][0]["previousFill"], "#abc");
    }
}
