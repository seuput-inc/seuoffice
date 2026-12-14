//! Layout growth on refresh, slicers, and re-applying a pivot's label and
//! value filters (`growPivotDefinition`, `applyPivotSlicer` of pivot-engine).
//!
//! The binding rebuilds the TypeScript's new definition from what changed:
//! `additions` (new shared items per field, appended), `fieldItems` (the
//! whole item list of each field whose list changed), and the rebuilt
//! `rowLines`/`colLines` where an axis was rebuilt.
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use crate::engine::{
    RowKeys, aggregate, assert_source_matches_cache, axis_fields, page_predicates,
    parse_calculated, source_fields_by_name,
};
use crate::filters::Filter;
use crate::js::{NumKey, OrderedMap, at, index_of_num, num_str};
use crate::model::{DataField, Definition, FieldItem, Line, cell_at, index};
use crate::wire::{Cell, PivotError, Result, num};

fn refresh(message: impl Into<String>) -> PivotError {
    PivotError::Refresh(message.into())
}

/// `growPivotDefinition(definition, sourceValues)`
pub fn grow(definition: &Definition, source: &[Vec<Cell>]) -> Result<Value> {
    assert_source_matches_cache(definition, source)?;
    let rows = &source[1..];

    // members missing from the cache, first seen first; a grouped field's
    // new members are group labels, the space its shared items are in
    let mut additions: OrderedMap<NumKey, (f64, Vec<Cell>)> = OrderedMap::default();
    for field in axis_fields(definition) {
        let grouping = definition.grouping(field);
        let mut known: HashSet<String> = definition
            .field(field)
            .map(|cache| cache.shared_items.iter().map(Cell::group_key).collect())
            .unwrap_or_default();
        let mut added = Vec::new();
        for row in rows {
            let raw = cell_at(row, field);
            let value = match grouping {
                Some(grouping) => Cell::Str(grouping.group_label(raw)),
                None => raw.clone(),
            };
            if !known.insert(value.group_key()) {
                continue;
            }
            // a blank cell is <m/> in the cache
            added.push(match value {
                Cell::Undefined => Cell::Null,
                Cell::Str(text) if text.is_empty() => Cell::Null,
                other => other,
            });
        }
        if !added.is_empty() {
            additions.set(NumKey::of(field), (field, added));
        }
    }

    // appended, never reordered: item references of lines and filters stay valid
    let mut grown = definition.clone();
    for (index, field) in grown.fields.iter_mut().enumerate() {
        if let Some((_, added)) = additions.get(&NumKey::of(index as f64)) {
            field.shared_items.extend(added.iter().cloned());
        }
    }
    let mut changed_items: HashSet<usize> = HashSet::new();
    for (index, items) in grown.field_items.iter_mut().enumerate() {
        let Some((_, added)) = additions.get(&NumKey::of(index as f64)) else {
            continue;
        };
        let Some(base) = definition
            .fields
            .get(index)
            .map(|field| field.shared_items.len())
        else {
            return Err(PivotError::Type(
                "Cannot read properties of undefined (reading 'sharedItems')".into(),
            ));
        };
        items.extend((0..added.len()).map(|offset| FieldItem {
            x: Some((base + offset) as f64),
            hidden: false,
        }));
        changed_items.insert(index);
    }

    // filters again: a grown member, or an old one whose aggregate moved, may
    // now fail one
    let reapplied = reapply_filters(&grown, rows)?;
    if !reapplied.changed.is_empty() {
        grown.field_items = reapplied.field_items;
        changed_items.extend(reapplied.changed.iter().copied());
    }

    if additions.is_empty() && reapplied.changed.is_empty() {
        return Ok(json!({ "grown": false }));
    }
    let affected = |field: &f64| {
        additions.contains_key(&NumKey::of(*field))
            || index(*field).is_some_and(|field| reapplied.changed.contains(&field))
    };
    let mut out = json!({
        "grown": true,
        "additions": additions
            .iter()
            .filter(|(_, (field, _))| index(*field).is_some_and(|field| field < definition.fields.len()))
            .map(|(_, (field, added))| json!([num(*field), added.iter().map(Cell::to_json).collect::<Vec<_>>()]))
            .collect::<Vec<_>>(),
        "fieldItems": items_json(&grown, &changed_items),
    });
    if definition.row_fields.iter().any(affected) {
        let lines =
            rebuild_axis_lines(&grown, &definition.row_fields, &definition.row_lines, rows)?;
        out["rowLines"] = lines_json(&lines);
    }
    if definition.col_fields.iter().any(affected) {
        let lines =
            rebuild_axis_lines(&grown, &definition.col_fields, &definition.col_lines, rows)?;
        out["colLines"] = lines_json(&lines);
    }
    Ok(out)
}

fn items_json(definition: &Definition, fields: &HashSet<usize>) -> Value {
    let mut fields: Vec<&usize> = fields.iter().collect();
    fields.sort();
    Value::Array(
        fields
            .into_iter()
            .filter_map(|field| {
                definition.field_items.get(*field).map(|items| {
                    json!([
                        field,
                        items.iter().map(FieldItem::to_json).collect::<Vec<_>>()
                    ])
                })
            })
            .collect(),
    )
}

fn lines_json(lines: &[Line]) -> Value {
    Value::Array(lines.iter().map(Line::to_json).collect())
}

/// `applyPivotSlicer(definition, sourceValues, field, selectedMembers)`:
/// unselected members become hidden items and the field's axis is rebuilt;
/// None selects every member (clears the slicer).
pub fn apply_slicer(
    definition: &Definition,
    source: &[Vec<Cell>],
    field: f64,
    selected: Option<Vec<f64>>,
) -> Result<Value> {
    assert_source_matches_cache(definition, source)?;
    if !axis_fields(definition)
        .iter()
        .any(|axis| NumKey::of(*axis) == NumKey::of(field))
    {
        return Err(refresh(
            "A slicer can only bind to a dimension field in rows/columns/report filters.",
        ));
    }
    let items = definition.items(field);
    let selected: Option<HashSet<NumKey>> = match selected {
        None => None,
        Some(members) => {
            let mut seen = HashSet::new();
            for member in members {
                if !seen.insert(NumKey::of(member)) {
                    continue;
                }
                if at(items, member).is_none_or(|item| item.x.is_none()) {
                    return Err(refresh(format!(
                        "Slicer-selected member {} does not exist.",
                        num_str(member)
                    )));
                }
            }
            Some(seen)
        }
    };
    let mut changed = false;
    let next: Vec<FieldItem> = items
        .iter()
        .enumerate()
        .map(|(member, item)| {
            if item.x.is_none() {
                return item.clone();
            }
            let hidden = selected
                .as_ref()
                .is_some_and(|selected| !selected.contains(&NumKey::of(member as f64)));
            changed |= hidden != item.hidden;
            FieldItem { x: item.x, hidden }
        })
        .collect();
    if !changed {
        return Ok(json!({ "changed": false }));
    }
    let mut base = definition.clone();
    if let Some(slot) = index(field).and_then(|field| base.field_items.get_mut(field)) {
        *slot = next.clone();
    }
    let rows = &source[1..];
    let mut out = json!({
        "changed": true,
        "items": next.iter().map(FieldItem::to_json).collect::<Vec<_>>(),
    });
    // a report filter has no layout of its own: the hidden bits are enough
    if index_of_num(&definition.row_fields, field).is_some() {
        let lines = rebuild_axis_lines(&base, &definition.row_fields, &definition.row_lines, rows)?;
        out["rowLines"] = lines_json(&lines);
    }
    if index_of_num(&definition.col_fields, field).is_some() {
        let lines = rebuild_axis_lines(&base, &definition.col_fields, &definition.col_lines, rows)?;
        out["colLines"] = lines_json(&lines);
    }
    Ok(out)
}

struct Reapplied {
    field_items: Vec<Vec<FieldItem>>,
    changed: HashSet<usize>,
}

/// Each filtered field's member visibility from `definition.filters`: label
/// filters match member labels; value filters aggregate each candidate member
/// over the rows the report filters and the filters so far let through, then
/// keep by top, greater-than or between.
fn reapply_filters(definition: &Definition, rows: &[Vec<Cell>]) -> Result<Reapplied> {
    let mut changed = HashSet::new();
    if definition.filters.is_empty() {
        return Ok(Reapplied {
            field_items: definition.field_items.clone(),
            changed,
        });
    }
    let member_label = |field: f64, item: &FieldItem| -> String {
        item.x
            .and_then(|x| definition.shared(field, x))
            .map_or_else(String::new, Cell::string_or_empty)
    };
    // candidate members per filtered field, every real item at first
    let mut allowed: OrderedMap<NumKey, (f64, BTreeSet<usize>)> = OrderedMap::default();
    let ensure = |allowed: &mut OrderedMap<NumKey, (f64, BTreeSet<usize>)>, field: f64| {
        if !allowed.contains_key(&NumKey::of(field)) {
            let members = definition
                .items(field)
                .iter()
                .enumerate()
                .filter(|(_, item)| item.x.is_some())
                .map(|(member, _)| member)
                .collect();
            allowed.set(NumKey::of(field), (field, members));
        }
    };

    for filter in &definition.filters {
        let Filter::Label(filter) = filter else {
            continue;
        };
        ensure(&mut allowed, filter.field);
        let Some((_, members)) = allowed.get_mut(&NumKey::of(filter.field)) else {
            continue;
        };
        for (member, item) in definition.items(filter.field).iter().enumerate() {
            if item.x.is_none() || !members.contains(&member) {
                continue;
            }
            if !filter.matches(&member_label(filter.field, item)) {
                members.remove(&member);
            }
        }
    }

    let pages = page_predicates(definition)?;
    let mut keys = RowKeys::new(definition, rows);
    // member key to member index, the last item of a key winning
    let mut member_keys: HashMap<NumKey, HashMap<String, usize>> = HashMap::new();
    let mut ensure_member_keys = |field: f64| {
        member_keys
            .entry(NumKey::of(field))
            .or_insert_with(|| {
                let mut by_key = HashMap::new();
                for (member, item) in definition.items(field).iter().enumerate() {
                    if let Some(shared) = item.x.and_then(|x| definition.shared(field, x)) {
                        by_key.insert(shared.group_key(), member);
                    }
                }
                by_key
            })
            .clone()
    };
    for filter in &definition.filters {
        let Filter::Value(filter) = filter else {
            continue;
        };
        let Some(data_field) = at(&definition.data_fields, filter.data_field) else {
            return Err(refresh(format!(
                "The data field {} referenced by the value filter is missing.",
                num_str(filter.data_field)
            )));
        };
        ensure(&mut allowed, filter.field);
        let filter_keys = ensure_member_keys(filter.field);
        let scopes: Vec<(f64, BTreeSet<usize>, HashMap<String, usize>)> = allowed
            .iter()
            .map(|(_, (field, members))| (*field, members.clone(), ensure_member_keys(*field)))
            .collect();
        let base_rows: Vec<usize> = (0..rows.len())
            .filter(|&row| {
                keys.matches(row, &pages)
                    && scopes.iter().all(|(field, members, by_key)| {
                        by_key
                            .get(keys.key(*field, row))
                            .is_some_and(|member| members.contains(member))
                    })
            })
            .collect();
        let members: Vec<usize> = allowed
            .get(&NumKey::of(filter.field))
            .map(|(_, members)| members.iter().copied().collect())
            .unwrap_or_default();
        let mut totals = Vec::new();
        for member in &members {
            let picked: Vec<usize> = base_rows
                .iter()
                .copied()
                .filter(|&row| filter_keys.get(keys.key(filter.field, row)) == Some(member))
                .collect();
            totals.push((
                *member,
                aggregate_over_rows(definition, data_field, rows, &picked)?,
            ));
        }
        let kept: HashSet<usize> = filter.allowed(&totals).into_iter().collect();
        if let Some((_, members)) = allowed.get_mut(&NumKey::of(filter.field)) {
            members.retain(|member| kept.contains(member));
        }
    }

    let field_items = definition
        .field_items
        .iter()
        .enumerate()
        .map(|(field, items)| {
            let Some((_, members)) = allowed.get(&NumKey::of(field as f64)) else {
                return items.clone();
            };
            let mut differs = false;
            let next: Vec<FieldItem> = items
                .iter()
                .enumerate()
                .map(|(member, item)| {
                    if item.x.is_none() {
                        return item.clone();
                    }
                    let hidden = !members.contains(&member);
                    differs |= hidden != item.hidden;
                    FieldItem { x: item.x, hidden }
                })
                .collect();
            if !differs {
                return items.clone();
            }
            changed.insert(field);
            next
        })
        .collect();
    Ok(Reapplied {
        field_items,
        changed,
    })
}

/// One data field over some source rows: a plain field by its subtotal, a
/// calculated one by its formula over each named field's sum.
fn aggregate_over_rows(
    definition: &Definition,
    data_field: &DataField,
    rows: &[Vec<Cell>],
    picked: &[usize],
) -> Result<Option<f64>> {
    let cells = |field: f64| picked.iter().map(move |row| cell_at(&rows[*row], field));
    if let Some(text) = &data_field.formula {
        let by_name = source_fields_by_name(definition);
        let ast = parse_calculated(&data_field.name, text, &by_name)?;
        return Ok(ast.evaluate(&mut |name| {
            let field = by_name.get(&name.to_owned()).copied().unwrap_or(f64::NAN);
            aggregate("sum", cells(field)).ok().flatten()
        }));
    }
    aggregate(&data_field.subtotal, cells(data_field.field))
}

/// One axis's layout lines rebuilt: member combinations that occur (the old
/// data lines' and the source's), expanded level by level in item order,
/// keeping the old layout's subtotal depths and its grand-total lines; the
/// data-field position (-2) expands one line per data field.
fn rebuild_axis_lines(
    definition: &Definition,
    axis: &[f64],
    old_lines: &[Line],
    rows: &[Vec<Cell>],
) -> Result<Vec<Line>> {
    if old_lines.iter().any(|line| line.t == "blank") {
        return Err(refresh(
            "Pivot layouts containing blank lines do not support automatic growth — refresh in Excel.",
        ));
    }
    let levels = axis.len();
    // compact and outline layouts have heading lines that fix fewer levels
    if old_lines
        .iter()
        .any(|line| line.t == "data" && line.depth != levels as f64)
    {
        return Err(refresh(
            "Compact/outline pivot layouts do not support automatic growth yet — refresh in Excel.",
        ));
    }
    let order: Vec<Vec<(f64, String)>> = axis
        .iter()
        .map(|&field| {
            if field == -2.0 {
                return (0..definition.data_fields.len())
                    .map(|index| (index as f64, format!("d{index}")))
                    .collect();
            }
            definition
                .items(field)
                .iter()
                .enumerate()
                .filter(|(_, item)| !item.hidden)
                .filter_map(|(member, item)| {
                    let shared = definition.shared(field, item.x?)?;
                    Some((member as f64, shared.group_key()))
                })
                .collect()
        })
        .collect();
    let real: Vec<(f64, usize)> = axis
        .iter()
        .enumerate()
        .filter(|(_, field)| **field != -2.0)
        .map(|(level, field)| (*field, level))
        .collect();
    let mut prefixes: HashSet<String> = HashSet::new();
    let mut add_combo = |keys: &[String]| {
        for length in 1..=keys.len() {
            prefixes.insert(keys[..length].join("\u{0}"));
        }
    };
    let mut member_keys: HashMap<String, String> = HashMap::new();
    for (level, entries) in order.iter().enumerate() {
        let field = axis[level];
        if field == -2.0 {
            continue;
        }
        for (member, key) in entries {
            member_keys.insert(
                format!("{}:{}", num_str(field), num_str(*member)),
                key.clone(),
            );
        }
    }
    for line in old_lines.iter().filter(|line| line.t == "data") {
        // a line on a hidden or stale item drops its combination, as a refresh would
        let keys: Option<Vec<String>> = real
            .iter()
            .map(|(field, level)| {
                let member = line.members.get(*level).copied().flatten()?;
                member_keys
                    .get(&format!("{}:{}", num_str(*field), num_str(member)))
                    .cloned()
            })
            .collect();
        if let Some(keys) = keys {
            add_combo(&keys);
        }
    }
    let mut row_keys = RowKeys::new(definition, rows);
    for row in 0..rows.len() {
        let keys: Vec<String> = real
            .iter()
            .map(|(field, _)| row_keys.key(*field, row).to_owned())
            .collect();
        add_combo(&keys);
    }
    let subtotal_depths: HashSet<NumKey> = old_lines
        .iter()
        .filter(|line| line.t == "default")
        .map(|line| NumKey::of(line.depth))
        .collect();

    let mut rebuilt = Vec::new();
    if levels > 0 {
        let mut walk = Walk {
            axis,
            order: &order,
            prefixes: &prefixes,
            subtotal_depths: &subtotal_depths,
            out: &mut rebuilt,
        };
        walk.emit(0, vec![None; levels], Vec::new(), 0.0);
    }
    // grand totals stay as they were (one per data field on a data-field axis)
    rebuilt.extend(old_lines.iter().filter(|line| line.t == "grand").cloned());
    Ok(rebuilt)
}

struct Walk<'w> {
    axis: &'w [f64],
    order: &'w [Vec<(f64, String)>],
    prefixes: &'w HashSet<String>,
    subtotal_depths: &'w HashSet<NumKey>,
    out: &'w mut Vec<Line>,
}

impl Walk<'_> {
    fn emit(
        &mut self,
        level: usize,
        members: Vec<Option<f64>>,
        keys: Vec<String>,
        data_field: f64,
    ) {
        let levels = self.axis.len();
        let field = self.axis[level];
        for (member, key) in &self.order[level] {
            let next_keys = if field == -2.0 {
                keys.clone()
            } else {
                let mut next = keys.clone();
                next.push(key.clone());
                next
            };
            if field != -2.0 && !self.prefixes.contains(&next_keys.join("\u{0}")) {
                continue;
            }
            let mut next_members = members.clone();
            next_members[level] = Some(*member);
            let next_data_field = if field == -2.0 { *member } else { data_field };
            if level == levels - 1 {
                self.out.push(Line {
                    t: "data".into(),
                    members: next_members,
                    depth: levels as f64,
                    data_field: next_data_field,
                });
            } else {
                self.emit(level + 1, next_members.clone(), next_keys, next_data_field);
                if self
                    .subtotal_depths
                    .contains(&NumKey::of((level + 1) as f64))
                {
                    self.out.push(Line {
                        t: "default".into(),
                        members: next_members
                            .iter()
                            .enumerate()
                            .map(|(index, member)| if index <= level { *member } else { None })
                            .collect(),
                        depth: (level + 1) as f64,
                        data_field: next_data_field,
                    });
                }
            }
        }
    }
}
