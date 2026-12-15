//! Recomputes a file's pivot DATA AREA from fresh source values, keeping its
//! recorded layout (`recomputePivotData` of pivot-engine). A new or renamed
//! category in the source fails: growing the layout is `grow`, and a silently
//! truncated refresh would lie.
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::formula::{self, Ast};
use crate::js::{NumKey, OrderedMap, at, index_of_num, lower, num_str, to_number, trim};
use crate::model::{Definition, Line, cell_at, index};
use crate::wire::{Cell, PivotError, Result, opt_num};

/// The "show values as" modes that name a base field.
pub fn needs_base_field(mode: &str) -> bool {
    matches!(
        mode,
        "percentOf"
            | "percentOfParent"
            | "difference"
            | "percentDiff"
            | "runTotal"
            | "percentOfRunningTotal"
            | "rankAscending"
            | "rankDescending"
    )
}

/// The modes that also name a base item.
pub fn needs_base_item(mode: &str) -> bool {
    matches!(mode, "percentOf" | "difference" | "percentDiff")
}

fn refresh(message: impl Into<String>) -> PivotError {
    PivotError::Refresh(message.into())
}

/// A fixed member of a layout line, as a source-value bucket.
#[derive(Clone, Debug, PartialEq)]
pub struct Predicate {
    pub field: f64,
    pub key: String,
}

/// `predicates.map(p => `${p.field}=${p.key}`).join(';')`
fn predicate_key(predicates: &[Predicate]) -> String {
    predicates
        .iter()
        .map(|p| format!("{}={}", num_str(p.field), p.key))
        .collect::<Vec<_>>()
        .join(";")
}

#[derive(Clone, Debug)]
struct LineParts {
    predicates: Vec<Predicate>,
    data_field: f64,
}

/// The fixed members of a layout line; the data-field position (-2) picks the
/// value column a line renders, not a member.
fn line_predicates(definition: &Definition, axis: &[f64], line: &Line) -> Result<LineParts> {
    let mut predicates = Vec::new();
    let mut data_field = line.data_field;
    let levels = if line.t == "data" {
        axis.len() as f64
    } else {
        line.depth
    };
    let mut level = 0usize;
    while (level as f64) < levels {
        let field = axis.get(level).copied();
        let member = line.members.get(level).copied().flatten();
        level += 1;
        let (Some(field), Some(member)) = (field, member) else {
            continue;
        };
        if field == -2.0 {
            data_field = member;
            continue;
        }
        let item = at(definition.items(field), member);
        let Some(x) = item.and_then(|item| item.x) else {
            return Err(refresh(format!(
                "Item {} of field {} cannot be resolved.",
                num_str(member),
                num_str(field)
            )));
        };
        let Some(shared) = definition.shared(field, x) else {
            return Err(refresh(format!(
                "Shared item {} of field {} is missing.",
                num_str(x),
                num_str(field)
            )));
        };
        predicates.push(Predicate {
            field,
            key: shared.group_key(),
        });
    }
    Ok(LineParts {
        predicates,
        data_field,
    })
}

/// One aggregation over source cells. `count` counts non-blank cells; the
/// others read numbers (a text holding one counts) and give None for no
/// number, as a blank cell. Sample statistics need two numbers.
pub fn aggregate<'c>(
    subtotal: &str,
    values: impl Iterator<Item = &'c Cell>,
) -> Result<Option<f64>> {
    if subtotal == "count" {
        return Ok(Some(values.filter(|value| !value.is_blank()).count() as f64));
    }
    let numbers: Vec<f64> = values
        .filter(|value| !value.is_blank())
        .map(|value| match value {
            Cell::Num(number) => *number,
            other => to_number(trim(&other.string_or_empty())),
        })
        .filter(|number| number.is_finite())
        .collect();
    let count = numbers.len() as f64;
    let sum = || numbers.iter().fold(0.0, |total, value| total + value);
    let squares = |mean: f64| {
        numbers
            .iter()
            .fold(0.0, |total, value| total + (value - mean) * (value - mean))
    };
    Ok(match subtotal {
        "countNums" => Some(count),
        "sum" => Some(sum()),
        "average" => (!numbers.is_empty()).then(|| sum() / count),
        "max" => (!numbers.is_empty()).then(|| {
            numbers.iter().fold(f64::NEG_INFINITY, |max, value| {
                jscompat::math_max(max, *value)
            })
        }),
        "min" => (!numbers.is_empty()).then(|| {
            numbers
                .iter()
                .fold(f64::INFINITY, |min, value| jscompat::math_min(min, *value))
        }),
        "product" => (!numbers.is_empty()).then(|| numbers.iter().fold(1.0, |t, v| t * v)),
        "var" | "stdDev" => {
            if numbers.len() < 2 {
                None
            } else {
                let variance = squares(sum() / count) / (count - 1.0);
                Some(if subtotal == "var" {
                    variance
                } else {
                    variance.sqrt()
                })
            }
        }
        "varp" | "stdDevp" => {
            if numbers.is_empty() {
                None
            } else {
                let variance = squares(sum() / count) / count;
                Some(if subtotal == "varp" {
                    variance
                } else {
                    variance.sqrt()
                })
            }
        }
        _ => {
            return Err(refresh(format!(
                "Aggregation \"{subtotal}\" does not support recompute."
            )));
        }
    })
}

/// A moved source or a renamed header fails: the header row must still name
/// the cache's source fields in order. Shared by recompute, growth and slicers.
pub fn assert_source_matches_cache(definition: &Definition, source: &[Vec<Cell>]) -> Result<()> {
    if !definition.unsupported.is_empty() {
        return Err(refresh(format!(
            "This pivot table does not support recompute: {}",
            definition.unsupported.join("; ")
        )));
    }
    // calculated fields take no source column (the parser puts them last)
    let source_fields = definition
        .fields
        .iter()
        .filter(|field| field.formula.is_none())
        .count();
    let Some(header) = source
        .first()
        .filter(|header| header.len() >= source_fields)
    else {
        return Err(refresh(
            "The source data region is narrower than the pivot cache field count — the data source may have moved.",
        ));
    };
    for (index, field) in definition.fields.iter().enumerate() {
        if field.formula.is_some() {
            continue;
        }
        let label = header
            .get(index)
            .unwrap_or(&Cell::Undefined)
            .string_or_empty();
        let label = trim(&label);
        if lower(label) != lower(trim(&field.name)) {
            return Err(refresh(format!(
                "Source data column {} header \"{label}\" does not match cache field \"{}\" — the data source may have moved.",
                index + 1,
                field.name
            )));
        }
    }
    Ok(())
}

/// The cache fields on the axes and report filters, without the data-field
/// position -2, in first-seen order.
pub fn axis_fields(definition: &Definition) -> Vec<f64> {
    let mut seen = HashSet::new();
    definition
        .row_fields
        .iter()
        .chain(&definition.col_fields)
        .chain(definition.page_fields.iter().map(|page| &page.field))
        .copied()
        .filter(|field| seen.insert(NumKey::of(*field)))
        .filter(|field| *field != -2.0)
        .collect()
}

/// The bucket of the report filters' selected items.
pub fn page_predicates(definition: &Definition) -> Result<Vec<Predicate>> {
    let mut out = Vec::new();
    for page in &definition.page_fields {
        let Some(item) = page.item else {
            continue;
        };
        let shared = at(definition.items(page.field), item)
            .and_then(|item| item.x)
            .and_then(|x| definition.shared(page.field, x));
        let Some(shared) = shared else {
            return Err(refresh(
                "The selected report filter item cannot be resolved.",
            ));
        };
        out.push(Predicate {
            field: page.field,
            key: shared.group_key(),
        });
    }
    Ok(out)
}

/// The source rows' bucket keys per field, computed once per field.
pub struct RowKeys<'a> {
    definition: &'a Definition,
    rows: &'a [Vec<Cell>],
    by_field: HashMap<NumKey, Vec<String>>,
}

impl<'a> RowKeys<'a> {
    pub fn new(definition: &'a Definition, rows: &'a [Vec<Cell>]) -> RowKeys<'a> {
        RowKeys {
            definition,
            rows,
            by_field: HashMap::new(),
        }
    }

    pub fn of(&mut self, field: f64) -> &[String] {
        let (definition, rows) = (self.definition, self.rows);
        self.by_field.entry(NumKey::of(field)).or_insert_with(|| {
            rows.iter()
                .map(|row| definition.source_key(field, cell_at(row, field)))
                .collect()
        })
    }

    pub fn key(&mut self, field: f64, row: usize) -> &str {
        &self.of(field)[row]
    }

    /// Whether row `row` falls in every predicate's bucket.
    pub fn matches(&mut self, row: usize, predicates: &[Predicate]) -> bool {
        predicates
            .iter()
            .all(|predicate| self.key(predicate.field, row) == predicate.key)
    }
}

/// The source fields a calculated field names, by name: the last field of a
/// name, in the order names first appear.
pub fn source_fields_by_name(definition: &Definition) -> OrderedMap<String, f64> {
    let mut by_name = OrderedMap::default();
    for (index, field) in definition.fields.iter().enumerate() {
        if field.formula.is_none() {
            by_name.set(field.name.clone(), index as f64);
        }
    }
    by_name
}

pub fn parse_calculated(name: &str, text: &str, by_name: &OrderedMap<String, f64>) -> Result<Ast> {
    let names: Vec<String> = by_name.keys().cloned().collect();
    formula::parse(text, &names).map_err(|error| {
        refresh(format!(
            "The formula of calculated field \"{name}\" cannot be parsed: {}",
            error.message()
        ))
    })
}

/// The cells of `field` in `rows`; `undefined` past a row's end.
fn values_of<'r>(
    rows: &'r [Vec<Cell>],
    picked: &'r [usize],
    field: f64,
) -> impl Iterator<Item = &'r Cell> {
    picked.iter().map(move |row| cell_at(&rows[*row], field))
}

struct ShowAsBase {
    field: f64,
    column: bool,
    level: usize,
    visible: Vec<usize>,
    keys: HashMap<usize, String>,
    base_item: Option<f64>,
}

impl ShowAsBase {
    fn key_of(&self, member: f64) -> String {
        index(member)
            .and_then(|member| self.keys.get(&member))
            .cloned()
            .unwrap_or_default()
    }
}

struct Run {
    values: Vec<Option<f64>>,
    cum: Vec<f64>,
}

fn concat(parts: &[&[Predicate]]) -> Vec<Predicate> {
    parts.iter().flat_map(|part| part.iter().cloned()).collect()
}

/// `recomputePivotData(definition, sourceValues)`: `source` is the source
/// range with its header row. The data grid, rows by columns, placed at
/// (firstDataRow, firstDataCol) of the output; None leaves a cell blank.
pub fn recompute(definition: &Definition, source: &[Vec<Cell>]) -> Result<Value> {
    assert_source_matches_cache(definition, source)?;
    let rows = &source[1..];
    let mut keys = RowKeys::new(definition, rows);

    // a new distinct value on an axis or report filter has no place in the layout
    let axis = axis_fields(definition);
    for &field in &axis {
        let known: HashSet<String> = definition
            .field(field)
            .map(|cache| cache.shared_items.iter().map(Cell::group_key).collect())
            .unwrap_or_default();
        let found = keys.of(field).iter().position(|key| !known.contains(key));
        if let Some(row) = found {
            return Err(refresh(format!(
                "The source data column \"{}\" contains a new item not in the cache (\"{}\") — refresh the layout in Excel before it can be recomputed.",
                definition.field_name(field),
                cell_at(&rows[row], field).js_string()
            )));
        }
    }

    // hidden items drop their rows everywhere, totals included
    let mut hidden_keys: Vec<(f64, HashSet<String>)> = Vec::new();
    for &field in &axis {
        let hidden: HashSet<String> = definition
            .items(field)
            .iter()
            .filter(|item| item.hidden)
            .filter_map(|item| item.x)
            .filter_map(|x| definition.shared(field, x))
            .map(Cell::group_key)
            .collect();
        if !hidden.is_empty() {
            hidden_keys.push((field, hidden));
        }
    }
    let pages = page_predicates(definition)?;
    let visible: Vec<usize> = (0..rows.len())
        .filter(|&row| {
            hidden_keys
                .iter()
                .all(|(field, hidden)| !hidden.contains(keys.key(*field, row)))
                && keys.matches(row, &pages)
        })
        .collect();

    // calculated fields: each bucket sums the fields a formula names, then evaluates it
    let by_name = source_fields_by_name(definition);
    let mut asts: Vec<Option<Ast>> = Vec::new();
    for data_field in &definition.data_fields {
        asts.push(match &data_field.formula {
            Some(text) => Some(parse_calculated(&data_field.name, text, &by_name)?),
            None => None,
        });
    }

    let mut cells = Cells {
        definition,
        rows,
        keys,
        visible,
        asts,
        by_name,
        memo: HashMap::new(),
    };

    let bases: Vec<Option<ShowAsBase>> = definition
        .data_fields
        .iter()
        .map(|data_field| {
            let mode = data_field.show_data_as.as_deref()?;
            if !needs_base_field(mode) {
                return None;
            }
            let base_field = data_field.base_field?.0;
            let row_level = index_of_num(&definition.row_fields, base_field);
            let column_level = index_of_num(&definition.col_fields, base_field);
            let (column, level) = match (row_level, column_level) {
                (Some(level), _) => (false, level),
                (None, Some(level)) => (true, level),
                (None, None) => return None,
            };
            let mut visible = Vec::new();
            let mut keys = HashMap::new();
            for (member, item) in definition.items(base_field).iter().enumerate() {
                let Some(x) = item.x.filter(|_| !item.hidden) else {
                    continue;
                };
                let Some(shared) = definition.shared(base_field, x) else {
                    continue;
                };
                visible.push(member);
                keys.insert(member, shared.group_key());
            }
            Some(ShowAsBase {
                field: base_field,
                column,
                level,
                visible,
                keys,
                base_item: data_field.base_item.map(|item| item.0),
            })
        })
        .collect();

    let mut runs: HashMap<String, Run> = HashMap::new();
    let mut col_parts: Vec<Option<LineParts>> = vec![None; definition.col_lines.len()];
    let mut data: Vec<Value> = Vec::with_capacity(definition.row_lines.len());
    for (row_index, row_line) in definition.row_lines.iter().enumerate() {
        if row_line.t == "blank" {
            data.push(json!(vec![Value::Null; definition.col_lines.len()]));
            continue;
        }
        let row_part = line_predicates(definition, &definition.row_fields, row_line)?;
        let mut line: Vec<Value> = Vec::new();
        for (col_index, col_line) in definition.col_lines.iter().enumerate() {
            if col_line.t == "blank" {
                line.push(Value::Null);
                continue;
            }
            if col_parts[col_index].is_none() {
                col_parts[col_index] = Some(line_predicates(
                    definition,
                    &definition.col_fields,
                    col_line,
                )?);
            }
            let col_part = col_parts[col_index].clone().unwrap_or_else(|| LineParts {
                predicates: Vec::new(),
                data_field: 0.0,
            });
            let dfi = jscompat::math_max(row_part.data_field, col_part.data_field);
            let Some(data_field) = at(&definition.data_fields, dfi) else {
                return Err(refresh(format!("Data field {} is missing.", num_str(dfi))));
            };
            let raw = cells.cell(dfi, &concat(&[&row_part.predicates, &col_part.predicates]))?;
            let (Some(mode), Some(raw)) = (data_field.show_data_as.as_deref(), raw) else {
                line.push(opt_num(raw));
                continue;
            };
            // the second pass: totals re-aggregated by predicates, so a layout
            // without total rows or columns still has its denominators
            let ratio = |base: Option<f64>| base.filter(|base| *base != 0.0).map(|base| raw / base);
            let (rows_p, cols_p) = (&row_part.predicates, &col_part.predicates);
            let base = at(&bases, dfi).and_then(Option::as_ref);
            let value: Option<Option<f64>> = match mode {
                "percentOfTotal" => Some(ratio(cells.memo_cell("total".into(), dfi, &[])?)),
                "percentOfRow" => Some(ratio(cells.memo_cell(
                    format!("row{row_index}"),
                    dfi,
                    rows_p,
                )?)),
                "percentOfCol" => Some(ratio(cells.memo_cell(
                    format!("col{col_index}"),
                    dfi,
                    cols_p,
                )?)),
                "percentOfParentRow" => {
                    let parent = &rows_p[..rows_p.len().saturating_sub(1)];
                    Some(ratio(cells.memo_cell(
                        format!("prow{row_index}:{col_index}"),
                        dfi,
                        &concat(&[parent, cols_p]),
                    )?))
                }
                "percentOfParentCol" => {
                    let parent = &cols_p[..cols_p.len().saturating_sub(1)];
                    Some(ratio(cells.memo_cell(
                        format!("pcol{row_index}:{col_index}"),
                        dfi,
                        &concat(&[rows_p, parent]),
                    )?))
                }
                "index" => {
                    let grand = cells.memo_cell("total".into(), dfi, &[])?;
                    let row_total = cells.memo_cell(format!("row{row_index}"), dfi, rows_p)?;
                    let col_total = cells.memo_cell(format!("col{col_index}"), dfi, cols_p)?;
                    let denominator = match (row_total, col_total, grand) {
                        (Some(row_total), Some(col_total), Some(_)) => Some(row_total * col_total),
                        _ => None,
                    };
                    Some(match (denominator, grand) {
                        (Some(denominator), Some(grand)) if denominator != 0.0 => {
                            Some(raw * grand / denominator)
                        }
                        _ => None,
                    })
                }
                "difference" | "percentDiff" | "percentOf" => {
                    // the base item's bucket for this cell: the base field's
                    // coordinate swapped, every other one kept
                    Some(match base {
                        Some(base) => {
                            let (own, other) = if base.column {
                                (cols_p, rows_p)
                            } else {
                                (rows_p, cols_p)
                            };
                            match base.base_item {
                                Some(base_item) if own.len() > base.level => {
                                    let base_key = base.key_of(base_item);
                                    if mode != "percentOf" && own[base.level].key == base_key {
                                        None
                                    } else {
                                        let swapped = Predicate {
                                            field: base.field,
                                            key: base_key,
                                        };
                                        let predicates = concat(&[
                                            other,
                                            &own[..base.level],
                                            std::slice::from_ref(&swapped),
                                            &own[base.level + 1..],
                                        ]);
                                        match cells.cell(dfi, &predicates)? {
                                            None => None,
                                            Some(base_value) if mode == "difference" => {
                                                Some(raw - base_value)
                                            }
                                            Some(0.0) => None,
                                            Some(base_value) if mode == "percentOf" => {
                                                Some(raw / base_value)
                                            }
                                            Some(base_value) => {
                                                Some((raw - base_value) / base_value)
                                            }
                                        }
                                    }
                                }
                                _ => None,
                            }
                        }
                        None => None,
                    })
                }
                "percentOfParent" => Some(match base {
                    Some(base) => {
                        let (own, other) = if base.column {
                            (cols_p, rows_p)
                        } else {
                            (rows_p, cols_p)
                        };
                        let scope = concat(&[other, &own[..base.level.min(own.len())]]);
                        let parent = cells.memo_cell(
                            format!("parent:{}", predicate_key(&scope)),
                            dfi,
                            &scope,
                        )?;
                        parent
                            .filter(|parent| *parent != 0.0)
                            .map(|parent| raw / parent)
                    }
                    None => None,
                }),
                "runTotal" | "percentOfRunningTotal" | "rankAscending" | "rankDescending" => {
                    Some(match base {
                        Some(base) => {
                            let (own, other) = if base.column {
                                (cols_p, rows_p)
                            } else {
                                (rows_p, cols_p)
                            };
                            if own.len() <= base.level {
                                None
                            } else {
                                let own_key = &own[base.level].key;
                                match base.visible.iter().position(|member| {
                                    base.keys.get(member).map_or("", String::as_str) == own_key
                                }) {
                                    None => None,
                                    Some(at_member) => {
                                        let group = concat(&[
                                            other,
                                            &own[..base.level],
                                            &own[base.level + 1..],
                                        ]);
                                        let run_key =
                                            format!("{}:{}", num_str(dfi), predicate_key(&group));
                                        if !runs.contains_key(&run_key) {
                                            let mut values = Vec::new();
                                            for member in &base.visible {
                                                let swapped = Predicate {
                                                    field: base.field,
                                                    key: base
                                                        .keys
                                                        .get(member)
                                                        .cloned()
                                                        .unwrap_or_default(),
                                                };
                                                let predicates = concat(&[
                                                    other,
                                                    &own[..base.level],
                                                    std::slice::from_ref(&swapped),
                                                    &own[base.level + 1..],
                                                ]);
                                                values.push(cells.cell(dfi, &predicates)?);
                                            }
                                            let mut sum = 0.0;
                                            let cum = values
                                                .iter()
                                                .map(|value| {
                                                    sum += value.unwrap_or(0.0);
                                                    sum
                                                })
                                                .collect();
                                            runs.insert(run_key.clone(), Run { values, cum });
                                        }
                                        let run = &runs[&run_key];
                                        match mode {
                                            "runTotal" => Some(run.cum[at_member]),
                                            "percentOfRunningTotal" => {
                                                let scope = concat(&[other, &own[..base.level]]);
                                                let total = cells.memo_cell(
                                                    format!("parent:{}", predicate_key(&scope)),
                                                    dfi,
                                                    &scope,
                                                )?;
                                                total
                                                    .filter(|total| *total != 0.0)
                                                    .map(|total| run.cum[at_member] / total)
                                            }
                                            _ => {
                                                // RANK.EQ: ties share the better rank
                                                let ascending = mode == "rankAscending";
                                                let better = run
                                                    .values
                                                    .iter()
                                                    .enumerate()
                                                    .filter(|(index, value)| {
                                                        *index != at_member
                                                            && value.is_some_and(|value| {
                                                                if ascending {
                                                                    value < raw
                                                                } else {
                                                                    value > raw
                                                                }
                                                            })
                                                    })
                                                    .count();
                                                Some(better as f64 + 1.0)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        None => None,
                    })
                }
                // a mode the switch did not know pushed nothing
                _ => None,
            };
            if let Some(value) = value {
                line.push(opt_num(value));
            }
        }
        data.push(Value::Array(line));
    }
    Ok(json!({ "data": data }))
}

struct Cells<'a> {
    definition: &'a Definition,
    rows: &'a [Vec<Cell>],
    keys: RowKeys<'a>,
    visible: Vec<usize>,
    asts: Vec<Option<Ast>>,
    by_name: OrderedMap<String, f64>,
    memo: HashMap<String, Option<f64>>,
}

impl Cells<'_> {
    fn matching(&mut self, predicates: &[Predicate]) -> Vec<usize> {
        let visible = std::mem::take(&mut self.visible);
        let picked = visible
            .iter()
            .copied()
            .filter(|row| self.keys.matches(*row, predicates))
            .collect();
        self.visible = visible;
        picked
    }

    /// One data field over one bucket: a plain field by its subtotal, a
    /// calculated one by its formula over each named field's sum.
    fn cell(&mut self, dfi: f64, predicates: &[Predicate]) -> Result<Option<f64>> {
        let Some(data_field) = at(&self.definition.data_fields, dfi) else {
            return Err(refresh(format!("Data field {} is missing.", num_str(dfi))));
        };
        let picked = self.matching(predicates);
        if let Some(Some(ast)) = index(dfi).and_then(|dfi| self.asts.get(dfi)) {
            let (rows, by_name) = (self.rows, &self.by_name);
            return Ok(ast.evaluate(&mut |name| {
                let field = by_name.get(&name.to_owned()).copied().unwrap_or(f64::NAN);
                aggregate("sum", values_of(rows, &picked, field))
                    .ok()
                    .flatten()
            }));
        }
        aggregate(
            &data_field.subtotal,
            values_of(self.rows, &picked, data_field.field),
        )
    }

    /// [`Cells::cell`] remembered under `key` (a denominator many cells share).
    fn memo_cell(
        &mut self,
        key: String,
        dfi: f64,
        predicates: &[Predicate],
    ) -> Result<Option<f64>> {
        let key = format!("{key}:{}", num_str(dfi));
        if let Some(found) = self.memo.get(&key) {
            return Ok(*found);
        }
        let value = self.cell(dfi, predicates)?;
        self.memo.insert(key, value);
        Ok(value)
    }
}
