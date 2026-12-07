use super::super::xml::JsonExt;
use serde_json::Value;
use std::collections::HashSet;

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.arr_f(key).unwrap_or(&[])
}
fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}
fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.str_f(key).unwrap_or("")
}
fn member_count(levels: &[Value], index: usize) -> usize {
    levels
        .get(index)
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}
fn matches_index(value: f64, size: usize) -> bool {
    value >= 0.0 && value < size as f64
}

pub(super) fn validate(addition: &Value) -> Result<(), String> {
    let name = string(addition, "name");
    let fields = array(addition, "fieldNames");
    let rows = array(addition, "rowFieldIndices");
    let columns_owned;
    let columns = if addition.non_null("columnFieldIndices").is_some() {
        array(addition, "columnFieldIndices")
    } else {
        columns_owned = addition
            .non_null("columnFieldIndex")
            .cloned()
            .into_iter()
            .collect::<Vec<_>>();
        &columns_owned
    };
    let pages = array(addition, "pageFieldIndices");
    let values = array(addition, "values");
    let in_bounds = |v: &Value| matches_index(number(v), fields.len());
    if rows.is_empty()
        || rows
            .iter()
            .chain(columns)
            .chain(pages)
            .any(|v| !in_bounds(v))
        || values
            .iter()
            .any(|v| v.get("formula").is_none() && !v.get("fieldIndex").is_some_and(in_bounds))
    {
        return Err(format!(
            "Pivot \"{name}\" references a field outside its source."
        ));
    }
    let page_levels = array(addition, "pageLevelItems");
    let page_items = array(addition, "pageItems");
    if (addition.non_null("pageLevelItems").is_some() && page_levels.len() != pages.len())
        || (addition.non_null("pageItems").is_some()
            && (page_items.len() != pages.len()
                || page_items.iter().enumerate().any(|(i, v)| {
                    !v.is_null() && !matches_index(number(v), member_count(page_levels, i))
                })))
    {
        return Err(format!(
            "Pivot \"{name}\" has an inconsistent report filter."
        ));
    }
    let field_names: Vec<String> = fields
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut used_names: HashSet<String> = field_names
        .iter()
        .map(|n| n.trim().to_lowercase())
        .collect();
    for value in values.iter().filter(|v| v.non_null("formula").is_some()) {
        let calc_name = string(value, "calcName").trim();
        if calc_name.is_empty()
            || !used_names.insert(calc_name.to_lowercase())
            || string(value, "agg") != "sum"
        {
            return Err(format!("Pivot \"{name}\" has an invalid calculated field."));
        }
        if let Err(error) = super::formula::normalize(string(value, "formula"), &field_names) {
            return Err(format!(
                "Pivot \"{name}\" has a bad calculated-field formula: {error}"
            ));
        }
    }
    if !columns.is_empty() && values.len() != 1 {
        return Err(format!(
            "Pivot \"{name}\" with a column field supports exactly one values entry."
        ));
    }
    let row_levels_owned;
    let row_levels = if addition.non_null("rowLevelItems").is_some() {
        array(addition, "rowLevelItems")
    } else {
        row_levels_owned = vec![
            addition
                .get("rowItems")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        ];
        &row_levels_owned
    };
    let col_levels_owned;
    let col_levels = if addition.non_null("colLevelItems").is_some() {
        array(addition, "colLevelItems")
    } else {
        col_levels_owned = addition
            .non_null("columnItems")
            .cloned()
            .into_iter()
            .collect::<Vec<_>>();
        &col_levels_owned
    };
    for value in values {
        let mode = string(value, "showDataAs");
        if ![
            "percentOf",
            "percentOfParent",
            "difference",
            "percentDiff",
            "runTotal",
            "percentOfRunningTotal",
            "rankAscending",
            "rankDescending",
        ]
        .contains(&mode)
        {
            continue;
        }
        let Some(base) = value
            .f64_f("baseFieldIndex")
            .filter(|v| matches_index(*v, fields.len()))
        else {
            return Err(format!("Pivot \"{name}\" has a missing base field."));
        };
        let row_level = rows.iter().position(|v| number(v) == base);
        let col_level = columns.iter().position(|v| number(v) == base);
        if row_level.is_none() && col_level.is_none() {
            return Err(format!(
                "Pivot \"{name}\" has a base field outside the row/column dimensions."
            ));
        }
        if ["percentOf", "difference", "percentDiff"].contains(&mode) {
            let size = match row_level {
                Some(level) => member_count(row_levels, level),
                None => member_count(col_levels, col_level.unwrap_or(0)),
            };
            if !value
                .f64_f("baseItemIndex")
                .is_some_and(|v| matches_index(v, size))
            {
                return Err(format!("Pivot \"{name}\" has a missing base item."));
            }
        }
    }
    for (axis, fields, levels_key, lines_key) in [
        ("row", rows, "rowLevelItems", "rowLines"),
        ("column", columns, "colLevelItems", "colLines"),
    ] {
        if fields.len() < 2 {
            continue;
        }
        let (Some(levels), Some(lines)) = (addition.arr_f(levels_key), addition.arr_f(lines_key))
        else {
            return Err(format!(
                "Pivot \"{name}\" has {} {axis} levels but no per-level items/lines.",
                fields.len()
            ));
        };
        if levels.len() != fields.len() {
            return Err(format!(
                "Pivot \"{name}\" has {} {axis} levels but no per-level items/lines.",
                fields.len()
            ));
        }
        for line in lines {
            let members = array(line, "members");
            if members.is_empty()
                || members.len() > fields.len()
                || (string(line, "t") == "data" && members.len() != fields.len())
                || members
                    .iter()
                    .enumerate()
                    .any(|(lvl, v)| !matches_index(number(v), member_count(levels, lvl)))
            {
                return Err(format!("Pivot \"{name}\" has an inconsistent {axis} line."));
            }
        }
    }
    let dimensions: Vec<f64> = rows.iter().chain(columns).map(number).collect();
    for grouping in array(addition, "groupings") {
        let field = grouping.f64_f("fieldIndex").unwrap_or(f64::NAN);
        let valid = match string(grouping, "kind") {
            "date" => ["year", "quarter", "month"].contains(&string(grouping, "dateUnit")),
            "range" => {
                grouping
                    .f64_f("rangeStep")
                    .is_some_and(|n| n.is_finite() && n > 0.0)
                    && grouping
                        .get("rangeStart")
                        .is_none_or(|v| v.as_f64().is_some_and(f64::is_finite))
            }
            _ => false,
        };
        if !dimensions.contains(&field) || !valid {
            return Err(format!("Pivot \"{name}\" has an invalid field grouping."));
        }
    }
    let mut filtered = Vec::new();
    for filter in array(addition, "filters") {
        let field = filter.f64_f("field").unwrap_or(f64::NAN);
        let valid = match string(filter, "kind") {
            "label" => {
                ["equal", "contains", "beginsWith"].contains(&string(filter, "op"))
                    && filter.get("value").is_some_and(Value::is_string)
            }
            "value" => {
                let op_valid = match string(filter, "op") {
                    "top" => filter.f64_f("count").is_some_and(|n| n >= 1.0),
                    "greaterThan" => filter.f64_f("from").is_some(),
                    "between" => filter.f64_f("from").is_some() && filter.f64_f("to").is_some(),
                    _ => false,
                };
                filter
                    .f64_f("dataField")
                    .is_some_and(|n| matches_index(n, values.len()))
                    && op_valid
            }
            _ => false,
        };
        if !valid || !dimensions.contains(&field) || filtered.contains(&field) {
            return Err(format!("Pivot \"{name}\" has an invalid pivot filter."));
        }
        filtered.push(field);
    }
    for (key, levels) in [
        ("rowHiddenItems", row_levels),
        ("colHiddenItems", col_levels),
    ] {
        for (level, hidden) in array(addition, key).iter().enumerate() {
            if hidden.as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|i| !matches_index(number(i), member_count(levels, level)))
            }) {
                return Err(format!("Pivot \"{name}\" has an out-of-range hidden item."));
            }
        }
    }
    let source = &addition["sourceArea"];
    let width = source.f64_f("endColumn").unwrap_or(f64::NAN)
        - source.f64_f("startColumn").unwrap_or(f64::NAN)
        + 1.0;
    if width != fields.len() as f64 {
        return Err(format!(
            "Pivot \"{name}\" has {} field names for a {}-column source.",
            fields.len(),
            jscompat::number_to_string(width)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::json;

    #[test]
    fn validates_field_bounds_before_later_model_constraints() {
        let pivot = json!({"name":"Sales", "fieldNames":["City","Amount"], "rowFieldIndices":[3],
            "values":[{"fieldIndex":1,"agg":"sum"}], "sourceArea":{"startColumn":0,"endColumn":1}});
        assert_eq!(
            validate(&pivot).unwrap_err(),
            "Pivot \"Sales\" references a field outside its source."
        );
    }

    #[test]
    fn validates_multilevel_axis_and_source_width() {
        let pivot = json!({"name":"Sales", "fieldNames":["City","Amount"], "rowFieldIndices":[0],
            "rowItems":["Paris"], "values":[{"fieldIndex":1,"agg":"sum"}],
            "sourceArea":{"startColumn":0,"endColumn":1}});
        assert!(validate(&pivot).is_ok());
        let mut invalid = pivot;
        invalid["rowFieldIndices"] = json!([0, 1]);
        assert_eq!(
            validate(&invalid).unwrap_err(),
            "Pivot \"Sales\" has 2 row levels but no per-level items/lines."
        );
    }
}
