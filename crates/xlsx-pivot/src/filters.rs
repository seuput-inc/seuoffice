//! Label and value filters (pivot-filters). Members that fail a filter are
//! hidden entries of the field, and their source rows leave every aggregate.
use serde_json::{Map, Value};

use crate::js::lower;
use crate::wire::{PivotError, Result, js_number};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LabelOp {
    Equal,
    Contains,
    BeginsWith,
}

/// A member label equals, contains or begins with `value`, case-insensitively.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelFilter {
    pub field: f64,
    pub op: LabelOp,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ValueOp {
    Top,
    GreaterThan,
    Between,
}

/// A field's members kept by their aggregate of one data field.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueFilter {
    pub field: f64,
    pub data_field: f64,
    pub op: ValueOp,
    pub count: Option<f64>,
    pub from: Option<f64>,
    pub to: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    Label(LabelFilter),
    Value(ValueFilter),
}

fn type_error(what: &str) -> PivotError {
    PivotError::Type(format!("a pivot filter has no valid {what}"))
}

fn optional_number(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object.get(key).and_then(js_number)
}

impl LabelFilter {
    pub fn from_json(value: &Value) -> Result<LabelFilter> {
        let object = value.as_object().ok_or_else(|| type_error("shape"))?;
        Ok(LabelFilter {
            field: optional_number(object, "field").unwrap_or(f64::NAN),
            op: match object.get("op").and_then(Value::as_str) {
                Some("equal") => LabelOp::Equal,
                Some("contains") => LabelOp::Contains,
                Some("beginsWith") => LabelOp::BeginsWith,
                _ => return Err(type_error("label operator")),
            },
            value: object
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| type_error("label"))?
                .to_owned(),
        })
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "kind": "label",
            "field": crate::wire::num(self.field),
            "op": match self.op {
                LabelOp::Equal => "equal",
                LabelOp::Contains => "contains",
                LabelOp::BeginsWith => "beginsWith",
            },
            "value": self.value,
        })
    }

    /// `matchesLabelFilter(filter, memberLabel)`
    pub fn matches(&self, member_label: &str) -> bool {
        let member = lower(member_label);
        let value = lower(&self.value);
        match self.op {
            LabelOp::Equal => member == value,
            LabelOp::Contains => member.contains(&value),
            LabelOp::BeginsWith => member.starts_with(&value),
        }
    }
}

impl ValueFilter {
    pub fn from_json(value: &Value) -> Result<ValueFilter> {
        let object = value.as_object().ok_or_else(|| type_error("shape"))?;
        Ok(ValueFilter {
            field: optional_number(object, "field").unwrap_or(f64::NAN),
            data_field: optional_number(object, "dataField").unwrap_or(f64::NAN),
            op: match object.get("op").and_then(Value::as_str) {
                Some("top") => ValueOp::Top,
                Some("greaterThan") => ValueOp::GreaterThan,
                Some("between") => ValueOp::Between,
                _ => return Err(type_error("value operator")),
            },
            count: optional_number(object, "count"),
            from: optional_number(object, "from"),
            to: optional_number(object, "to"),
        })
    }

    /// `allowedByValueFilter(filter, totals)`: the kept keys, in the order the
    /// TypeScript's Set holds them (ranked for top, input order otherwise).
    /// A member without an aggregate (None) is never kept.
    pub fn allowed<K: Clone>(&self, totals: &[(K, Option<f64>)]) -> Vec<K> {
        match self.op {
            ValueOp::Top => {
                let mut ranked: Vec<(usize, &K, f64)> = totals
                    .iter()
                    .filter_map(|(key, total)| total.map(|total| (key, total)))
                    .enumerate()
                    .map(|(order, (key, total))| (order, key, total))
                    .collect();
                // (a, b) => b.total - a.total || a.order - b.order
                jscompat::sort_by_number(&mut ranked, |a, b| {
                    let by_total = b.2 - a.2;
                    if by_total != 0.0 && !by_total.is_nan() {
                        by_total
                    } else {
                        a.0 as f64 - b.0 as f64
                    }
                });
                let wanted = jscompat::math_max(1.0, self.count.unwrap_or(10.0));
                let end = slice_end(wanted, ranked.len());
                ranked[..end]
                    .iter()
                    .map(|(_, key, _)| (*key).clone())
                    .collect()
            }
            ValueOp::GreaterThan => {
                let from = self.from.unwrap_or(0.0);
                totals
                    .iter()
                    .filter(|(_, total)| total.is_some_and(|total| total > from))
                    .map(|(key, _)| key.clone())
                    .collect()
            }
            ValueOp::Between => {
                let from = self.from.unwrap_or(f64::NEG_INFINITY);
                let to = self.to.unwrap_or(f64::INFINITY);
                totals
                    .iter()
                    .filter(|(_, total)| total.is_some_and(|total| total >= from && total <= to))
                    .map(|(key, _)| key.clone())
                    .collect()
            }
        }
    }

    pub fn to_json(&self) -> Value {
        let mut out = serde_json::json!({
            "kind": "value",
            "field": crate::wire::num(self.field),
            "dataField": crate::wire::num(self.data_field),
            "op": match self.op {
                ValueOp::Top => "top",
                ValueOp::GreaterThan => "greaterThan",
                ValueOp::Between => "between",
            },
        });
        for (key, value) in [("count", self.count), ("from", self.from), ("to", self.to)] {
            if let Some(value) = value {
                out[key] = crate::wire::num(value);
            }
        }
        out
    }
}

/// The end `slice(0, end)` takes: ToIntegerOrInfinity, clamped.
fn slice_end(end: f64, length: usize) -> usize {
    if end.is_nan() || end <= 0.0 {
        return 0;
    }
    let end = end.trunc();
    if end >= length as f64 {
        length
    } else {
        end as usize
    }
}

impl Filter {
    pub fn from_json(value: &Value) -> Result<Filter> {
        match value.get("kind").and_then(Value::as_str) {
            Some("label") => Ok(Filter::Label(LabelFilter::from_json(value)?)),
            Some("value") => Ok(Filter::Value(ValueFilter::from_json(value)?)),
            _ => Err(type_error("kind")),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Filter::Label(filter) => filter.to_json(),
            Filter::Value(filter) => filter.to_json(),
        }
    }
}

/// `isValidPivotFilter(value)` over a value the binding knows nothing of.
pub fn is_valid_pivot_filter(value: &Value) -> bool {
    let Value::Object(candidate) = value else {
        return false;
    };
    let is_number = |key: &str| candidate.get(key).and_then(js_number).is_some();
    if !is_number("field") {
        return false;
    }
    let op = candidate.get("op").and_then(Value::as_str);
    match candidate.get("kind").and_then(Value::as_str) {
        Some("label") => {
            matches!(op, Some("equal" | "contains" | "beginsWith"))
                && candidate.get("value").is_some_and(Value::is_string)
        }
        Some("value") => {
            if !is_number("dataField") {
                return false;
            }
            match op {
                Some("top") => {
                    optional_number(candidate, "count").is_some_and(|count| count >= 1.0)
                }
                Some("greaterThan") => is_number("from"),
                Some("between") => is_number("from") && is_number("to"),
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn value_filter(op: &str, extra: Value) -> ValueFilter {
        let mut filter = json!({"kind": "value", "field": 0, "dataField": 0, "op": op});
        for (key, value) in extra.as_object().unwrap() {
            filter[key] = value.clone();
        }
        ValueFilter::from_json(&filter).unwrap()
    }

    #[test]
    fn top_ranks_by_total_then_input_order() {
        let totals = [
            ("a", Some(5.0)),
            ("b", None),
            ("c", Some(9.0)),
            ("d", Some(5.0)),
        ];
        assert_eq!(
            value_filter("top", json!({"count": 2})).allowed(&totals),
            ["c", "a"]
        );
        assert_eq!(
            value_filter("top", json!({"count": 0})).allowed(&totals),
            ["c"]
        );
        assert_eq!(
            value_filter("top", json!({"count": 2.7})).allowed(&totals),
            ["c", "a"]
        );
        assert_eq!(
            value_filter("top", json!({})).allowed(&totals),
            ["c", "a", "d"]
        );
    }

    #[test]
    fn thresholds_keep_input_order() {
        let totals = [
            ("a", Some(5.0)),
            ("b", None),
            ("c", Some(9.0)),
            ("d", Some(1.0)),
        ];
        assert_eq!(
            value_filter("greaterThan", json!({"from": 4})).allowed(&totals),
            ["a", "c"]
        );
        assert_eq!(
            value_filter("between", json!({"from": 1, "to": 5})).allowed(&totals),
            ["a", "d"]
        );
    }

    #[test]
    fn labels_match_case_insensitively() {
        let filter = |op: &str, value: &str| {
            LabelFilter::from_json(&json!({"kind": "label", "field": 0, "op": op, "value": value}))
                .unwrap()
        };
        assert!(filter("equal", "EAST").matches("East"));
        assert!(filter("contains", "as").matches("East"));
        assert!(!filter("beginsWith", "as").matches("East"));
        assert!(filter("contains", "").matches("East"));
    }

    #[test]
    fn validates_filters() {
        assert!(is_valid_pivot_filter(
            &json!({"kind": "label", "field": 1, "op": "equal", "value": "x"})
        ));
        assert!(!is_valid_pivot_filter(
            &json!({"kind": "label", "field": "1", "op": "equal", "value": "x"})
        ));
        assert!(is_valid_pivot_filter(
            &json!({"kind": "value", "field": 1, "dataField": 0, "op": "top", "count": 1})
        ));
        assert!(!is_valid_pivot_filter(
            &json!({"kind": "value", "field": 1, "dataField": 0, "op": "top", "count": 0})
        ));
        assert!(!is_valid_pivot_filter(
            &json!({"kind": "value", "field": 1, "dataField": 0, "op": "between", "from": 1})
        ));
    }
}
