//! A new pivot from a source grid (`buildPivotLayout` of pivot-layout): the
//! output the app bakes into cells and the definition the save planner writes
//! as OOXML. The app and the CLI both call it, then place the result.
use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::engine::{needs_base_field, needs_base_item};
use crate::filters::{Filter, LabelFilter, LabelOp, ValueFilter, ValueOp};
use crate::formula::{self, Ast};
use crate::grouping::Grouping;
use crate::js::{OrderedMap, at, lower, to_number, trim};
use crate::model::cell_at;
use crate::wire::{Cell, PivotError, Result, is_undefined, js_number, num, opt_num};

/// The captions of subtotal and grand-total lines.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Labels {
    pub subtotal: String,
    pub grand_total: String,
}

impl Default for Labels {
    fn default() -> Self {
        Labels {
            subtotal: "Subtotal".into(),
            grand_total: "Grand Total".into(),
        }
    }
}

/// The source grid's row limit, its header row included.
pub const SOURCE_ROW_LIMIT: usize = 10_001;
pub const SOURCE_COL_LIMIT: usize = 200;

fn template(code: &str) -> &'static str {
    match code {
        "sourceNeedsRows" => "The pivot source needs a header row plus data rows.",
        "sourceRowLimit" => "The pivot source is limited to 10,000 data rows.",
        "sourceColLimit" => "The pivot source is limited to 200 columns.",
        "headerBlank" => "Every source header cell must be non-blank.",
        "headerDuplicate" => "Source header names must be unique.",
        "fieldNotHeader" => "Field \"{label}\" is not a source header.",
        "calcFieldNameClash" => {
            "The calculated field \"{name}\" cannot share a name with a source header."
        }
        "calcFieldNameDuplicate" => "Calculated field names must be unique.",
        "valueFilterFieldMissing" => {
            "The value filter references value field {index}, which does not exist."
        }
        "tooManyRowItems" => "The pivot has more than 10,000 row items.",
        "tooManyColItems" => "The pivot has more than 1,000 column items.",
        "tooManyColLines" => "The pivot has more than 1,000 column lines.",
        "tooManyRowLines" => "The pivot has more than 20,000 row lines.",
        "needsValues" => "The pivot needs one values entry.",
        "pageItemMissing" => "Report filter item \"{item}\" is not a member of field \"{label}\".",
        "baseFieldMissing" => "The \"show values as\" mode of a value field needs a base field.",
        "baseFieldNotAxis" => "Base field \"{label}\" must sit on the pivot rows or columns.",
        "baseItemMissing" => "Base item \"{item}\" is not a member of field \"{label}\".",
        _ => "",
    }
}

/// `String(value)` of a message value.
fn value_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => Cell::from_json(other).js_string(),
    }
}

/// The message of a `PivotLayoutError`: each `{key}` is
/// `String(params[key] ?? '{key}')`.
pub fn message(code: &str, params: &[(&str, Value)]) -> String {
    let text = template(code);
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let word = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(tail.len());
        if word > 0 && tail[word..].starts_with('}') {
            let key = &tail[..word];
            match params
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value)
            {
                Some(value) if !value.is_null() && !is_undefined(Some(value)) => {
                    out.push_str(&value_string(value));
                }
                _ => {
                    out.push('{');
                    out.push_str(key);
                    out.push('}');
                }
            }
            rest = &tail[word + 1..];
        } else {
            out.push('{');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

fn fail<T>(code: &'static str, params: Vec<(&'static str, Value)>) -> Result<T> {
    Err(PivotError::Layout { code, params })
}

fn type_error<T>(what: &str) -> Result<T> {
    Err(PivotError::Type(what.to_string()))
}

fn caption_prefix(agg: &Value) -> &'static str {
    match agg.as_str() {
        Some("sum") => "Sum",
        Some("count") | Some("countNums") => "Count",
        Some("average") => "Average",
        Some("max") => "Max",
        Some("min") => "Min",
        Some("product") => "Product",
        Some("stdDev") => "StdDev",
        Some("stdDevp") => "StdDevp",
        Some("var") => "Var",
        Some("varp") => "Varp",
        _ => "undefined",
    }
}

fn is_percent_mode(mode: Option<&str>) -> bool {
    mode.is_some_and(|mode| {
        !matches!(
            mode,
            "difference" | "runTotal" | "rankAscending" | "rankDescending" | "index"
        )
    })
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Object(_) => js_number(value).is_none_or(|n| n != 0.0 && !n.is_nan()),
        Value::Array(_) => true,
    }
}

/// `Array.isArray(value) ? value : [value]`
fn as_list(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.clone(),
        Some(other) => vec![other.clone()],
        None => vec![Value::Null],
    }
}

/// `pivot-layout`'s numeric reading of a cell, the one a refresh agrees with:
/// a text holding a number is one; blank and unparseable cells are not.
fn numeric_value(value: &Cell) -> Option<f64> {
    let numeric = match value {
        Cell::Undefined | Cell::Null => return None,
        Cell::Str(text) if text.is_empty() => return None,
        Cell::Num(number) => *number,
        other => to_number(trim(&other.js_string())),
    };
    numeric.is_finite().then_some(numeric)
}

struct Base {
    column: bool,
    level: usize,
    items: Vec<String>,
    visible: Vec<usize>,
    base_item_index: Option<usize>,
}

struct Spec {
    field_index: i64,
    agg: Value,
    num_fmt: Option<Value>,
    show_data_as: Option<String>,
    base_field_label: Option<Value>,
    base_item_label: Option<Value>,
    base: Option<Base>,
    name: Option<String>,
    formula: Option<Value>,
    calc_name: Option<Value>,
    caption: String,
    ast: Option<Ast>,
}

struct Page {
    field: Value,
    item: Option<Value>,
}

/// `buildPivotLayout(grid, op, labels)`
pub fn build(grid: &[Vec<Cell>], op: &Value, labels: &Labels) -> Result<Value> {
    if grid.len() < 2 {
        return fail("sourceNeedsRows", vec![]);
    }
    if grid.len() > SOURCE_ROW_LIMIT {
        return fail("sourceRowLimit", vec![]);
    }
    if grid[0].len() > SOURCE_COL_LIMIT {
        return fail("sourceColLimit", vec![]);
    }
    let field_names: Vec<String> = grid[0]
        .iter()
        .map(|value| trim(&value.string_or_empty()).to_owned())
        .collect();
    if field_names.iter().any(String::is_empty) {
        return fail("headerBlank", vec![]);
    }
    if field_names
        .iter()
        .map(|name| lower(name))
        .collect::<HashSet<_>>()
        .len()
        != field_names.len()
    {
        return fail("headerDuplicate", vec![]);
    }
    let field_index = |label: &Value| -> Result<usize> {
        label
            .as_str()
            .and_then(|label| field_names.iter().position(|name| name == label))
            .map_or_else(
                || fail("fieldNotHeader", vec![("label", label.clone())]),
                Ok,
            )
    };

    let row_fields_list = as_list(op.get("rowFields"));
    let row_field_indices = row_fields_list
        .iter()
        .map(field_index)
        .collect::<Result<Vec<_>>>()?;
    let levels = row_field_indices.len();
    let column_value = op
        .get("columnField")
        .filter(|value| !is_undefined(Some(value)));
    let column_fields_list = match column_value {
        None => Vec::new(),
        some => as_list(some),
    };
    let column_field_indices = column_fields_list
        .iter()
        .map(field_index)
        .collect::<Result<Vec<_>>>()?;
    let col_levels = column_field_indices.len();

    let pages: Vec<Page> = match op.get("pageFields") {
        Some(Value::Array(entries)) => entries
            .iter()
            .map(|entry| match entry {
                Value::String(_) => Page {
                    field: entry.clone(),
                    item: None,
                },
                other => Page {
                    field: other.get("field").cloned().unwrap_or(Value::Null),
                    item: other
                        .get("item")
                        .filter(|item| !is_undefined(Some(item)))
                        .cloned(),
                },
            })
            .collect(),
        _ => Vec::new(),
    };
    let page_field_indices = pages
        .iter()
        .map(|page| field_index(&page.field))
        .collect::<Result<Vec<_>>>()?;

    let mut groupings_out: Vec<Value> = Vec::new();
    let mut grouping_by_field: HashMap<usize, Grouping> = HashMap::new();
    if let Some(Value::Array(rules)) = op.get("groupings") {
        for rule in rules {
            let field = field_index(rule.get("field").unwrap_or(&Value::Null))?;
            let mut out = Map::new();
            out.insert("fieldIndex".into(), json!(field));
            let mut rest = Map::new();
            if let Value::Object(entries) = rule {
                for (key, value) in entries {
                    if key != "field" {
                        out.insert(key.clone(), value.clone());
                        rest.insert(key.clone(), value.clone());
                    }
                }
            }
            grouping_by_field.insert(field, Grouping::from_json(&Value::Object(rest)));
            groupings_out.push(Value::Object(out));
        }
    }
    let dim_group_value = |field: usize, row: &[Cell]| -> (String, Option<f64>) {
        let value = row.get(field).unwrap_or(&Cell::Undefined);
        match grouping_by_field.get(&field) {
            Some(grouping) => grouping.group_value(value),
            None => (value.string_or_empty(), None),
        }
    };
    let dim_value = |field: usize, row: &[Cell]| dim_group_value(field, row).0;

    let mut specs: Vec<Spec> = Vec::new();
    for value in op
        .get("values")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let formula_value = value.get("formula").filter(|f| !is_undefined(Some(f)));
        let is_calc = formula_value.is_some();
        let field = value.get("field").cloned().unwrap_or(Value::Null);
        if is_calc {
            let Some(field_text) = field.as_str() else {
                return type_error("value.field.trim is not a function");
            };
            let key = lower(trim(field_text));
            if field_names.iter().any(|name| lower(name) == key) {
                return fail("calcFieldNameClash", vec![("name", field.clone())]);
            }
        }
        let field_index = if is_calc {
            -1
        } else {
            field_index(&field)? as i64
        };
        let agg = value.get("agg").cloned().unwrap_or(Value::Null);
        let show_data_as = value
            .get("showDataAs")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let num_fmt = match value
            .get("numFmt")
            .filter(|v| !v.is_null() && !is_undefined(Some(v)))
        {
            Some(format) => Some(format.clone()),
            None => is_percent_mode(show_data_as.as_deref()).then(|| json!("0.00%")),
        };
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .map(|name| trim(name).to_owned())
            .filter(|name| !name.is_empty());
        let caption = name
            .clone()
            .unwrap_or_else(|| format!("{} of {}", caption_prefix(&agg), value_string(&field)));
        let ast = match formula_value {
            Some(text) => {
                let Some(text) = text.as_str() else {
                    return type_error("formula.replace is not a function");
                };
                Some(formula::parse(text, &field_names)?)
            }
            None => None,
        };
        specs.push(Spec {
            field_index,
            agg,
            num_fmt,
            show_data_as,
            base_field_label: value
                .get("baseField")
                .filter(|v| !is_undefined(Some(v)))
                .cloned(),
            base_item_label: value
                .get("baseItem")
                .filter(|v| !is_undefined(Some(v)))
                .cloned(),
            base: None,
            name,
            formula: formula_value.cloned(),
            calc_name: is_calc.then(|| field.clone()),
            caption,
            ast,
        });
    }
    // unique captions: a repeat takes Excel's number, carried as its name
    let mut seen_captions: HashMap<String, usize> = HashMap::new();
    for spec in &mut specs {
        let key = lower(&spec.caption);
        let seen = seen_captions.get(&key).copied().unwrap_or(0);
        seen_captions.insert(key, seen + 1);
        if seen > 0 {
            spec.caption = format!("{}{}", spec.caption, seen + 1);
            spec.name = Some(spec.caption.clone());
        }
    }
    let calc_keys: Vec<String> = specs
        .iter()
        .filter_map(|spec| spec.calc_name.as_ref())
        .map(|name| lower(trim(&value_string(name))))
        .collect();
    if calc_keys.iter().collect::<HashSet<_>>().len() != calc_keys.len() {
        return fail("calcFieldNameDuplicate", vec![]);
    }

    let all_rows = &grid[1..];
    // a report filter's members come from every source row; a selected item
    // then narrows the rows the rest of the report sees
    let page_level_items: Vec<Vec<String>> = page_field_indices
        .iter()
        .map(|&field| {
            let mut items: Vec<String> = Vec::new();
            let mut seen = HashSet::new();
            for row in all_rows {
                let label = cell_at(row, field as f64).string_or_empty();
                if seen.insert(label.clone()) {
                    items.push(label);
                }
            }
            items
        })
        .collect();
    let mut page_items: Vec<Option<usize>> = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let Some(item) = &page.item else {
            page_items.push(None);
            continue;
        };
        let found = item.as_str().and_then(|item| {
            page_level_items[index]
                .iter()
                .position(|label| label == item)
        });
        match found {
            Some(at) => page_items.push(Some(at)),
            None => {
                return fail(
                    "pageItemMissing",
                    vec![("item", item.clone()), ("label", page.field.clone())],
                );
            }
        }
    }
    let data_rows: Vec<usize> = (0..all_rows.len())
        .filter(|&row| {
            page_items
                .iter()
                .enumerate()
                .all(|(index, item)| match item {
                    None => true,
                    Some(item) => {
                        cell_at(&all_rows[row], page_field_indices[index] as f64).string_or_empty()
                            == page_level_items[index][*item]
                    }
                })
        })
        .collect();

    // one member list per level, first seen first (the shared items' order)
    let collect_levels = |indices: &[usize]| {
        let mut items: Vec<Vec<String>> = vec![Vec::new(); indices.len()];
        let mut sorts: Vec<HashMap<String, Option<f64>>> = vec![HashMap::new(); indices.len()];
        for row in all_rows {
            for (level, &field) in indices.iter().enumerate() {
                let (key, sort) = dim_group_value(field, row);
                if !sorts[level].contains_key(&key) {
                    items[level].push(key.clone());
                    sorts[level].insert(key, sort);
                }
            }
        }
        // grouped levels sort by bucket; pass-through labels keep their order after them
        for (level, &field) in indices.iter().enumerate() {
            if !grouping_by_field.contains_key(&field) {
                continue;
            }
            let sort = &sorts[level];
            jscompat::sort_by_number(&mut items[level], |a, b| {
                match (
                    sort.get(a).copied().flatten(),
                    sort.get(b).copied().flatten(),
                ) {
                    (Some(a), Some(b)) => a - b,
                    (Some(_), None) => -1.0,
                    (None, Some(_)) => 1.0,
                    (None, None) => 0.0,
                }
            });
        }
        items
    };
    let level_items = collect_levels(&row_field_indices);
    let col_level_items = collect_levels(&column_field_indices);
    if level_items.iter().any(|items| items.len() > 10_000) {
        return fail("tooManyRowItems", vec![]);
    }
    if col_level_items.iter().any(|items| items.len() > 1_000) {
        return fail("tooManyColItems", vec![]);
    }

    let aggregate = |rows: &[usize], spec: &Spec| -> Option<f64> {
        let column = |field: usize| {
            rows.iter()
                .map(move |row| all_rows[*row].get(field).unwrap_or(&Cell::Undefined))
        };
        if let Some(ast) = &spec.ast {
            return ast.evaluate(&mut |name| {
                let field = field_names
                    .iter()
                    .position(|label| label == name)
                    .unwrap_or(usize::MAX);
                Some(
                    column(field)
                        .filter_map(numeric_value)
                        .fold(0.0, |total, value| total + value),
                )
            });
        }
        let field = usize::try_from(spec.field_index).unwrap_or(usize::MAX);
        if spec.agg.as_str() == Some("count") {
            return Some(column(field).filter(|value| !value.is_blank()).count() as f64);
        }
        let numbers: Vec<f64> = column(field).filter_map(numeric_value).collect();
        if spec.agg.as_str() == Some("countNums") {
            return Some(numbers.len() as f64);
        }
        if numbers.is_empty() {
            return None;
        }
        let count = numbers.len() as f64;
        let sum = || numbers.iter().fold(0.0, |total, value| total + value);
        let squares = |mean: f64| {
            numbers
                .iter()
                .fold(0.0, |total, value| total + (value - mean) * (value - mean))
        };
        match spec.agg.as_str() {
            Some("sum") => Some(sum()),
            Some("product") => Some(numbers.iter().fold(1.0, |total, value| total * value)),
            Some("average") => Some(sum() / count),
            Some("max") => numbers
                .iter()
                .copied()
                .reduce(|max, value| if value > max { value } else { max }),
            Some("min") => numbers
                .iter()
                .copied()
                .reduce(|min, value| if value < min { value } else { min }),
            Some(agg @ ("var" | "stdDev")) => {
                // sample statistics; one value is blank here where Excel shows #DIV/0!
                if numbers.len() < 2 {
                    return None;
                }
                let variance = squares(sum() / count) / (count - 1.0);
                Some(if agg == "var" {
                    variance
                } else {
                    variance.sqrt()
                })
            }
            Some(agg @ ("varp" | "stdDevp")) => {
                let variance = squares(sum() / count) / count;
                Some(if agg == "varp" {
                    variance
                } else {
                    variance.sqrt()
                })
            }
            _ => None,
        }
    };

    let mut filter_entries: Vec<Filter> = Vec::new();
    if let Some(Value::Array(filters)) = op.get("filters") {
        for filter in filters {
            let field = field_index(filter.get("field").unwrap_or(&Value::Null))? as f64;
            if filter.get("kind").and_then(Value::as_str) == Some("label") {
                filter_entries.push(Filter::Label(LabelFilter {
                    field,
                    op: match filter.get("op").and_then(Value::as_str) {
                        Some("contains") => LabelOp::Contains,
                        Some("beginsWith") => LabelOp::BeginsWith,
                        _ => LabelOp::Equal,
                    },
                    value: filter.get("value").map(value_string).unwrap_or_default(),
                }));
            } else {
                filter_entries.push(Filter::Value(ValueFilter {
                    field,
                    data_field: filter
                        .get("valueIndex")
                        .and_then(js_number)
                        .unwrap_or(f64::NAN),
                    op: match filter.get("op").and_then(Value::as_str) {
                        Some("greaterThan") => ValueOp::GreaterThan,
                        Some("between") => ValueOp::Between,
                        _ => ValueOp::Top,
                    },
                    count: filter.get("count").and_then(js_number),
                    from: filter.get("from").and_then(js_number),
                    to: filter.get("to").and_then(js_number),
                }));
            }
        }
    }
    // label filters pick members; value filters aggregate each candidate over
    // the rows the filters so far let through
    let members_of_field = |field: usize| -> &[String] {
        if let Some(level) = row_field_indices.iter().position(|f| *f == field) {
            return &level_items[level];
        }
        match column_field_indices.iter().position(|f| *f == field) {
            Some(level) => &col_level_items[level],
            None => &[],
        }
    };
    let mut hidden_by_field: OrderedMap<usize, HashSet<String>> = OrderedMap::default();
    for filter in &filter_entries {
        let Filter::Label(filter) = filter else {
            continue;
        };
        let field = filter.field as usize;
        let mut hidden = hidden_by_field.get(&field).cloned().unwrap_or_default();
        for member in members_of_field(field) {
            if !filter.matches(member) {
                hidden.insert(member.clone());
            }
        }
        hidden_by_field.set(field, hidden);
    }
    let row_visible = |hidden_by_field: &OrderedMap<usize, HashSet<String>>, row: &[Cell]| {
        hidden_by_field
            .iter()
            .all(|(field, hidden)| !hidden.contains(&dim_value(*field, row)))
    };
    for filter in &filter_entries {
        let Filter::Value(filter) = filter else {
            continue;
        };
        let Some(spec) = at(&specs, filter.data_field) else {
            return fail(
                "valueFilterFieldMissing",
                vec![("index", num(filter.data_field + 1.0))],
            );
        };
        let field = filter.field as usize;
        let label_rows: Vec<usize> = data_rows
            .iter()
            .copied()
            .filter(|row| row_visible(&hidden_by_field, &all_rows[*row]))
            .collect();
        let mut hidden = hidden_by_field.get(&field).cloned().unwrap_or_default();
        let candidates: Vec<String> = members_of_field(field)
            .iter()
            .filter(|member| !hidden.contains(*member))
            .cloned()
            .collect();
        let totals: Vec<(String, Option<f64>)> = candidates
            .iter()
            .map(|member| {
                let rows: Vec<usize> = label_rows
                    .iter()
                    .copied()
                    .filter(|row| dim_value(field, &all_rows[*row]) == *member)
                    .collect();
                (member.clone(), aggregate(&rows, spec))
            })
            .collect();
        let kept: HashSet<String> = filter.allowed(&totals).into_iter().collect();
        for member in candidates {
            if !kept.contains(&member) {
                hidden.insert(member);
            }
        }
        hidden_by_field.set(field, hidden);
    }
    let visible_rows: Vec<usize> = data_rows
        .iter()
        .copied()
        .filter(|row| row_visible(&hidden_by_field, &all_rows[*row]))
        .collect();
    let hidden_indexes = |indices: &[usize], items: &[Vec<String>]| -> Vec<Vec<usize>> {
        indices
            .iter()
            .enumerate()
            .map(|(level, field)| match hidden_by_field.get(field) {
                None => Vec::new(),
                Some(hidden) => items[level]
                    .iter()
                    .enumerate()
                    .filter(|(_, member)| hidden.contains(*member))
                    .map(|(index, _)| index)
                    .collect(),
            })
            .collect()
    };
    let row_hidden_items = hidden_indexes(&row_field_indices, &level_items);
    let col_hidden_items = hidden_indexes(&column_field_indices, &col_level_items);

    // "show values as" bases, resolved once the members and the hidden ones
    // are known: a base outside the axes, or an item outside its field, fails
    for spec in &mut specs {
        let Some(mode) = spec.show_data_as.clone() else {
            continue;
        };
        if !needs_base_field(&mode) {
            continue;
        }
        let Some(label) = spec.base_field_label.clone() else {
            return fail("baseFieldMissing", vec![]);
        };
        let field = field_index(&label)?;
        let row_level = row_field_indices.iter().position(|f| *f == field);
        let column_level = column_field_indices.iter().position(|f| *f == field);
        let (column, level) = match (row_level, column_level) {
            (Some(level), _) => (false, level),
            (None, Some(level)) => (true, level),
            (None, None) => return fail("baseFieldNotAxis", vec![("label", label)]),
        };
        let items = if column {
            &col_level_items[level]
        } else {
            &level_items[level]
        };
        let hidden: HashSet<usize> = if column {
            col_hidden_items[level].iter().copied().collect()
        } else {
            row_hidden_items[level].iter().copied().collect()
        };
        let mut base_item_index = None;
        if needs_base_item(&mode) {
            let item_label = spec.base_item_label.clone().unwrap_or_else(|| json!(""));
            let found = item_label
                .as_str()
                .and_then(|item| items.iter().position(|member| member == item));
            match found {
                Some(found) => base_item_index = Some(found),
                None => {
                    return fail(
                        "baseItemMissing",
                        vec![("item", item_label), ("label", label)],
                    );
                }
            }
        }
        spec.base = Some(Base {
            column,
            level,
            items: items.clone(),
            visible: (0..items.len())
                .filter(|index| !hidden.contains(index))
                .collect(),
            base_item_index,
        });
    }

    // each visible row's member on every axis level
    let row_dims: Vec<Vec<String>> = visible_rows
        .iter()
        .map(|row| {
            row_field_indices
                .iter()
                .map(|f| dim_value(*f, &all_rows[*row]))
                .collect()
        })
        .collect();
    let col_dims: Vec<Vec<String>> = visible_rows
        .iter()
        .map(|row| {
            column_field_indices
                .iter()
                .map(|f| dim_value(*f, &all_rows[*row]))
                .collect()
        })
        .collect();
    let mut combo_keys: HashSet<String> = HashSet::new();
    let mut col_combo_keys: HashSet<String> = HashSet::new();
    for (row, col) in row_dims.iter().zip(&col_dims) {
        for length in 1..=row.len() {
            combo_keys.insert(row[..length].join("\u{0}"));
        }
        for length in 1..=col.len() {
            col_combo_keys.insert(col[..length].join("\u{0}"));
        }
    }

    // column lines without the grand total: data columns on the last level, a
    // subtotal column after each member of the others
    let mut col_lines: Vec<(bool, Vec<usize>)> = Vec::new();
    let mut col_line_paths: Vec<Vec<String>> = Vec::new();
    fn emit_columns(
        items: &[Vec<String>],
        combos: &HashSet<String>,
        path: &mut Vec<String>,
        indices: &mut Vec<usize>,
        depth: usize,
        lines: &mut Vec<(bool, Vec<usize>)>,
        paths: &mut Vec<Vec<String>>,
    ) {
        for (member_index, member) in items[depth].iter().enumerate() {
            path.push(member.clone());
            indices.push(member_index);
            if combos.contains(&path.join("\u{0}")) {
                if depth == items.len() - 1 {
                    lines.push((true, indices.clone()));
                    paths.push(path.clone());
                } else {
                    emit_columns(items, combos, path, indices, depth + 1, lines, paths);
                    lines.push((false, indices.clone()));
                    paths.push(path.clone());
                }
            }
            path.pop();
            indices.pop();
        }
    }
    if col_levels > 0 {
        emit_columns(
            &col_level_items,
            &col_combo_keys,
            &mut Vec::new(),
            &mut Vec::new(),
            0,
            &mut col_lines,
            &mut col_line_paths,
        );
    }
    if col_lines.len() > 1_000 {
        return fail("tooManyColLines", vec![]);
    }

    let mut computer = Computer {
        all_rows,
        visible_rows: &visible_rows,
        row_dims: &row_dims,
        col_dims: &col_dims,
        accumulations: HashMap::new(),
        aggregate: &aggregate,
    };
    let value_cells = |computer: &mut Computer, prefix: &[String]| -> Result<Vec<Value>> {
        if col_levels == 0 {
            return Ok(specs
                .iter()
                .map(|spec| {
                    let raw = computer.aggregate_bucket(spec, prefix, &[]);
                    opt_num(computer.show_as(raw, spec, prefix, &[]))
                })
                .collect());
        }
        let Some(spec) = specs.first() else {
            return fail("needsValues", vec![]);
        };
        let mut cells: Vec<Value> = col_line_paths
            .iter()
            .map(|col_prefix| {
                let raw = computer.aggregate_bucket(spec, prefix, col_prefix);
                opt_num(computer.show_as(raw, spec, prefix, col_prefix))
            })
            .collect();
        let raw = computer.aggregate_bucket(spec, prefix, &[]);
        cells.push(opt_num(computer.show_as(raw, spec, prefix, &[])));
        Ok(cells)
    };

    let mut matrix: Vec<Vec<Value>> = Vec::new();
    if col_levels == 0 {
        let mut header: Vec<Value> = row_fields_list.clone();
        header.extend(specs.iter().map(|spec| json!(spec.caption)));
        matrix.push(header);
    } else {
        let total_width = levels + col_lines.len() + 1;
        let mut headers = vec![vec![Value::Null; total_width]; col_levels];
        for (level, name) in row_fields_list.iter().enumerate() {
            if level < total_width {
                headers[col_levels - 1][level] = name.clone();
            }
        }
        let mut previous: Option<&Vec<String>> = None;
        for (index, (is_data, _)) in col_lines.iter().enumerate() {
            let col_offset = levels + index;
            let path = &col_line_paths[index];
            if !is_data {
                for (level, member) in path.iter().enumerate() {
                    headers[level][col_offset] = json!(member);
                }
                if path.len() < col_levels {
                    headers[path.len()][col_offset] = json!(labels.subtotal);
                }
                previous = None;
            } else {
                for (level, member) in path.iter().enumerate() {
                    let same_prefix = previous.is_some_and(|previous| {
                        level + 1 < path.len()
                            && (0..=level).all(|k| previous.get(k) == path.get(k))
                    });
                    if !same_prefix {
                        headers[level][col_offset] = json!(member);
                    }
                }
                previous = Some(path);
            }
        }
        headers[0][levels + col_lines.len()] = json!(labels.grand_total);
        matrix.extend(headers);
    }

    if levels == 0 {
        return type_error("Cannot read properties of undefined (reading 'forEach')");
    }
    let mut emitter = RowEmitter {
        level_items: &level_items,
        combos: &combo_keys,
        subtotal: &labels.subtotal,
        pending: vec![None; levels - 1],
        matrix: &mut matrix,
        lines: Vec::new(),
        cells: &mut |path: &[String]| value_cells(&mut computer, path),
    };
    emitter.emit(&mut Vec::new(), &mut Vec::new(), 0)?;
    let row_lines = std::mem::take(&mut emitter.lines);
    drop(emitter);
    if row_lines.len() > 20_000 {
        return fail("tooManyRowLines", vec![]);
    }
    let mut grand: Vec<Value> = row_fields_list
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index == 0 {
                json!(labels.grand_total)
            } else {
                json!("")
            }
        })
        .collect();
    grand.extend(value_cells(&mut computer, &[])?);
    matrix.push(grand);

    let height = matrix.len();
    let width = matrix.first().map_or(0, Vec::len);
    let number_formats: Vec<Value> = if col_levels == 0 {
        specs
            .iter()
            .enumerate()
            .filter(|(_, spec)| spec.num_fmt.as_ref().is_some_and(truthy))
            .map(|(index, spec)| json!({ "columnOffset": levels + index, "format": spec.num_fmt }))
            .collect()
    } else {
        Vec::new()
    };

    let lines_json = |lines: &[(bool, Vec<usize>)]| -> Vec<Value> {
        lines
            .iter()
            .map(|(is_data, members)| json!({ "t": if *is_data { "data" } else { "default" }, "members": members }))
            .collect()
    };
    let mut definition = Map::new();
    definition.insert("fieldNames".into(), json!(field_names));
    definition.insert("rowFieldIndices".into(), json!(row_field_indices));
    if col_levels == 1 {
        definition.insert("columnFieldIndex".into(), json!(column_field_indices[0]));
    }
    if !page_field_indices.is_empty() {
        definition.insert("pageFieldIndices".into(), json!(page_field_indices));
        definition.insert("pageLevelItems".into(), json!(page_level_items));
        definition.insert("pageItems".into(), json!(page_items));
    }
    definition.insert(
        "rowItems".into(),
        json!(level_items.first().cloned().unwrap_or_default()),
    );
    definition.insert("rowLevelItems".into(), json!(level_items));
    definition.insert("rowLines".into(), json!(lines_json(&row_lines)));
    if col_levels == 1 {
        definition.insert("columnItems".into(), json!(col_level_items[0]));
    }
    if col_levels >= 2 {
        definition.insert("columnFieldIndices".into(), json!(column_field_indices));
        definition.insert("colLevelItems".into(), json!(col_level_items));
        definition.insert("colLines".into(), json!(lines_json(&col_lines)));
    }
    if !groupings_out.is_empty() {
        definition.insert("groupings".into(), Value::Array(groupings_out));
    }
    if !filter_entries.is_empty() {
        definition.insert(
            "filters".into(),
            Value::Array(filter_entries.iter().map(Filter::to_json).collect()),
        );
        definition.insert("rowHiddenItems".into(), json!(row_hidden_items));
        definition.insert("colHiddenItems".into(), json!(col_hidden_items));
    }
    let values: Vec<Value> = specs
        .iter()
        .map(|spec| {
            let mut out = Map::new();
            out.insert("fieldIndex".into(), json!(spec.field_index));
            out.insert("agg".into(), spec.agg.clone());
            if let Some(format) = spec.num_fmt.as_ref().filter(|format| truthy(format)) {
                out.insert("numFmt".into(), format.clone());
            }
            if let Some(mode) = spec.show_data_as.as_ref().filter(|mode| !mode.is_empty()) {
                out.insert("showDataAs".into(), json!(mode));
            }
            if let Some(base) = &spec.base {
                let field = if base.column {
                    column_field_indices[base.level]
                } else {
                    row_field_indices[base.level]
                };
                out.insert("baseFieldIndex".into(), json!(field));
                if let Some(item) = base.base_item_index {
                    out.insert("baseItemIndex".into(), json!(item));
                }
            }
            if let Some(name) = &spec.name {
                out.insert("name".into(), json!(name));
            }
            if let Some(text) = &spec.formula {
                out.insert("formula".into(), text.clone());
                out.insert(
                    "calcName".into(),
                    spec.calc_name.clone().unwrap_or(Value::Null),
                );
            }
            Value::Object(out)
        })
        .collect();
    definition.insert("values".into(), Value::Array(values));

    Ok(json!({
        "matrix": matrix,
        "width": width,
        "height": height,
        "numberFormats": number_formats,
        "definition": Value::Object(definition),
    }))
}

type Aggregate<'f> = dyn Fn(&[usize], &Spec) -> Option<f64> + 'f;

struct Computer<'c> {
    all_rows: &'c [Vec<Cell>],
    visible_rows: &'c [usize],
    row_dims: &'c [Vec<String>],
    col_dims: &'c [Vec<String>],
    /// running totals and ranks per (value × group): the group is every
    /// coordinate but the base level, so each new outer member restarts
    accumulations: HashMap<String, (Vec<f64>, Vec<Option<f64>>)>,
    aggregate: &'c Aggregate<'c>,
}

impl Computer<'_> {
    fn bucket(&self, prefix: &[String], col_prefix: &[String]) -> Vec<usize> {
        let _ = self.all_rows;
        (0..self.visible_rows.len())
            .filter(|&at| {
                prefix
                    .iter()
                    .zip(&self.row_dims[at])
                    .all(|(want, got)| want == got)
                    && prefix.len() <= self.row_dims[at].len()
                    && col_prefix
                        .iter()
                        .zip(&self.col_dims[at])
                        .all(|(want, got)| want == got)
                    && col_prefix.len() <= self.col_dims[at].len()
            })
            .map(|at| self.visible_rows[at])
            .collect()
    }

    fn aggregate_bucket(
        &self,
        spec: &Spec,
        prefix: &[String],
        col_prefix: &[String],
    ) -> Option<f64> {
        (self.aggregate)(&self.bucket(prefix, col_prefix), spec)
    }

    fn axis_aggregate(&self, spec: &Spec, own: &[String], other: &[String]) -> Option<f64> {
        if spec.base.as_ref().is_some_and(|base| !base.column) {
            self.aggregate_bucket(spec, own, other)
        } else {
            self.aggregate_bucket(spec, other, own)
        }
    }

    fn show_as(
        &mut self,
        raw: Option<f64>,
        spec: &Spec,
        prefix: &[String],
        col_prefix: &[String],
    ) -> Option<f64> {
        let (Some(mode), Some(raw)) = (spec.show_data_as.as_deref(), raw) else {
            return raw;
        };
        let ratio = |base: Option<f64>| base.filter(|base| *base != 0.0).map(|base| raw / base);
        let base = spec.base.as_ref();
        // the axis holding the base field is `own`; a cell whose own prefix
        // does not fix the base level (a total across it) is blank, as in Excel
        let column = base.is_some_and(|base| base.column);
        let (own, other) = if column {
            (col_prefix, prefix)
        } else {
            (prefix, col_prefix)
        };
        let own_fixed = base.is_some_and(|base| own.len() > base.level);
        let replace_item = |base: &Base, item: &str| -> Vec<String> {
            let mut out = own[..base.level.min(own.len())].to_vec();
            out.push(item.to_owned());
            if base.level + 1 < own.len() {
                out.extend_from_slice(&own[base.level + 1..]);
            }
            out
        };
        let parent_scope = |base: &Base| own[..base.level.min(own.len())].to_vec();
        match mode {
            "percentOfTotal" => ratio(self.aggregate_bucket(spec, &[], &[])),
            "percentOfRow" => ratio(self.aggregate_bucket(spec, prefix, &[])),
            "percentOfCol" => ratio(self.aggregate_bucket(spec, &[], col_prefix)),
            "percentOfParentRow" => ratio(self.aggregate_bucket(
                spec,
                &prefix[..prefix.len().saturating_sub(1)],
                col_prefix,
            )),
            "percentOfParentCol" => ratio(self.aggregate_bucket(
                spec,
                prefix,
                &col_prefix[..col_prefix.len().saturating_sub(1)],
            )),
            "index" => {
                let grand = self.aggregate_bucket(spec, &[], &[]);
                let row_total = self.aggregate_bucket(spec, prefix, &[]);
                let col_total = self.aggregate_bucket(spec, &[], col_prefix);
                match (grand, row_total, col_total) {
                    (Some(grand), Some(row_total), Some(col_total)) => {
                        let denominator = row_total * col_total;
                        (denominator != 0.0).then(|| raw * grand / denominator)
                    }
                    _ => None,
                }
            }
            "difference" | "percentDiff" | "percentOf" => {
                let base = base?;
                if !own_fixed {
                    return None;
                }
                let base_item = base.items.get(base.base_item_index?)?;
                // difference and % difference are blank on the base item; % of shows 100%
                if mode != "percentOf" && own.get(base.level) == Some(base_item) {
                    return None;
                }
                let base_value =
                    self.axis_aggregate(spec, &replace_item(base, base_item), other)?;
                if mode == "difference" {
                    return Some(raw - base_value);
                }
                if base_value == 0.0 {
                    return None;
                }
                Some(if mode == "percentOf" {
                    raw / base_value
                } else {
                    (raw - base_value) / base_value
                })
            }
            "percentOfParent" => {
                let base = base?;
                ratio(self.axis_aggregate(spec, &parent_scope(base), other))
            }
            "runTotal" | "percentOfRunningTotal" | "rankAscending" | "rankDescending" => {
                let base = base?;
                if !own_fixed {
                    return None;
                }
                let own_index = base
                    .items
                    .iter()
                    .position(|item| *item == own[base.level])?;
                let mut group: Vec<String> = own[..base.level].to_vec();
                group.extend_from_slice(&own[base.level + 1..]);
                let group_key = format!(
                    "{}\u{0}{}\u{0}{}",
                    spec.caption,
                    other.join("\u{0}"),
                    group.join("\u{0}")
                );
                if !self.accumulations.contains_key(&group_key) {
                    // values per visible base item in item order, then cumulative
                    let values: Vec<Option<f64>> = base
                        .visible
                        .iter()
                        .map(|index| {
                            self.axis_aggregate(
                                spec,
                                &replace_item(base, &base.items[*index]),
                                other,
                            )
                        })
                        .collect();
                    let mut sum = 0.0;
                    let cum = values
                        .iter()
                        .map(|value| {
                            sum += value.unwrap_or(0.0);
                            sum
                        })
                        .collect();
                    self.accumulations.insert(group_key.clone(), (cum, values));
                }
                let at = base.visible.iter().position(|index| *index == own_index)?;
                let (cum, values) = &self.accumulations[&group_key];
                match mode {
                    "runTotal" => cum.get(at).copied(),
                    "percentOfRunningTotal" => {
                        let cumulative = cum[at];
                        let denominator = self.axis_aggregate(spec, &parent_scope(base), other);
                        denominator
                            .filter(|denominator| *denominator != 0.0)
                            .map(|denominator| cumulative / denominator)
                    }
                    _ => {
                        // RANK.EQ: ties share the better rank
                        let ascending = mode == "rankAscending";
                        let better = values
                            .iter()
                            .enumerate()
                            .filter(|(index, value)| {
                                *index != at
                                    && value.is_some_and(|value| {
                                        if ascending { value < raw } else { value > raw }
                                    })
                            })
                            .count();
                        Some(better as f64 + 1.0)
                    }
                }
            }
            _ => None,
        }
    }
}

/// `pivotOutputArea(anchor, layout)`: the cells a layout covers from its anchor.
pub fn output_area(anchor: &Value, size: &Value) -> Value {
    let get = |value: &Value, key: &str| value.get(key).and_then(js_number).unwrap_or(f64::NAN);
    let (row, column) = (get(anchor, "row"), get(anchor, "column"));
    json!({
        "startRow": num(row),
        "startColumn": num(column),
        "endRow": num(row + get(size, "height") - 1.0),
        "endColumn": num(column + get(size, "width") - 1.0),
    })
}

/// `areasOverlap(a, b)`
pub fn areas_overlap(a: &Value, b: &Value) -> bool {
    let get = |value: &Value, key: &str| value.get(key).and_then(js_number).unwrap_or(f64::NAN);
    get(a, "startRow") <= get(b, "endRow")
        && get(b, "startRow") <= get(a, "endRow")
        && get(a, "startColumn") <= get(b, "endColumn")
        && get(b, "startColumn") <= get(a, "endColumn")
}

/// The row lines, depth first: a data line per leaf member, a subtotal line
/// after each member of an outer level.
struct RowEmitter<'e> {
    level_items: &'e [Vec<String>],
    combos: &'e HashSet<String>,
    subtotal: &'e str,
    /// outer labels not written yet: a leaf row writes them once
    pending: Vec<Option<String>>,
    matrix: &'e mut Vec<Vec<Value>>,
    lines: Vec<(bool, Vec<usize>)>,
    cells: &'e mut dyn FnMut(&[String]) -> Result<Vec<Value>>,
}

impl RowEmitter<'_> {
    fn emit(
        &mut self,
        path: &mut Vec<String>,
        indices: &mut Vec<usize>,
        depth: usize,
    ) -> Result<()> {
        let items = self.level_items;
        let levels = items.len();
        for (member_index, member) in items[depth].iter().enumerate() {
            path.push(member.clone());
            indices.push(member_index);
            if self.combos.contains(&path.join("\u{0}")) {
                if depth == levels - 1 {
                    let mut row: Vec<Value> = self
                        .pending
                        .iter_mut()
                        .map(|label| label.take().map_or(Value::Null, Value::String))
                        .collect();
                    row.push(json!(member));
                    row.extend((self.cells)(path)?);
                    self.matrix.push(row);
                    self.lines.push((true, indices.clone()));
                } else {
                    self.pending[depth] = Some(member.clone());
                    self.emit(path, indices, depth + 1)?;
                    let mut row = vec![Value::Null; levels];
                    for (level, label) in path.iter().enumerate().take(depth + 1) {
                        row[level] = json!(label);
                    }
                    row[depth + 1] = json!(self.subtotal);
                    row.extend((self.cells)(path)?);
                    self.matrix.push(row);
                    self.lines.push((false, indices.clone()));
                }
            }
            path.pop();
            indices.pop();
        }
        Ok(())
    }
}
