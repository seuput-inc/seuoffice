//! Grouped dimension fields (pivot-grouping): date units and numeric ranges.
//! Baking a new pivot and recomputing a file's share these labels, so the
//! group members stay one space across both.
use serde_json::Value;

use crate::dates::{month_label, parse_date_parts};
use crate::js::{num_str, to_number, trim};
use crate::wire::{Cell, is_undefined, js_number};

/// A field's grouping rule. A rule whose kind is not `date` groups as a range,
/// as the TypeScript's `kind === 'date'` test did.
#[derive(Clone, Debug, PartialEq)]
pub enum Grouping {
    Date(DateUnit),
    Range { step: f64, start: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DateUnit {
    Year,
    Quarter,
    /// `month`, and any other unit (the TypeScript's last branch)
    Month,
}

impl Grouping {
    pub fn from_json(rule: &Value) -> Grouping {
        if rule.get("kind").and_then(Value::as_str) == Some("date") {
            return Grouping::Date(match rule.get("dateUnit").and_then(Value::as_str) {
                Some("year") => DateUnit::Year,
                Some("quarter") => DateUnit::Quarter,
                _ => DateUnit::Month,
            });
        }
        let start = rule.get("rangeStart");
        Grouping::Range {
            step: rule
                .get("rangeStep")
                .and_then(js_number)
                .unwrap_or(f64::NAN),
            // `rangeStart ?? 0`
            start: if is_undefined(start) || start == Some(&Value::Null) {
                0.0
            } else {
                start.and_then(js_number).unwrap_or(f64::NAN)
            },
        }
    }

    /// `groupValue(grouping, value)`: the group label, and the sort key within
    /// the field (None for values that pass through as their own label).
    pub fn group_value(&self, value: &Cell) -> (String, Option<f64>) {
        if value.is_blank() {
            return (String::new(), None);
        }
        match self {
            Grouping::Date(unit) => {
                if let Cell::Bool(_) = value {
                    return (value.js_string(), None);
                }
                let Some((year, month)) = parse_date_parts(value) else {
                    return (value.js_string(), None);
                };
                match unit {
                    DateUnit::Year => (num_str(year), Some(year)),
                    DateUnit::Quarter => {
                        let quarter = ((month - 1.0) / 3.0).floor() + 1.0;
                        (format!("Q{}", num_str(quarter)), Some(quarter))
                    }
                    DateUnit::Month => (
                        month_label(month).unwrap_or("undefined").to_owned(),
                        Some(month),
                    ),
                }
            }
            Grouping::Range { step, start } => {
                let numeric = match value {
                    Cell::Num(number) => *number,
                    other => to_number(trim(&other.js_string())),
                };
                if !numeric.is_finite() {
                    return (value.js_string(), None);
                }
                let bucket_start = start
                    + range_bucket_index(
                        (numeric - start) / step,
                        (numeric.abs() + start.abs()) / step,
                    ) * step;
                // half-open intervals [bucketStart, bucketStart + step)
                (
                    format!(
                        "{}-{}",
                        format_boundary(bucket_start),
                        format_boundary(bucket_start + step)
                    ),
                    Some(bucket_start),
                )
            }
        }
    }

    /// `groupLabel(grouping, value)`
    pub fn group_label(&self, value: &Cell) -> String {
        self.group_value(value).0
    }
}

/// The rounding error lives in `numeric - start`, so the tolerance scales with
/// the operands' magnitude, not with the quotient.
fn range_bucket_index(quotient: f64, magnitude: f64) -> f64 {
    let nearest = jscompat::math_round(quotient);
    if (quotient - nearest).abs() <= magnitude * 4.0 * f64::EPSILON {
        nearest
    } else {
        quotient.floor()
    }
}

/// `String(Number(value.toFixed(10)))`: bucket boundaries without float noise
/// such as 0.30000000000000004. `toFixed` rounds the exact binary value, a tie
/// away from zero.
pub fn format_boundary(number: f64) -> String {
    if !number.is_finite() || number.abs() >= 1e21 {
        return num_str(number);
    }
    let bits = number.abs().to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1_u64 << 52) - 1);
    let (mantissa, exp) = if exp_bits == 0 {
        (frac, -1074)
    } else {
        (frac | (1_u64 << 52), exp_bits - 1075)
    };
    // |number| * 10^10 = mantissa * 5^10 * 2^(exp + 10)
    let scaled = u128::from(mantissa) * 9_765_625_u128;
    let shift = exp + 10;
    let rounded = if shift >= 0 {
        scaled << (shift as u32)
    } else {
        let right = (-shift) as u32;
        if right >= 128 {
            0
        } else {
            let q = scaled >> right;
            q + u128::from((scaled & ((1_u128 << right) - 1)) >= (1_u128 << (right - 1)))
        }
    };
    let sign = if number < 0.0 { "-" } else { "" };
    let fixed = format!(
        "{sign}{}.{:010}",
        rounded / 10_000_000_000_u128,
        rounded % 10_000_000_000_u128
    );
    num_str(to_number(&fixed))
}

/// `isValidGrouping(value)` over a value the binding knows nothing of.
pub fn is_valid_grouping(value: &Value) -> bool {
    let Value::Object(candidate) = value else {
        // arrays are objects to `typeof`, without a kind
        return false;
    };
    match candidate.get("kind").and_then(Value::as_str) {
        Some("date") => matches!(
            candidate.get("dateUnit").and_then(Value::as_str),
            Some("year" | "quarter" | "month")
        ),
        Some("range") => {
            let step = candidate.get("rangeStep").and_then(js_number);
            let start = candidate.get("rangeStart");
            step.is_some_and(|step| step.is_finite() && step > 0.0)
                && (is_undefined(start)
                    || start
                        .and_then(js_number)
                        .is_some_and(|start| start.is_finite()))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn range(step: f64, start: f64) -> Grouping {
        Grouping::Range { step, start }
    }

    #[test]
    fn ranges_absorb_float_noise() {
        let g = range(0.1, 0.0);
        assert_eq!(g.group_value(&Cell::Num(0.3)).0, "0.3-0.4");
        assert_eq!(range(10.0, 5.0).group_value(&Cell::Num(4.0)).0, "-5-5");
        assert_eq!(
            range(10.0, 0.0).group_value(&Cell::Str(" 25 ".into())).0,
            "20-30"
        );
        assert_eq!(
            range(10.0, 0.0).group_value(&Cell::Str("abc".into())).0,
            "abc"
        );
        assert_eq!(
            range(10.0, 0.0).group_value(&Cell::Null),
            (String::new(), None)
        );
    }

    #[test]
    fn dates_group_by_unit() {
        let year = Grouping::Date(DateUnit::Year);
        let quarter = Grouping::Date(DateUnit::Quarter);
        let month = Grouping::Date(DateUnit::Month);
        let value = Cell::Str("2024-05-17".into());
        assert_eq!(year.group_value(&value), ("2024".into(), Some(2024.0)));
        assert_eq!(quarter.group_value(&value), ("Q2".into(), Some(2.0)));
        assert_eq!(month.group_value(&value), ("May".into(), Some(5.0)));
        assert_eq!(month.group_value(&Cell::Bool(true)), ("true".into(), None));
    }

    #[test]
    fn validates_rules() {
        assert!(is_valid_grouping(
            &json!({"kind": "date", "dateUnit": "year"})
        ));
        assert!(!is_valid_grouping(
            &json!({"kind": "date", "dateUnit": "week"})
        ));
        assert!(is_valid_grouping(&json!({"kind": "range", "rangeStep": 5})));
        assert!(!is_valid_grouping(
            &json!({"kind": "range", "rangeStep": 0})
        ));
        assert!(!is_valid_grouping(
            &json!({"kind": "range", "rangeStep": 5, "rangeStart": null})
        ));
        assert!(!is_valid_grouping(
            &json!({"kind": "range", "rangeStep": {"$num": "Infinity"}})
        ));
        assert!(!is_valid_grouping(&json!([1])));
    }
}
