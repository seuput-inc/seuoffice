use std::collections::BTreeSet;

use serde_json::Value;

/// The JSON boundary gives this operation an owned copy of the complete
/// worksheet, including nested ranges, sparse rows, cells and extension data.
/// Only its identity changes. Names must fit Excel's 31 UTF-16 code units.
pub(super) fn run(mut request: Value) -> Result<Value, String> {
    let mut sheet = request
        .get_mut("sheet")
        .ok_or("Missing source sheet")?
        .take();
    let source = sheet["name"].as_str().ok_or("Missing source sheet name")?;
    let id = request["id"].as_str().ok_or("Missing copy id")?;
    if id.is_empty() || sheet["id"] == id {
        return Err("A sheet copy needs a new id".into());
    }
    let names = request["names"]
        .as_array()
        .ok_or("Missing workbook sheet names")?;
    let occupied: BTreeSet<_> = names
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_uppercase)
        .collect();
    let base = source
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .filter(|(name, number)| !name.is_empty() && number.parse::<usize>().is_ok_and(|n| n >= 2))
        .map_or(source, |(name, _)| name);
    // At least one of these distinct candidates is unused.
    for index in 2..=occupied.len() + 2 {
        let suffix = format!(" ({index})");
        let mut length = suffix.len();
        let mut name: String = base
            .chars()
            .take_while(|c| {
                length += c.len_utf16();
                length <= 31
            })
            .collect();
        name.push_str(&suffix);
        if !occupied.contains(&name.to_uppercase()) {
            sheet["name"] = Value::String(name);
            sheet["id"] = Value::String(id.to_owned());
            return Ok(sheet);
        }
    }
    Err("No sheet name available".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_sheet_state_with_a_new_identity() {
        let sheet = json!({
            "id": "s1", "name": "Sheet1", "tabColor": "#112233",
            "cellData": {"0": {"0": {"v": 3, "s": "number"}, "1": {"f": "=A1*2"}}},
            "rowData": {"0": {"h": 31}}, "columnData": {"0": {"w": 95}},
            "mergeData": [{"startRow": 3, "endRow": 4, "startColumn": 0, "endColumn": 1}],
            "freeze": {"xSplit": 1, "ySplit": 2, "startColumn": 1, "startRow": 2},
            "conditionalFormatting": [{"id": "rule", "formula": "A1>0"}],
            "validations": [{"range": "B2:B3", "type": "list"}],
            "filter": {"range": "A1:B3"}
        });
        let mut copy = run(json!({
            "sheet": sheet, "id": "s4", "names": ["Sheet1", "sheet1 (2)", "Sheet1 (4)"]
        }))
        .unwrap();
        assert_eq!(copy["id"], "s4");
        assert_eq!(copy["name"], "Sheet1 (3)");
        copy["id"] = sheet["id"].clone();
        copy["name"] = sheet["name"].clone();
        assert_eq!(copy, sheet);
        copy["cellData"]["0"]["0"]["v"] = json!(19);
        assert_eq!(sheet["cellData"]["0"]["0"]["v"], 3);
    }

    #[test]
    fn preserves_unicode_and_respects_excel_name_length() {
        let sheet_name = format!("{}😀abc", "x".repeat(26));
        let copy = run(json!({
            "sheet": {"name": sheet_name}, "id": "s2", "names": [sheet_name]
        }))
        .unwrap();
        assert_eq!(copy["name"], format!("{} (2)", "x".repeat(26)));
    }

    #[test]
    fn duplicating_a_copy_continues_its_numbering() {
        let copy = run(json!({
            "sheet": {"name": "Team (2)"}, "id": "s3", "names": ["Team", "Team (2)"]
        }))
        .unwrap();
        assert_eq!(copy["name"], "Team (3)");
    }
}
