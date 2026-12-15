//! `invoke` for `@seuoffice/epub-engine`: its exports by name (`epub.<name>`
//! on the wire), with the TypeScript arguments positionally. This is the
//! product's wire, beside the parity gate's `epubCall` (epub.rs), which
//! answers digests rather than values.
//!
//! - A string crosses as a JSON string. The loader writes a lone surrogate as
//!   U+FFFD, one unit for one, so UTF-16 offsets into a text still hold.
//! - A `Uint8Array` is a blob; one returned is a reply blob.
//! - An opened book stays in the engine as a handle ([`crate::epub_api_book`]);
//!   the binding's book object names it and releases it with `close()`.
//! - A chapter crosses to the host as its parsed document, written flat, and
//!   comes back as its source and block ids ([`crate::epub_api_chapter`]).
//! - An error is answered as `<Name>: <message>`, the class the TypeScript
//!   threw, which the binding rebuilds; a plain `Error` as its message alone.
//!
//! The steps the engine leaves to the host (parse5's HTML reading) go through
//! callback slot 0, which the binding fills with its host steps.

use serde_json::{Map, Value, json};

use crate::invoke::{Args, InvokeEnv};
use epub_engine::utf16::units;
use epub_engine::xml_positions_types::Thrown;

/// What a route answers: `None` is `undefined`.
pub type Out = Result<Option<Value>, String>;

/// What a JavaScript `throw` of `thrown` reads as on the wire.
pub fn thrown(error: Thrown) -> String {
    if error.name == "Error" {
        error.message
    } else {
        format!("{}: {}", error.name, error.message)
    }
}

pub fn type_error(message: impl std::fmt::Display) -> String {
    format!("TypeError: {message}")
}

pub fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

/// A string argument.
pub fn text(args: &[Value], index: usize) -> Result<&str, String> {
    arg(args, index)
        .as_str()
        .ok_or_else(|| type_error(format!("argument {index} is not a string")))
}

/// A string argument as UTF-16 units.
pub fn text_units(args: &[Value], index: usize) -> Result<Vec<u16>, String> {
    text(args, index).map(units)
}

/// An optional string argument: absent and `null` are `None`.
pub fn opt_text(args: &[Value], index: usize) -> Result<Option<&str>, String> {
    match arg(args, index) {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        _ => Err(type_error(format!("argument {index} is not a string"))),
    }
}

/// A number as the loader sends it: NaN and the infinities by their spelling.
pub fn number_of(value: &Value) -> Result<f64, String> {
    jscompat::js_f64(value).map_err(type_error)
}

pub fn number(args: &[Value], index: usize) -> Result<f64, String> {
    number_of(arg(args, index))
}

/// The field `key` of an object, a string.
pub fn field_text<'a>(object: &'a Value, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| type_error(format!("{key} is not a string")))
}

pub fn field_number(object: &Value, key: &str) -> Result<f64, String> {
    number_of(object.get(key).unwrap_or(&Value::Null))
}

pub fn field_bool(object: &Value, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn list<'a>(value: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| type_error(format!("{what} is not a list")))
}

pub fn strings(value: &Value, what: &str) -> Result<Vec<String>, String> {
    list(value, what)?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| type_error(format!("{what} holds a value that is not a string")))
        })
        .collect()
}

/// A number answer: an integer as one, NaN and the infinities as their spelling.
pub fn number_value(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_991.0 {
        if x == 0.0 {
            return Value::from(0);
        }
        return Value::from(x as i64);
    }
    serde_json::Number::from_f64(x).map_or_else(
        || json!({ "$num": jscompat::number_to_string(x) }),
        Value::Number,
    )
}

/// UTF-16 units as a string; a lone surrogate becomes U+FFFD, one unit for one.
pub fn units_value(text: &[u16]) -> Value {
    Value::String(String::from_utf16_lossy(text))
}

pub fn object(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in entries {
        map.insert(key.to_owned(), value);
    }
    Value::Object(map)
}

/// `'translate' | 'easy'`, absent as `'translate'`; anything else is what the TypeScript throws.
pub fn mode_of(value: &Value) -> Result<epub_engine::pdf_structure::TranslationMode, String> {
    use epub_engine::pdf_structure::TranslationMode;
    match value {
        Value::Null => Ok(TranslationMode::Translate),
        Value::String(mode) if mode == "translate" => Ok(TranslationMode::Translate),
        Value::String(mode) if mode == "easy" => Ok(TranslationMode::Easy),
        other => Err(type_error(format!(
            "epub translation: invalid mode {}",
            serde_json::to_string(other).unwrap_or_default()
        ))),
    }
}

pub fn invoke(env: &mut InvokeEnv<'_>, name: &str, args: Args<'_>) -> Out {
    let values = args.resolved()?;
    let args: &[Value] = &values;
    if let Some(out) = crate::epub_api_book::invoke(env, name, args) {
        return out;
    }
    if let Some(out) = crate::epub_api_chapter::invoke(name, args) {
        return out;
    }
    if let Some(out) = crate::epub_api_translate::invoke(name, args) {
        return out;
    }
    Err(format!("no function epub.{name}"))
}
