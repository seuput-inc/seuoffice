//! The functions of the crate by their TypeScript names, over JSON: what the
//! wasm binding (`crates/office-wasm`, `pptx.render.` rows), the parity gate
//! and the parity tests call. One entry point, so the three cannot drift.
//!
//! `args` are the positional arguments of the TypeScript function as the
//! binding encodes them (`@seuoffice/engine-wasm`): `undefined` is `null`, a
//! function is `{"$cb": "<slot>"}` answered through [`Host::ask`]. The answer
//! is the TypeScript return value as `JSON.stringify` writes it (`undefined`
//! is `null`).
//!
//! A host font provider crosses as an object of four callbacks, slots
//! `metricsOf`, `measure`, `displayFamily` and `substituted` (the last two
//! only where the provider implements them); a media resolver as slot
//! `media`. [`HostMetrics`] and [`host_media`] turn them back into the
//! crate's types.

use serde_json::{Value, json};

use crate::metrics::{FontMetrics, FontMetricsProvider, RunStyle};

/// The caller of a function: answers the callbacks of the request.
pub trait Host {
    /// Calls the callback of `slot` with `args` (a JSON array); `null` for `undefined`.
    fn ask(&self, slot: &str, args: Value) -> Value;
}

/// A host without callbacks.
pub struct NoHost;

impl Host for NoHost {
    fn ask(&self, _slot: &str, _args: Value) -> Value {
        Value::Null
    }
}

/// Whether `value` is a callback marker `{"$cb": slot}`.
pub fn is_callback(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_object)
        .is_some_and(|map| map.len() == 1 && map.contains_key("$cb"))
}

/// A font provider of the host, from the object the binding sent (see the
/// module documentation). `None` where the argument is no such object.
pub struct HostMetrics<'h> {
    host: &'h dyn Host,
    display_family: bool,
    substituted: bool,
}

impl<'h> HostMetrics<'h> {
    pub fn from_arg(host: &'h dyn Host, value: Option<&Value>) -> Option<Self> {
        let object = value?.as_object()?;
        if !is_callback(object.get("measure")) || !is_callback(object.get("metricsOf")) {
            return None;
        }
        Some(HostMetrics {
            host,
            display_family: is_callback(object.get("displayFamily")),
            substituted: is_callback(object.get("substituted")),
        })
    }
}

fn style_json(style: &RunStyle) -> Value {
    serde_json::to_value(style).unwrap_or(Value::Null)
}

impl FontMetricsProvider for HostMetrics<'_> {
    fn metrics(&self, style: &RunStyle) -> FontMetrics {
        let answer = self.host.ask("metricsOf", json!([style_json(style)]));
        jscompat::reading_leniently(|| serde_json::from_value(answer)).unwrap_or(FontMetrics {
            ascent: jscompat::JsNum(f64::NAN),
            descent: jscompat::JsNum(f64::NAN),
            line_height: jscompat::JsNum(f64::NAN),
            external_leading: None,
        })
    }

    fn measure(&self, text: &str, style: &RunStyle) -> f64 {
        match self.host.ask("measure", json!([text, style_json(style)])) {
            Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
            Value::String(s) => jscompat::to_number(&s),
            _ => f64::NAN,
        }
    }

    fn has_display_family(&self) -> bool {
        self.display_family
    }

    fn display_family(&self, style: &RunStyle, text: Option<&str>) -> Option<String> {
        if !self.display_family {
            return None;
        }
        let args = match text {
            Some(text) => json!([style_json(style), text]),
            None => json!([style_json(style)]),
        };
        match self.host.ask("displayFamily", args) {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    fn has_substituted(&self) -> bool {
        self.substituted
    }

    fn substituted(&self, style: &RunStyle) -> bool {
        self.substituted
            && match self.host.ask("substituted", json!([style_json(style)])) {
                Value::Bool(b) => b,
                Value::Null => false,
                Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
                Value::String(s) => !s.is_empty(),
                _ => true,
            }
    }
}

/// A media resolver of the host (`MediaResolver`), where the argument is a callback.
pub fn host_media<'h>(
    host: &'h dyn Host,
    value: Option<&Value>,
) -> Option<impl Fn(&str) -> Option<String> + 'h> {
    if !is_callback(value) {
        return None;
    }
    Some(
        move |media_ref: &str| match host.ask("media", json!([media_ref])) {
            Value::String(s) => Some(s),
            _ => None,
        },
    )
}

/// One group of functions: `None` where the name is not one of its own.
pub type Group = fn(&str, &[Value], &dyn Host) -> Option<Result<Value, String>>;

/// The groups, foundation first.
const GROUPS: &[Group] = &[
    crate::coords::wire,
    crate::fill::wire,
    crate::metrics::wire,
    crate::image_dpi::wire,
    crate::auto_num::wire,
    crate::pattern_fills::wire,
    crate::cell_bevel::wire,
    crate::preset_geometry::wire,
    crate::scene3d::wire,
    crate::text_layout::wire,
    crate::build_chart::wire,
    crate::build_slide::wire,
];

/// Bound decoded data before cloning any part of the model for layout.
pub(crate) fn charge(v: &Value, budget: &mut usize, depth: usize) -> Result<(), String> {
    if depth > 128 {
        return Err("render model too deeply nested".into());
    }
    let cost = 64usize.saturating_add(v.as_str().map_or(0, str::len));
    *budget = budget
        .checked_sub(cost)
        .ok_or("render model exceeds size limit")?;
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                *budget = budget
                    .checked_sub(k.len())
                    .ok_or("render keys exceed size limit")?;
                charge(v, budget, depth + 1)?
            }
        }
        Value::Array(a) => {
            for v in a {
                charge(v, budget, depth + 1)?
            }
        }
        _ => {}
    }
    Ok(())
}

/// The TypeScript function `name` of packages/pptx-render over `args`.
pub fn call(name: &str, args: &[Value], host: &dyn Host) -> Result<Value, String> {
    let mut budget = 96 * 1024 * 1024;
    for v in args {
        charge(v, &mut budget, 0)?
    }
    for group in GROUPS {
        if let Some(answer) = group(name, args, host) {
            return answer;
        }
    }
    Err(format!("no function pptx-render.{name}"))
}

/// Argument `i`, `null` past the end (an argument left out is `undefined`).
pub fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&Value::Null)
}

/// Argument `i` read as `T` the way the TypeScript reads what it is handed
/// (unknown keys skipped, see `jscompat::reading_leniently`).
pub fn read<T: serde::de::DeserializeOwned>(args: &[Value], i: usize) -> Result<T, String> {
    jscompat::reading_leniently(|| serde_json::from_value(arg(args, i).clone()))
        .map_err(|error| format!("TypeError: argument {i}: {error}"))
}

/// A value as the answer of a function (`JSON.stringify` keys and numbers).
pub fn answer(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_cover_siblings_keys_and_multibyte_text() {
        let data = json!([{"id": "é"}, null]);
        let bytes = 4 * 64 + 2 + 2;
        let mut exact = bytes;
        assert!(charge(&data, &mut exact, 0).is_ok());
        assert_eq!(exact, 0);
        assert!(charge(&data, &mut (bytes - 1), 0).is_err());
    }

    #[test]
    fn rejects_deep_models_before_dispatch() {
        let mut value = Value::Null;
        for _ in 0..129 {
            value = Value::Array(vec![value]);
        }
        assert_eq!(
            call("layoutText", &[value], &NoHost),
            Err("render model too deeply nested".into())
        );
    }
}
