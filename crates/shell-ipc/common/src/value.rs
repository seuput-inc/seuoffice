//! Shared [`IpcValue`] argument reading, construction, error helpers, and
//! JSON/serde conversions across all `shell-ipc/*` batches.

use std::path::Path;

use jscompat::{JsObject, JsonValue};
use serde::Serialize;
use shell_contract::{BytesKind, IpcError, IpcValue};

static UNDEFINED: IpcValue = IpcValue::Undefined;

/// Construct an [`IpcValue::Object`] from `"key" => value` pairs using [`IntoIpc`].
#[macro_export]
macro_rules! ipc_obj {
    ($($key:expr => $val:expr),* $(,)?) => {
        $crate::value::obj([$(($key, $crate::value::IntoIpc::into_ipc($val))),*])
    };
}

/// The arguments of one IPC call. A missing argument reads as `undefined`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args(pub Vec<IpcValue>);

impl Args {
    pub fn new(values: Vec<IpcValue>) -> Self {
        Args(values)
    }

    pub fn get(&self, index: usize) -> &IpcValue {
        self.0.get(index).unwrap_or(&UNDEFINED)
    }

    /// Moves one argument out, leaving `undefined`.
    pub fn take(&mut self, index: usize) -> IpcValue {
        match self.0.get_mut(index) {
            Some(value) => std::mem::replace(value, IpcValue::Undefined),
            None => IpcValue::Undefined,
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn str(&self, index: usize) -> Option<&str> {
        as_str(self.get(index))
    }

    pub fn num(&self, index: usize) -> Option<f64> {
        as_num(self.get(index))
    }

    pub fn bool(&self, index: usize) -> Option<bool> {
        as_bool(self.get(index))
    }

    pub fn bytes(&self, index: usize) -> Option<&[u8]> {
        as_bytes(self.get(index))
    }
}

/// The `index`th argument from a slice, or `undefined` if absent.
pub fn arg(args: &[IpcValue], index: usize) -> &IpcValue {
    args.get(index).unwrap_or(&UNDEFINED)
}

pub fn as_str(value: &IpcValue) -> Option<&str> {
    match value {
        IpcValue::String(text) => Some(text),
        _ => None,
    }
}

pub fn as_num(value: &IpcValue) -> Option<f64> {
    match value {
        IpcValue::Number(x) => Some(*x),
        _ => None,
    }
}

pub fn as_bool(value: &IpcValue) -> Option<bool> {
    match value {
        IpcValue::Bool(flag) => Some(*flag),
        _ => None,
    }
}

pub fn as_bytes(value: &IpcValue) -> Option<&[u8]> {
    match value {
        IpcValue::Bytes(_, bytes) => Some(bytes),
        _ => None,
    }
}

/// `value[key]` of a plain object (first match); `undefined` otherwise.
pub fn field<'a>(value: &'a IpcValue, key: &str) -> &'a IpcValue {
    match value {
        IpcValue::Object(entries) => entries
            .iter()
            .find(|(name, _)| name == key)
            .map_or(&UNDEFINED, |(_, value)| value),
        _ => &UNDEFINED,
    }
}

pub fn is_nullish(value: &IpcValue) -> bool {
    matches!(value, IpcValue::Undefined | IpcValue::Null)
}

/// `typeof v === 'object' && v !== null` (arrays, bytes, and dates included).
pub fn is_object(value: &IpcValue) -> bool {
    matches!(
        value,
        IpcValue::Object(_) | IpcValue::Array(_) | IpcValue::Bytes(..) | IpcValue::Date(_)
    )
}

/// `typeof v === 'object' && v !== null` for plain objects and arrays only.
pub fn is_plain_or_array(value: &IpcValue) -> bool {
    matches!(value, IpcValue::Object(_) | IpcValue::Array(_))
}

/// JavaScript truthiness (`!!value`).
pub fn truthy(value: &IpcValue) -> bool {
    match value {
        IpcValue::Undefined | IpcValue::Null => false,
        IpcValue::Bool(flag) => *flag,
        IpcValue::Number(x) => *x != 0.0 && !x.is_nan(),
        IpcValue::String(text) => !text.is_empty(),
        IpcValue::Bytes(..) | IpcValue::Date(_) | IpcValue::Array(_) | IpcValue::Object(_) => true,
    }
}

/// A value a handler sends back over IPC.
pub trait IntoIpc {
    fn into_ipc(self) -> IpcValue;
}

impl IntoIpc for IpcValue {
    fn into_ipc(self) -> IpcValue {
        self
    }
}

impl IntoIpc for &str {
    fn into_ipc(self) -> IpcValue {
        IpcValue::String(self.to_owned())
    }
}

impl IntoIpc for String {
    fn into_ipc(self) -> IpcValue {
        IpcValue::String(self)
    }
}

impl IntoIpc for &Path {
    fn into_ipc(self) -> IpcValue {
        IpcValue::String(self.to_string_lossy().into_owned())
    }
}

impl IntoIpc for f64 {
    fn into_ipc(self) -> IpcValue {
        IpcValue::Number(self)
    }
}

impl IntoIpc for bool {
    fn into_ipc(self) -> IpcValue {
        IpcValue::Bool(self)
    }
}

impl<T: IntoIpc> IntoIpc for Option<T> {
    fn into_ipc(self) -> IpcValue {
        self.map_or(IpcValue::Null, IntoIpc::into_ipc)
    }
}

impl<T: IntoIpc> IntoIpc for Vec<T> {
    fn into_ipc(self) -> IpcValue {
        IpcValue::Array(self.into_iter().map(IntoIpc::into_ipc).collect())
    }
}

/// An object literal, keys in the order written.
pub fn obj<const N: usize>(entries: [(&str, IpcValue); N]) -> IpcValue {
    IpcValue::Object(entries.map(|(k, v)| (k.to_owned(), v)).into())
}

pub fn string(text: impl Into<String>) -> IpcValue {
    IpcValue::String(text.into())
}

pub fn strings<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> IpcValue {
    IpcValue::Array(
        items
            .into_iter()
            .map(|s| IpcValue::String(s.as_ref().to_owned()))
            .collect(),
    )
}

pub fn num(x: f64) -> IpcValue {
    IpcValue::Number(x)
}

/// A main-side `Buffer` or `Uint8Array`.
pub fn buffer(bytes: Vec<u8>) -> IpcValue {
    IpcValue::Bytes(BytesKind::Uint8Array, bytes)
}

pub fn or_null(value: Option<IpcValue>) -> IpcValue {
    value.unwrap_or(IpcValue::Null)
}

/// `throw new Error(message)`.
pub fn thrown(message: impl Into<String>) -> IpcError {
    named_error("Error", message)
}

/// `throw new TypeError(message)` and the like.
pub fn named_error(name: &str, message: impl Into<String>) -> IpcError {
    IpcError {
        name: Some(name.to_owned()),
        message: message.into(),
    }
}

/// D1 `to_json`: top-level `Undefined` becomes `Null`, object `Undefined` members
/// are omitted, and `Bytes`/`Date` return `None`.
pub fn to_json_d1(value: &IpcValue) -> Option<JsonValue> {
    Some(match value {
        IpcValue::Undefined | IpcValue::Null => JsonValue::Null,
        IpcValue::Bool(flag) => JsonValue::Bool(*flag),
        IpcValue::Number(x) => JsonValue::Number(*x),
        IpcValue::String(text) => JsonValue::String(text.clone()),
        IpcValue::Bytes(..) | IpcValue::Date(_) => return None,
        IpcValue::Array(items) => {
            JsonValue::Array(items.iter().map(to_json_d1).collect::<Option<Vec<_>>>()?)
        }
        IpcValue::Object(entries) => {
            let mut object = JsObject::new();
            for (key, item) in entries {
                if !matches!(item, IpcValue::Undefined) {
                    object.set(key.clone(), to_json_d1(item)?);
                }
            }
            JsonValue::Object(object)
        }
    })
}

/// Strict `to_json` (batch A): `Undefined`/`Bytes`/`Date` return `None` at the top,
/// are dropped in objects, and become `Null` in arrays.
pub fn to_json_strict(value: &IpcValue) -> Option<JsonValue> {
    Some(match value {
        IpcValue::Undefined | IpcValue::Bytes(..) | IpcValue::Date(_) => return None,
        IpcValue::Null => JsonValue::Null,
        IpcValue::Bool(b) => JsonValue::Bool(*b),
        IpcValue::Number(n) => JsonValue::Number(*n),
        IpcValue::String(s) => JsonValue::String(s.clone()),
        IpcValue::Array(items) => JsonValue::Array(
            items
                .iter()
                .map(|item| to_json_strict(item).unwrap_or(JsonValue::Null))
                .collect(),
        ),
        IpcValue::Object(entries) => JsonValue::Object(
            entries
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), to_json_strict(v)?)))
                .collect::<JsObject<JsonValue>>(),
        ),
    })
}

/// Lossy `to_json` (batch M): `Undefined` returns `None`, while `Bytes`/`Date`/non-finite
/// numbers become `Null`.
pub fn to_json_lossy(value: &IpcValue) -> Option<JsonValue> {
    Some(match value {
        IpcValue::Undefined => return None,
        IpcValue::Null | IpcValue::Bytes(..) | IpcValue::Date(_) => JsonValue::Null,
        IpcValue::Bool(b) => JsonValue::Bool(*b),
        IpcValue::Number(n) if n.is_finite() => JsonValue::Number(*n),
        IpcValue::Number(_) => JsonValue::Null,
        IpcValue::String(s) => JsonValue::String(s.clone()),
        IpcValue::Array(items) => JsonValue::Array(
            items
                .iter()
                .map(|item| to_json_lossy(item).unwrap_or(JsonValue::Null))
                .collect(),
        ),
        IpcValue::Object(entries) => {
            let mut object = JsObject::new();
            for (key, item) in entries {
                if let Some(item) = to_json_lossy(item) {
                    object.set(key.clone(), item);
                }
            }
            JsonValue::Object(object)
        }
    })
}

/// Lossy `to_serde` (batch M): `Undefined` returns `None`, `Bytes`/`Date`/non-finite become `Null`.
pub fn to_serde_lossy(value: &IpcValue) -> Option<serde_json::Value> {
    use serde_json::Value;
    Some(match value {
        IpcValue::Undefined => return None,
        IpcValue::Null | IpcValue::Bytes(..) | IpcValue::Date(_) => Value::Null,
        IpcValue::Bool(b) => Value::Bool(*b),
        IpcValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        IpcValue::String(s) => Value::String(s.clone()),
        IpcValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| to_serde_lossy(item).unwrap_or(Value::Null))
                .collect(),
        ),
        IpcValue::Object(entries) => Value::Object(
            entries
                .iter()
                .filter_map(|(k, v)| to_serde_lossy(v).map(|v| (k.clone(), v)))
                .collect(),
        ),
    })
}

fn number_json(n: f64) -> serde_json::Value {
    if !n.is_finite() {
        return serde_json::Value::Null;
    }
    if n == n.trunc() && n.abs() < 9_007_199_254_740_992.0 {
        return serde_json::Value::from(n as i64);
    }
    serde_json::Number::from_f64(n).map_or(serde_json::Value::Null, serde_json::Value::Number)
}

/// `JSON.stringify`-compatible conversion to `serde_json::Value` (batch D2).
pub fn to_serde_js(v: &IpcValue) -> Option<serde_json::Value> {
    use serde_json::Value;
    Some(match v {
        IpcValue::Undefined => return None,
        IpcValue::Null => Value::Null,
        IpcValue::Bool(b) => Value::Bool(*b),
        IpcValue::Number(n) => number_json(*n),
        IpcValue::String(s) => Value::String(s.clone()),
        IpcValue::Bytes(BytesKind::ArrayBuffer, _) => Value::Object(Default::default()),
        IpcValue::Bytes(BytesKind::Uint8Array, b) => Value::Object(
            b.iter()
                .enumerate()
                .map(|(i, byte)| (i.to_string(), Value::from(*byte)))
                .collect(),
        ),
        IpcValue::Date(ms) => match jscompat::to_iso_string(*ms) {
            Some(iso) => Value::String(iso),
            None => Value::Null,
        },
        IpcValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| to_serde_js(item).unwrap_or(Value::Null))
                .collect(),
        ),
        IpcValue::Object(entries) => Value::Object(
            entries
                .iter()
                .filter_map(|(k, v)| to_serde_js(v).map(|v| (k.clone(), v)))
                .collect(),
        ),
    })
}

/// `JSON.stringify(value)` as `jscompat::JsonValue` (batch D2).
pub fn to_js_json(v: &IpcValue) -> Option<JsonValue> {
    fn conv(v: &serde_json::Value) -> JsonValue {
        match v {
            serde_json::Value::Null => JsonValue::Null,
            serde_json::Value::Bool(b) => JsonValue::Bool(*b),
            serde_json::Value::Number(n) => JsonValue::Number(n.as_f64().unwrap_or(f64::NAN)),
            serde_json::Value::String(s) => JsonValue::String(s.clone()),
            serde_json::Value::Array(items) => JsonValue::Array(items.iter().map(conv).collect()),
            serde_json::Value::Object(map) => {
                JsonValue::Object(map.iter().map(|(k, v)| (k.clone(), conv(v))).collect())
            }
        }
    }
    to_serde_js(v).as_ref().map(conv)
}

/// JavaScript typeof/entries shape for batch U.
pub fn to_js_typeof(value: &IpcValue) -> JsonValue {
    match value {
        IpcValue::Undefined | IpcValue::Null => JsonValue::Null,
        IpcValue::Bool(b) => JsonValue::Bool(*b),
        IpcValue::Number(n) => JsonValue::Number(*n),
        IpcValue::String(s) => JsonValue::String(s.clone()),
        IpcValue::Bytes(BytesKind::Uint8Array, bytes) => {
            let mut object = JsObject::new();
            for (i, byte) in bytes.iter().enumerate() {
                object.set(i.to_string(), JsonValue::Number(f64::from(*byte)));
            }
            JsonValue::Object(object)
        }
        IpcValue::Bytes(BytesKind::ArrayBuffer, _) | IpcValue::Date(_) => {
            JsonValue::Object(JsObject::new())
        }
        IpcValue::Array(items) => JsonValue::Array(items.iter().map(to_js_typeof).collect()),
        IpcValue::Object(entries) => {
            let mut object = JsObject::new();
            for (k, v) in entries {
                object.set(k.clone(), to_js_typeof(v));
            }
            JsonValue::Object(object)
        }
    }
}

/// Convert a `jscompat::JsonValue` into an [`IpcValue`].
pub fn from_json(value: &JsonValue) -> IpcValue {
    match value {
        JsonValue::Null => IpcValue::Null,
        JsonValue::Bool(flag) => IpcValue::Bool(*flag),
        JsonValue::Number(x) => IpcValue::Number(*x),
        JsonValue::String(text) => IpcValue::String(text.clone()),
        JsonValue::Array(items) => IpcValue::Array(items.iter().map(from_json).collect()),
        JsonValue::Object(object) => IpcValue::Object(
            object
                .entries()
                .into_iter()
                .map(|(key, item)| (key.to_owned(), from_json(item)))
                .collect(),
        ),
    }
}

/// Convert a `serde_json::Value` into an [`IpcValue`].
pub fn from_serde(value: &serde_json::Value) -> IpcValue {
    use serde_json::Value;
    match value {
        Value::Null => IpcValue::Null,
        Value::Bool(b) => IpcValue::Bool(*b),
        Value::Number(n) => IpcValue::Number(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => IpcValue::String(s.clone()),
        Value::Array(items) => IpcValue::Array(items.iter().map(from_serde).collect()),
        Value::Object(map) => IpcValue::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), from_serde(v)))
                .collect(),
        ),
    }
}

/// Serialize a `serde::Serialize` value into an [`IpcValue`].
pub fn to_ipc_serialized(value: &impl Serialize) -> IpcValue {
    from_serde(&serde_json::to_value(value).expect("main-core values serialize"))
}
