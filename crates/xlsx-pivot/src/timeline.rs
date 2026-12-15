//! Pivot timelines (pivot-timeline): a month-range filter over one date
//! field. The range picks a member set and rides the slicers' hidden items.
//! Months count from year 0 (`year * 12 + month - 1`), so ranges compare
//! across years as plain integers.
use serde_json::{Value, json};

use crate::dates::parse_date_parts;
use crate::js::at;
use crate::model::FieldItem;
use crate::wire::{Cell, PivotError, Result, js_number, num};

/// `monthKeyOf(value)`
pub fn month_key_of(value: &Cell) -> Option<f64> {
    parse_date_parts(value).map(|(year, month)| year * 12.0 + month - 1.0)
}

/// `monthKeyParts(key)`
pub fn month_key_parts(key: f64) -> (f64, f64) {
    ((key / 12.0).floor(), key % 12.0 + 1.0)
}

/// `timelineDomainOf(sharedItems, fieldItems)`: null unless every non-blank
/// member is a date (blank members stay out: a range hides them, clearing the
/// timeline shows them, as in Excel).
pub fn domain_of(shared: &[Cell], items: &[FieldItem]) -> Value {
    let mut members = Vec::new();
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for (member, item) in items.iter().enumerate() {
        let Some(x) = item.x else {
            continue;
        };
        let Some(value) = at(shared, x).filter(|value| !value.is_blank()) else {
            continue;
        };
        if let Cell::Bool(_) = value {
            return Value::Null;
        }
        let Some(key) = month_key_of(value) else {
            return Value::Null;
        };
        members.push(json!({ "member": member, "monthKey": num(key) }));
        min = jscompat::math_min(min, key);
        max = jscompat::math_max(max, key);
    }
    if members.is_empty() {
        return Value::Null;
    }
    json!({ "members": members, "minMonth": num(min), "maxMonth": num(max) })
}

/// `timelineSelection(domain, range)`: the members an inclusive month range
/// selects; a null range is no filter.
pub fn selection(domain: &Value, range: &Value) -> Result<Value> {
    if range.is_null() {
        return Ok(Value::Null);
    }
    let bound = |key: &str| range.get(key).and_then(js_number).unwrap_or(f64::NAN);
    let (start, end) = (bound("start"), bound("end"));
    let members = domain
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(|| PivotError::Type("a timeline domain has no members".into()))?;
    Ok(Value::Array(
        members
            .iter()
            .filter(|entry| {
                let key = entry
                    .get("monthKey")
                    .and_then(js_number)
                    .unwrap_or(f64::NAN);
                key >= start && key <= end
            })
            .map(|entry| entry.get("member").cloned().unwrap_or(Value::Null))
            .collect(),
    ))
}
