use super::super::xml::JsonExt;
use serde_json::Value;
use std::collections::HashSet;

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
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

fn fallback_arr<'a>(
    v: &'a Value,
    multi: &str,
    single: &str,
    always_one: bool,
    buf: &'a mut Vec<Value>,
) -> &'a [Value] {
    if v.non_null(multi).is_some() {
        return v.arr_or_empty(multi);
    }
    if let Some(item) = v.non_null(single) {
        buf.push(item.clone());
    } else if always_one {
        buf.push(v.get(single).cloned().unwrap_or(Value::Array(Vec::new())));
    }
    buf
}

pub(super) fn validate(addition: &Value) -> Result<(), String> {
    let name = addition.str_or("name");
    macro_rules! bail_if {
        ($cond:expr, $($arg:tt)+) => {
            if $cond {
                return Err(format!("Pivot \"{name}\" {}", format_args!($($arg)+)));
            }
        };
    }
    let fields = addition.arr_or_empty("fieldNames");
    let rows = addition.arr_or_empty("rowFieldIndices");
    let mut columns_buf = Vec::new();
    let columns = fallback_arr(
        addition,
        "columnFieldIndices",
        "columnFieldIndex",
        false,
        &mut columns_buf,
    );
    let pages = addition.arr_or_empty("pageFieldIndices");
    let values = addition.arr_or_empty("values");
    let in_bounds = |v: &Value| matches_index(number(v), fields.len());
    bail_if!(
        rows.is_empty()
            || rows
                .iter()
                .chain(columns)
                .chain(pages)
                .any(|v| !in_bounds(v))
            || values
                .iter()
                .any(|v| v.get("formula").is_none() && !v.get("fieldIndex").is_some_and(in_bounds)),
        "references a field outside its source."
    );
    let page_levels = addition.arr_or_empty("pageLevelItems");
    let page_items = addition.arr_or_empty("pageItems");
    bail_if!(
        (addition.non_null("pageLevelItems").is_some() && page_levels.len() != pages.len())
            || (addition.non_null("pageItems").is_some()
                && (page_items.len() != pages.len()
                    || page_items.iter().enumerate().any(|(i, v)| {
                        !v.is_null() && !matches_index(number(v), member_count(page_levels, i))
                    }))),
        "has an inconsistent report filter."
    );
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
        let calc_name = value.str_or("calcName").trim();
        bail_if!(
            calc_name.is_empty()
                || !used_names.insert(calc_name.to_lowercase())
                || value.str_or("agg") != "sum",
            "has an invalid calculated field."
        );
        if let Err(error) = super::formula::normalize(value.str_or("formula"), &field_names) {
            return Err(format!(
                "Pivot \"{name}\" has a bad calculated-field formula: {error}"
            ));
        }
    }
    bail_if!(
        !columns.is_empty() && values.len() != 1,
        "with a column field supports exactly one values entry."
    );
    let (mut row_buf, mut col_buf) = (Vec::new(), Vec::new());
    let row_levels = fallback_arr(addition, "rowLevelItems", "rowItems", true, &mut row_buf);
    let col_levels = fallback_arr(
        addition,
        "colLevelItems",
        "columnItems",
        false,
        &mut col_buf,
    );
    for value in values {
        let mode = value.str_or("showDataAs");
        if !matches!(
            mode,
            "percentOf"
                | "percentOfParent"
                | "difference"
                | "percentDiff"
                | "runTotal"
                | "percentOfRunningTotal"
                | "rankAscending"
                | "rankDescending"
        ) {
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
        bail_if!(
            row_level.is_none() && col_level.is_none(),
            "has a base field outside the row/column dimensions."
        );
        if matches!(mode, "percentOf" | "difference" | "percentDiff") {
            let size = match row_level {
                Some(level) => member_count(row_levels, level),
                None => member_count(col_levels, col_level.unwrap_or(0)),
            };
            bail_if!(
                !value
                    .f64_f("baseItemIndex")
                    .is_some_and(|v| matches_index(v, size)),
                "has a missing base item."
            );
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
        bail_if!(
            levels.len() != fields.len(),
            "has {} {axis} levels but no per-level items/lines.",
            fields.len()
        );
        for line in lines {
            let members = line.arr_or_empty("members");
            bail_if!(
                members.is_empty()
                    || members.len() > fields.len()
                    || (line.str_or("t") == "data" && members.len() != fields.len())
                    || members
                        .iter()
                        .enumerate()
                        .any(|(lvl, v)| !matches_index(number(v), member_count(levels, lvl))),
                "has an inconsistent {axis} line."
            );
        }
    }
    let dimensions: Vec<f64> = rows.iter().chain(columns).map(number).collect();
    for grouping in addition.arr_or_empty("groupings") {
        let field = grouping.f64_f("fieldIndex").unwrap_or(f64::NAN);
        let valid = match grouping.str_or("kind") {
            "date" => matches!(grouping.str_or("dateUnit"), "year" | "quarter" | "month"),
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
        bail_if!(
            !dimensions.contains(&field) || !valid,
            "has an invalid field grouping."
        );
    }
    let mut filtered = Vec::new();
    for filter in addition.arr_or_empty("filters") {
        let field = filter.f64_f("field").unwrap_or(f64::NAN);
        let valid = match filter.str_or("kind") {
            "label" => {
                matches!(filter.str_or("op"), "equal" | "contains" | "beginsWith")
                    && filter.get("value").is_some_and(Value::is_string)
            }
            "value" => {
                let op_valid = match filter.str_or("op") {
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
        bail_if!(
            !valid || !dimensions.contains(&field) || filtered.contains(&field),
            "has an invalid pivot filter."
        );
        filtered.push(field);
    }
    for (key, levels) in [
        ("rowHiddenItems", row_levels),
        ("colHiddenItems", col_levels),
    ] {
        for (level, hidden) in addition.arr_or_empty(key).iter().enumerate() {
            bail_if!(
                hidden.as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|i| !matches_index(number(i), member_count(levels, level)))
                }),
                "has an out-of-range hidden item."
            );
        }
    }
    let source = &addition["sourceArea"];
    let width = source.f64_f("endColumn").unwrap_or(f64::NAN)
        - source.f64_f("startColumn").unwrap_or(f64::NAN)
        + 1.0;
    bail_if!(
        width != fields.len() as f64,
        "has {} field names for a {}-column source.",
        fields.len(),
        jscompat::number_to_string(width)
    );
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
