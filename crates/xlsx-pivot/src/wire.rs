//! The JSON wire of [`call`] and the values that cross it.
//!
//! A request is `[args, months]`: the arguments of the TypeScript function by
//! position, and the local year and month the host has answered for instants
//! an earlier pass asked about (`[[ms, year, month], …]`, see `dates`).
//! JSON has no `undefined`, NaN, infinity or -0, so the binding writes an
//! `undefined` array element as `{"$u":1}` and those numbers as
//! `{"$num":"NaN"}` (`"Infinity"`, `"-Infinity"`, `"-0"`); a property that is
//! `undefined` is left out. The reply writes NaN and the infinities the same
//! way (serde_json writes -0 as `-0.0`, which JSON.parse reads as -0).
//!
//! The reply is `{"ok": value}`, `{"need": [ms, …]}` when a date text named
//! its zone and the host's local month of that instant is not known yet, or
//! `{"error": {"kind", "message", "code"?, "params"?}}` with the error class
//! the TypeScript threw (`refresh`, `formula`, `layout`, `range`, `type`).
use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::fmt;

use crate::js::{lower, num_str, to_number, trim};
use crate::{chart, dates, engine, filters, formula, grouping, grow, layout, model, timeline};

/// A spreadsheet value as the TypeScript held it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
}

pub const BLANK_KEY: &str = "\u{0}blank";

impl Cell {
    /// `value === null || value === undefined || value === ''`
    pub fn is_blank(&self) -> bool {
        match self {
            Cell::Undefined | Cell::Null => true,
            Cell::Str(text) => text.is_empty(),
            _ => false,
        }
    }

    /// `String(value)`
    pub fn js_string(&self) -> String {
        match self {
            Cell::Undefined => "undefined".to_owned(),
            Cell::Null => "null".to_owned(),
            Cell::Bool(value) => value.to_string(),
            Cell::Num(value) => num_str(*value),
            Cell::Str(text) => text.clone(),
        }
    }

    /// `String(value ?? '')`
    pub fn string_or_empty(&self) -> String {
        match self {
            Cell::Undefined | Cell::Null => String::new(),
            other => other.js_string(),
        }
    }

    /// The pivot's case-insensitive bucket key (`groupKey` of pivot-engine).
    pub fn group_key(&self) -> String {
        match self {
            Cell::Undefined | Cell::Null => BLANK_KEY.to_owned(),
            Cell::Str(text) if text.is_empty() => BLANK_KEY.to_owned(),
            Cell::Num(value) => format!("n:{}", num_str(*value)),
            Cell::Bool(value) => format!("b:{value}"),
            Cell::Str(text) => {
                let numeric = to_number(text);
                if !trim(text).is_empty() && numeric.is_finite() {
                    format!("n:{}", num_str(numeric))
                } else {
                    format!("s:{}", lower(trim(text)))
                }
            }
        }
    }

    /// The value as the reply writes it; `undefined` as null.
    pub fn to_json(&self) -> Value {
        match self {
            Cell::Undefined | Cell::Null => Value::Null,
            Cell::Bool(value) => Value::Bool(*value),
            Cell::Num(value) => num(*value),
            Cell::Str(text) => Value::String(text.clone()),
        }
    }

    pub fn from_json(value: &Value) -> Cell {
        match value {
            Value::Null => Cell::Null,
            Value::Bool(flag) => Cell::Bool(*flag),
            Value::Number(number) => Cell::Num(number.as_f64().unwrap_or(f64::NAN)),
            Value::String(text) => Cell::Str(text.clone()),
            Value::Object(object) => {
                if object.len() == 1 && object.contains_key("$u") {
                    Cell::Undefined
                } else if let Some(spelled) = marker_number(object) {
                    Cell::Num(spelled)
                } else {
                    Cell::Str("[object Object]".to_owned())
                }
            }
            Value::Array(items) => Cell::Str(
                items
                    .iter()
                    .map(|item| Cell::from_json(item).string_or_empty())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        }
    }
}

fn marker_number(object: &Map<String, Value>) -> Option<f64> {
    if object.len() != 1 {
        return None;
    }
    object.get("$num")?.as_str().map(to_number)
}

/// `typeof value === 'number'`: a JSON number or a spelled one.
pub fn js_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::Object(object) => marker_number(object),
        _ => None,
    }
}

/// `value === undefined` for a property read: absent, or an `undefined` marker.
pub fn is_undefined(value: Option<&Value>) -> bool {
    match value {
        None => true,
        Some(Value::Object(object)) => object.len() == 1 && object.contains_key("$u"),
        _ => false,
    }
}

impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CellVisitor;
        impl<'de> Visitor<'de> for CellVisitor {
            type Value = Cell;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a cell value")
            }
            fn visit_bool<E>(self, value: bool) -> Result<Cell, E> {
                Ok(Cell::Bool(value))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Cell, E> {
                Ok(Cell::Num(value as f64))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Cell, E> {
                Ok(Cell::Num(value as f64))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Cell, E> {
                Ok(Cell::Num(value))
            }
            fn visit_str<E>(self, value: &str) -> Result<Cell, E> {
                Ok(Cell::Str(value.to_owned()))
            }
            fn visit_string<E>(self, value: String) -> Result<Cell, E> {
                Ok(Cell::Str(value))
            }
            fn visit_unit<E>(self) -> Result<Cell, E> {
                Ok(Cell::Null)
            }
            fn visit_none<E>(self) -> Result<Cell, E> {
                Ok(Cell::Null)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cell, A::Error> {
                let mut object = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    object.insert(key, map.next_value::<Value>()?);
                }
                Ok(Cell::from_json(&Value::Object(object)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Cell, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<Value>()? {
                    items.push(item);
                }
                Ok(Cell::from_json(&Value::Array(items)))
            }
        }
        deserializer.deserialize_any(CellVisitor)
    }
}

/// A number the binding may have spelled (NaN, the infinities, -0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JsNum(pub f64);

impl<'de> Deserialize<'de> for JsNum {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NumVisitor;
        impl<'de> Visitor<'de> for NumVisitor {
            type Value = JsNum;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a number")
            }
            fn visit_i64<E>(self, value: i64) -> Result<JsNum, E> {
                Ok(JsNum(value as f64))
            }
            fn visit_u64<E>(self, value: u64) -> Result<JsNum, E> {
                Ok(JsNum(value as f64))
            }
            fn visit_f64<E>(self, value: f64) -> Result<JsNum, E> {
                Ok(JsNum(value))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsNum, A::Error> {
                let mut found = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "$num" {
                        found = Some(to_number(&map.next_value::<String>()?));
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                found
                    .map(JsNum)
                    .ok_or_else(|| de::Error::custom("not a number"))
            }
        }
        deserializer.deserialize_any(NumVisitor)
    }
}

/// A number as the reply writes it.
pub fn num(value: f64) -> Value {
    if value.is_finite() {
        json!(value)
    } else {
        json!({ "$num": num_str(value) })
    }
}

/// `number | null`
pub fn opt_num(value: Option<f64>) -> Value {
    value.map_or(Value::Null, num)
}

/// What the TypeScript threw.
#[derive(Debug, Clone, PartialEq)]
pub enum PivotError {
    /// `PivotRefreshError` of pivot-engine
    Refresh(String),
    /// `PivotFormulaError` of pivot-formula
    Formula(String),
    /// `PivotLayoutError` of pivot-layout: its code and the message's values
    Layout {
        code: &'static str,
        params: Vec<(&'static str, Value)>,
    },
    /// a `RangeError`
    Range(String),
    /// a `TypeError`, or a request the binding could not have sent
    Type(String),
    Gateway(String),
}

pub type Result<T, E = PivotError> = std::result::Result<T, E>;

impl PivotError {
    pub fn message(&self) -> String {
        match self {
            PivotError::Refresh(message)
            | PivotError::Formula(message)
            | PivotError::Range(message)
            | PivotError::Gateway(message)
            | PivotError::Type(message) => message.clone(),
            PivotError::Layout { code, params } => layout::message(code, params),
        }
    }

    fn to_json(&self) -> Value {
        let kind = match self {
            PivotError::Refresh(_) => "refresh",
            PivotError::Formula(_) => "formula",
            PivotError::Layout { .. } => "layout",
            PivotError::Range(_) => "range",
            PivotError::Type(_) => "type",
            PivotError::Gateway(_) => "error",
        };
        let mut out = json!({ "kind": kind, "message": self.message() });
        if let PivotError::Layout { code, params } = self {
            out["code"] = json!(code);
            out["params"] = Value::Object(
                params
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), value.clone()))
                    .collect(),
            );
        }
        out
    }
}

/// A spelled -0 becomes the JSON number -0.0, so it reads as -0 wherever a
/// number goes, not only where a value may be spelled.
fn negative_zeros(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(negative_zeros),
        Value::Object(object) => {
            if object.len() == 1 && object.get("$num").and_then(Value::as_str) == Some("-0") {
                *value = json!(-0.0);
            } else {
                object.values_mut().for_each(negative_zeros);
            }
        }
        _ => {}
    }
}

/// One request: the arguments and the local months answered so far.
fn run<A: DeserializeOwned>(request: &str, body: impl FnOnce(A) -> Result<Value>) -> Value {
    let parsed = serde_json::from_str::<Value>(request).and_then(|mut value| {
        negative_zeros(&mut value);
        serde_json::from_value::<(A, Vec<(JsNum, JsNum, JsNum)>)>(value)
    });
    let (args, months) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            return json!({ "error": PivotError::Type(error.to_string()).to_json() });
        }
    };
    let known = months
        .into_iter()
        .map(|(ms, year, month)| (ms.0, (year.0, month.0)))
        .collect();
    let (result, need) = dates::with_months(known, || body(args));
    if !need.is_empty() {
        // whatever this pass answered, it ran on months it did not have
        return json!({ "need": need.into_iter().map(num).collect::<Vec<_>>() });
    }
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": error.to_json() }),
    }
}

/// Runs the exported function `function` of pivot-*.ts over `request` (see
/// the module comment) and answers its reply as JSON.
pub fn call(function: &str, request: &str) -> String {
    if request.len() > 64 * 1024 * 1024 && function.contains('.') {
        return json!({"error":PivotError::Type("Workbook request too large.".into()).to_json()})
            .to_string();
    }
    let reply = match function {
        name if name.starts_with("domain.") => run(request, |args: Vec<Value>| {
            crate::domain::call(name, &args).map_err(PivotError::Gateway)
        }),
        name if name.starts_with("dsl.") => run(request, |args: Vec<Value>| {
            crate::dsl::call(name, &args).map_err(PivotError::Gateway)
        }),
        name if name.starts_with("imports.") => run(request, |args: Vec<Value>| {
            crate::imports::call(name, &args).map_err(PivotError::Gateway)
        }),
        "parseDateParts" => run(request, |(value,): (Cell,)| {
            Ok(match dates::parse_date_parts(&value) {
                Some((year, month)) => json!({ "year": num(year), "month": num(month) }),
                None => Value::Null,
            })
        }),
        "groupValue" => run(request, |(rule, value): (Value, Cell)| {
            let (label, sort) = grouping::Grouping::from_json(&rule).group_value(&value);
            Ok(json!({ "label": label, "sort": opt_num(sort) }))
        }),
        "groupLabel" => run(request, |(rule, value): (Value, Cell)| {
            Ok(json!(
                grouping::Grouping::from_json(&rule).group_label(&value)
            ))
        }),
        "isValidGrouping" => run(request, |(value,): (Value,)| {
            Ok(json!(grouping::is_valid_grouping(&value)))
        }),
        "matchesLabelFilter" => run(request, |(filter, label): (Value, String)| {
            let filter = filters::LabelFilter::from_json(&filter)?;
            Ok(json!(filter.matches(&label)))
        }),
        "allowedByValueFilter" => run(request, |(filter, totals): (Value, Vec<Option<JsNum>>)| {
            let filter = filters::ValueFilter::from_json(&filter)?;
            let totals: Vec<(usize, Option<f64>)> = totals
                .into_iter()
                .enumerate()
                .map(|(index, total)| (index, total.map(|total| total.0)))
                .collect();
            Ok(json!(filter.allowed(&totals)))
        }),
        "isValidPivotFilter" => run(request, |(value,): (Value,)| {
            Ok(json!(filters::is_valid_pivot_filter(&value)))
        }),
        "parsePivotFormula" => run(request, |(text, names): (String, Vec<String>)| {
            let ast = formula::parse(&text, &names)?;
            Ok(json!({ "text": ast.format(), "fields": ast.fields() }))
        }),
        "evaluatePivotFormula" => run(
            request,
            |(text, names, values): (String, Vec<String>, Vec<Option<JsNum>>)| {
                // the formula as given, not its canonical text: a literal past
                // the largest number formats as Infinity, which does not parse
                let ast = formula::parse(&text, &names)?;
                let mut answers = values.into_iter().map(|value| value.map(|value| value.0));
                Ok(opt_num(ast.evaluate(&mut |_| answers.next().flatten())))
            },
        ),
        "recomputePivotData" => run(
            request,
            |(definition, source): (model::Definition, Vec<Vec<Cell>>)| {
                engine::recompute(&definition, &source)
            },
        ),
        "growPivotDefinition" => run(
            request,
            |(definition, source): (model::Definition, Vec<Vec<Cell>>)| {
                grow::grow(&definition, &source)
            },
        ),
        "applyPivotSlicer" => run(
            request,
            |(definition, source, field, selected): (
                model::Definition,
                Vec<Vec<Cell>>,
                JsNum,
                Option<Vec<JsNum>>,
            )| {
                let selected = selected.map(|members| members.into_iter().map(|m| m.0).collect());
                grow::apply_slicer(&definition, &source, field.0, selected)
            },
        ),
        "buildPivotLayout" => run(
            request,
            |(grid, op, labels): (Vec<Vec<Cell>>, Value, Option<layout::Labels>)| {
                layout::build(&grid, &op, &labels.unwrap_or_default())
            },
        ),
        "pivotOutputArea" => run(request, |(anchor, size): (Value, Value)| {
            Ok(layout::output_area(&anchor, &size))
        }),
        "areasOverlap" => run(request, |(a, b): (Value, Value)| {
            Ok(json!(layout::areas_overlap(&a, &b)))
        }),
        "buildPivotChartData" => run(
            request,
            |(definition, sheet, bounds, values): (
                model::Definition,
                String,
                chart::Bounds,
                Vec<Vec<Cell>>,
            )| chart::build(&definition, &sheet, &bounds, &values),
        ),
        "monthKeyOf" => run(request, |(value,): (Cell,)| {
            Ok(opt_num(timeline::month_key_of(&value)))
        }),
        "monthKeyParts" => run(request, |(key,): (JsNum,)| {
            let (year, month) = timeline::month_key_parts(key.0);
            Ok(json!({ "year": num(year), "month": num(month) }))
        }),
        "timelineDomainOf" => run(
            request,
            |(shared, items): (Vec<Cell>, Vec<model::FieldItem>)| {
                Ok(timeline::domain_of(&shared, &items))
            },
        ),
        "timelineSelection" => run(request, |(domain, range): (Value, Value)| {
            timeline::selection(&domain, &range)
        }),
        _ => {
            json!({ "error": PivotError::Type(format!("no pivot function {function}")).to_json() })
        }
    };
    reply.to_string()
}

#[cfg(test)]
mod tests {
    use super::call;

    #[test]
    fn a_spelled_negative_zero_stays_negative() {
        let reply = call(
            "evaluatePivotFormula",
            r#"[["A",["A"],[{"$num":"-0"}]],[]]"#,
        );
        assert_eq!(reply, r#"{"ok":-0.0}"#);
    }

    #[test]
    fn non_finite_numbers_cross_spelled() {
        let reply = call("evaluatePivotFormula", r#"[["A/B",["A","B"],[1,0]],[]]"#);
        assert_eq!(reply, r#"{"ok":null}"#);
        let reply: serde_json::Value =
            serde_json::from_str(&call("monthKeyParts", r#"[[{"$num":"NaN"}],[]]"#)).unwrap();
        assert_eq!(reply["ok"]["year"]["$num"], "NaN");
        let reply = call("evaluatePivotFormula", r#"[["1e308*10",[],[]],[]]"#);
        assert_eq!(reply, r#"{"ok":{"$num":"Infinity"}}"#);
    }

    #[test]
    fn a_malformed_request_is_a_type_error() {
        let reply = call("recomputePivotData", "[1");
        assert!(reply.starts_with(r#"{"error":{"kind":"type""#), "{reply}");
        let reply = call("nothing", "[[],[]]");
        assert!(reply.contains("no pivot function nothing"), "{reply}");
    }
}
