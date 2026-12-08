//! Shared macros, JSON helpers, and small utilities used across `main-core`.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::LazyLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use jscompat::{JsObject, JsonValue, trim};
use serde_json::{Map as SerdeMap, Value as SerdeValue};
use sha2::{Digest, Sha256};

/// Convert a Rust value into a [`JsonValue`] for [`jobj!`].
pub(crate) trait IntoJsonValue {
    fn into_json(self) -> JsonValue;
}

impl IntoJsonValue for JsonValue {
    fn into_json(self) -> JsonValue {
        self
    }
}

impl IntoJsonValue for &JsonValue {
    fn into_json(self) -> JsonValue {
        self.clone()
    }
}

impl IntoJsonValue for String {
    fn into_json(self) -> JsonValue {
        JsonValue::String(self)
    }
}

impl IntoJsonValue for &str {
    fn into_json(self) -> JsonValue {
        JsonValue::String(self.to_owned())
    }
}

impl IntoJsonValue for &String {
    fn into_json(self) -> JsonValue {
        JsonValue::String(self.clone())
    }
}

impl IntoJsonValue for &&String {
    fn into_json(self) -> JsonValue {
        JsonValue::String((*self).clone())
    }
}

impl IntoJsonValue for &JsObject<JsonValue> {
    fn into_json(self) -> JsonValue {
        JsonValue::Object(self.clone())
    }
}

impl IntoJsonValue for &Vec<String> {
    fn into_json(self) -> JsonValue {
        JsonValue::Array(self.iter().cloned().map(JsonValue::String).collect())
    }
}

impl IntoJsonValue for Cow<'_, str> {
    fn into_json(self) -> JsonValue {
        JsonValue::String(self.into_owned())
    }
}

impl IntoJsonValue for bool {
    fn into_json(self) -> JsonValue {
        JsonValue::Bool(self)
    }
}
impl IntoJsonValue for &bool {
    fn into_json(self) -> JsonValue {
        JsonValue::Bool(*self)
    }
}
impl IntoJsonValue for &&str {
    fn into_json(self) -> JsonValue {
        JsonValue::String((*self).to_owned())
    }
}
impl IntoJsonValue for f64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(self)
    }
}
impl IntoJsonValue for &f64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(*self)
    }
}
impl IntoJsonValue for i64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(self as f64)
    }
}
impl IntoJsonValue for &i64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(*self as f64)
    }
}
impl IntoJsonValue for u64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(self as f64)
    }
}
impl IntoJsonValue for &u64 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(*self as f64)
    }
}
impl IntoJsonValue for usize {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(self as f64)
    }
}
impl IntoJsonValue for &usize {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(*self as f64)
    }
}
impl IntoJsonValue for i32 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(f64::from(self))
    }
}
impl IntoJsonValue for &i32 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(f64::from(*self))
    }
}
impl IntoJsonValue for u32 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(f64::from(self))
    }
}
impl IntoJsonValue for &u32 {
    fn into_json(self) -> JsonValue {
        JsonValue::Number(f64::from(*self))
    }
}

impl IntoJsonValue for JsObject<JsonValue> {
    fn into_json(self) -> JsonValue {
        JsonValue::Object(self)
    }
}

impl IntoJsonValue for Vec<JsonValue> {
    fn into_json(self) -> JsonValue {
        JsonValue::Array(self)
    }
}

impl IntoJsonValue for Vec<String> {
    fn into_json(self) -> JsonValue {
        JsonValue::Array(self.into_iter().map(JsonValue::String).collect())
    }
}

impl IntoJsonValue for &[String] {
    fn into_json(self) -> JsonValue {
        JsonValue::Array(self.iter().cloned().map(JsonValue::String).collect())
    }
}

impl IntoJsonValue for &[&str] {
    fn into_json(self) -> JsonValue {
        JsonValue::Array(
            self.iter()
                .map(|s| JsonValue::String((*s).to_owned()))
                .collect(),
        )
    }
}

impl<T: IntoJsonValue> IntoJsonValue for Option<T> {
    fn into_json(self) -> JsonValue {
        match self {
            Some(v) => v.into_json(),
            None => JsonValue::Null,
        }
    }
}

/// Convert a Rust value into a [`serde_json::Value`] for [`sobj!`].
pub(crate) trait IntoSerdeValue {
    fn into_serde(self) -> SerdeValue;
}

impl IntoSerdeValue for SerdeValue {
    fn into_serde(self) -> SerdeValue {
        self
    }
}

impl IntoSerdeValue for &SerdeValue {
    fn into_serde(self) -> SerdeValue {
        self.clone()
    }
}

impl IntoSerdeValue for String {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::String(self)
    }
}

impl IntoSerdeValue for &str {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::String(self.to_owned())
    }
}

impl IntoSerdeValue for &String {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::String(self.clone())
    }
}

impl IntoSerdeValue for &&String {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::String((*self).clone())
    }
}

impl IntoSerdeValue for bool {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Bool(self)
    }
}
impl IntoSerdeValue for &bool {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Bool(*self)
    }
}
impl IntoSerdeValue for &&str {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::String((*self).to_owned())
    }
}
impl IntoSerdeValue for f64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &f64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}
impl IntoSerdeValue for i64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &i64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}
impl IntoSerdeValue for u64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &u64 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}
impl IntoSerdeValue for usize {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &usize {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}
impl IntoSerdeValue for i32 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &i32 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}
impl IntoSerdeValue for u32 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(self)
    }
}
impl IntoSerdeValue for &u32 {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::from(*self)
    }
}

impl IntoSerdeValue for SerdeMap<String, SerdeValue> {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Object(self)
    }
}

impl IntoSerdeValue for Vec<SerdeValue> {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Array(self)
    }
}

impl IntoSerdeValue for Vec<String> {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Array(self.into_iter().map(SerdeValue::String).collect())
    }
}

impl IntoSerdeValue for &[String] {
    fn into_serde(self) -> SerdeValue {
        SerdeValue::Array(self.iter().cloned().map(SerdeValue::String).collect())
    }
}

impl<T: IntoSerdeValue> IntoSerdeValue for Option<T> {
    fn into_serde(self) -> SerdeValue {
        match self {
            Some(v) => v.into_serde(),
            None => SerdeValue::Null,
        }
    }
}

/// Ergonomic read helpers on [`jscompat::JsonValue`].
#[allow(dead_code)]
pub(crate) trait JsonExt {
    fn as_obj(&self) -> Option<&JsObject<JsonValue>>;
    fn as_arr(&self) -> Option<&[JsonValue]>;
    fn as_str_val(&self) -> Option<&str>;
    fn as_f64_val(&self) -> Option<f64>;
    fn as_bool_val(&self) -> Option<bool>;
    fn field(&self, key: &str) -> Option<&JsonValue>;
    fn str_field(&self, key: &str) -> Option<&str>;
    fn str_trim(&self, key: &str) -> String;
    fn f64_field(&self, key: &str) -> Option<f64>;
    fn finite_f64(&self, key: &str) -> Option<f64>;
    fn bool_field(&self, key: &str) -> Option<bool>;
    fn is_true_field(&self, key: &str) -> bool;
    fn arr_field(&self, key: &str) -> Option<&[JsonValue]>;
    fn obj_field(&self, key: &str) -> Option<&JsObject<JsonValue>>;
}

impl JsonExt for JsonValue {
    fn as_obj(&self) -> Option<&JsObject<JsonValue>> {
        match self {
            JsonValue::Object(o) => Some(o),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }
    fn as_str_val(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }
    fn as_f64_val(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) => Some(*n),
            _ => None,
        }
    }
    fn as_bool_val(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn field(&self, key: &str) -> Option<&JsonValue> {
        self.as_obj().and_then(|o| o.get(key))
    }
    fn str_field(&self, key: &str) -> Option<&str> {
        self.field(key).and_then(JsonExt::as_str_val)
    }
    fn str_trim(&self, key: &str) -> String {
        self.str_field(key)
            .map(|s| trim(s).to_owned())
            .unwrap_or_default()
    }
    fn f64_field(&self, key: &str) -> Option<f64> {
        self.field(key).and_then(JsonExt::as_f64_val)
    }
    fn finite_f64(&self, key: &str) -> Option<f64> {
        self.f64_field(key).filter(|x| x.is_finite())
    }
    fn bool_field(&self, key: &str) -> Option<bool> {
        self.field(key).and_then(JsonExt::as_bool_val)
    }
    fn is_true_field(&self, key: &str) -> bool {
        self.bool_field(key) == Some(true)
    }
    fn arr_field(&self, key: &str) -> Option<&[JsonValue]> {
        self.field(key).and_then(JsonExt::as_arr)
    }
    fn obj_field(&self, key: &str) -> Option<&JsObject<JsonValue>> {
        self.field(key).and_then(JsonExt::as_obj)
    }
}

impl JsonExt for JsObject<JsonValue> {
    fn as_obj(&self) -> Option<&JsObject<JsonValue>> {
        Some(self)
    }
    fn as_arr(&self) -> Option<&[JsonValue]> {
        None
    }
    fn as_str_val(&self) -> Option<&str> {
        None
    }
    fn as_f64_val(&self) -> Option<f64> {
        None
    }
    fn as_bool_val(&self) -> Option<bool> {
        None
    }
    fn field(&self, key: &str) -> Option<&JsonValue> {
        self.get(key)
    }
    fn str_field(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(JsonExt::as_str_val)
    }
    fn str_trim(&self, key: &str) -> String {
        self.str_field(key)
            .map(|s| trim(s).to_owned())
            .unwrap_or_default()
    }
    fn f64_field(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(JsonExt::as_f64_val)
    }
    fn finite_f64(&self, key: &str) -> Option<f64> {
        self.f64_field(key).filter(|x| x.is_finite())
    }
    fn bool_field(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(JsonExt::as_bool_val)
    }
    fn is_true_field(&self, key: &str) -> bool {
        self.bool_field(key) == Some(true)
    }
    fn arr_field(&self, key: &str) -> Option<&[JsonValue]> {
        self.get(key).and_then(JsonExt::as_arr)
    }
    fn obj_field(&self, key: &str) -> Option<&JsObject<JsonValue>> {
        self.get(key).and_then(JsonExt::as_obj)
    }
}

/// Ergonomic read helpers on [`serde_json::Value`].
#[allow(dead_code)]
pub(crate) trait SerdeExt {
    fn str_field(&self, key: &str) -> Option<&str>;
    fn f64_field(&self, key: &str) -> Option<f64>;
    fn bool_field(&self, key: &str) -> Option<bool>;
    fn arr_field(&self, key: &str) -> Option<&[SerdeValue]>;
    fn obj_field(&self, key: &str) -> Option<&SerdeMap<String, SerdeValue>>;
}

impl SerdeExt for SerdeValue {
    fn str_field(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(SerdeValue::as_str)
    }
    fn f64_field(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(SerdeValue::as_f64)
    }
    fn bool_field(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(SerdeValue::as_bool)
    }
    fn arr_field(&self, key: &str) -> Option<&[SerdeValue]> {
        self.get(key)
            .and_then(SerdeValue::as_array)
            .map(Vec::as_slice)
    }
    fn obj_field(&self, key: &str) -> Option<&SerdeMap<String, SerdeValue>> {
        self.get(key).and_then(SerdeValue::as_object)
    }
}

impl SerdeExt for SerdeMap<String, SerdeValue> {
    fn str_field(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(SerdeValue::as_str)
    }
    fn f64_field(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(SerdeValue::as_f64)
    }
    fn bool_field(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(SerdeValue::as_bool)
    }
    fn arr_field(&self, key: &str) -> Option<&[SerdeValue]> {
        self.get(key)
            .and_then(SerdeValue::as_array)
            .map(Vec::as_slice)
    }
    fn obj_field(&self, key: &str) -> Option<&SerdeMap<String, SerdeValue>> {
        self.get(key).and_then(SerdeValue::as_object)
    }
}

/// Hex-encoded SHA-256 digest of bytes.
#[allow(dead_code)]
pub(crate) fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Hex-encoded SHA-256 digest of a UTF-8 string.
#[allow(dead_code)]
pub(crate) fn sha256_hex(input: &str) -> String {
    sha256_hex_bytes(input.as_bytes())
}

/// Root-locale Unicode collation (`String.prototype.localeCompare` with root collator).
static ROOT_COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    Collator::try_new(CollatorPreferences::default(), CollatorOptions::default())
        .expect("root collator is built in")
});

#[allow(dead_code)]
pub(crate) fn locale_compare(a: &str, b: &str) -> Ordering {
    ROOT_COLLATOR.compare(a, b)
}

/// Build a [`jscompat::JsonValue::Object`] (or `JsObject` with `#obj`),
/// preserving key insertion order. Supports required fields (`"k" => v`),
/// optional fields (`?"k" => opt`), conditional fields (`if cond => "k" => v`),
/// and object spread (`..obj`).
#[macro_export]
#[doc(hidden)]
macro_rules! __jobj_fill {
    ($out:ident,) => {};
    ($out:ident) => {};
    ($out:ident, ..$base:expr $(, $($rest:tt)*)?) => {
        for (k, v) in ($base).entries() {
            $out.set(k, v.clone());
        }
        $($crate::__jobj_fill!($out, $($rest)*);)?
    };
    ($out:ident, if $cond:expr => $key:expr => $val:expr $(, $($rest:tt)*)?) => {
        if $cond {
            $out.set($key, $crate::common::IntoJsonValue::into_json($val));
        }
        $($crate::__jobj_fill!($out, $($rest)*);)?
    };
    ($out:ident, ?$key:expr => $val:expr $(, $($rest:tt)*)?) => {
        if let Some(v) = $val {
            $out.set($key, $crate::common::IntoJsonValue::into_json(v));
        }
        $($crate::__jobj_fill!($out, $($rest)*);)?
    };
    ($out:ident, $key:expr => $val:expr $(, $($rest:tt)*)?) => {
        $out.set($key, $crate::common::IntoJsonValue::into_json($val));
        $($crate::__jobj_fill!($out, $($rest)*);)?
    };
}

macro_rules! jobj {
    (#obj $($body:tt)*) => {{
        let mut _out = ::jscompat::JsObject::<::jscompat::JsonValue>::new();
        $crate::__jobj_fill!(_out, $($body)*);
        _out
    }};
    ($($body:tt)*) => {
        ::jscompat::JsonValue::Object(jobj!(#obj $($body)*))
    };
}

/// Append entries into an existing [`jscompat::JsObject<JsonValue>`].
macro_rules! jset {
    ($out:expr, $($body:tt)*) => {{
        let _target: &mut ::jscompat::JsObject<::jscompat::JsonValue> = &mut ($out);
        $crate::__jobj_fill!(_target, $($body)*);
    }};
}

/// Build a [`serde_json::Value::Object`] (or `Map` with `#map`), preserving
/// insertion order. Supports required (`"k" => v`), optional (`?"k" => opt`),
/// and conditional (`if cond => "k" => v`) entries.
#[macro_export]
#[doc(hidden)]
macro_rules! __sobj_fill {
    ($out:ident,) => {};
    ($out:ident) => {};
    ($out:ident, if $cond:expr => $key:expr => $val:expr $(, $($rest:tt)*)?) => {
        if $cond {
            $out.insert(::std::string::String::from($key), $crate::common::IntoSerdeValue::into_serde($val));
        }
        $($crate::__sobj_fill!($out, $($rest)*);)?
    };
    ($out:ident, ?$key:expr => $val:expr $(, $($rest:tt)*)?) => {
        if let Some(v) = $val {
            $out.insert(::std::string::String::from($key), $crate::common::IntoSerdeValue::into_serde(v));
        }
        $($crate::__sobj_fill!($out, $($rest)*);)?
    };
    ($out:ident, $key:expr => $val:expr $(, $($rest:tt)*)?) => {
        $out.insert(::std::string::String::from($key), $crate::common::IntoSerdeValue::into_serde($val));
        $($crate::__sobj_fill!($out, $($rest)*);)?
    };
}

macro_rules! sobj {
    (#map $($body:tt)*) => {{
        let mut _out = ::serde_json::Map::<::std::string::String, ::serde_json::Value>::new();
        $crate::__sobj_fill!(_out, $($body)*);
        _out
    }};
    ($($body:tt)*) => {
        ::serde_json::Value::Object(sobj!(#map $($body)*))
    };
}

/// Append entries into an existing [`serde_json::Map<String, serde_json::Value>`].
macro_rules! sset {
    ($out:expr, $($body:tt)*) => {{
        let _target: &mut ::serde_json::Map<::std::string::String, ::serde_json::Value> = &mut ($out);
        $crate::__sobj_fill!(_target, $($body)*);
    }};
}

/// Implement string wire-mapping (`as_str` and/or `parse`) on a fieldless enum.
macro_rules! impl_str_enum {
    (as_str $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
        }
    };
    (ref_as_str $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
        }
    };
    (parse $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($lit => Some(Self::$var),)*
                    _ => None,
                }
            }
        }
    };
    (both $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($lit => Some(Self::$var),)*
                    _ => None,
                }
            }
        }
    };
    (ref_both $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($lit => Some(Self::$var),)*
                    _ => None,
                }
            }
        }
    };
    (crate_as_str $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            pub(crate) fn as_str(self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
        }
    };
    (priv_as_str $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            fn as_str(self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
        }
    };
    (priv_parse $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            fn parse(text: &str) -> Option<Self> {
                match text {
                    $($lit => Some(Self::$var),)*
                    _ => None,
                }
            }
        }
    };
    (priv_both $ty:ident { $($var:ident => $lit:literal),* $(,)? }) => {
        impl $ty {
            fn as_str(self) -> &'static str {
                match self {
                    $(Self::$var => $lit,)*
                }
            }
            fn parse(text: &str) -> Option<Self> {
                match text {
                    $($lit => Some(Self::$var),)*
                    _ => None,
                }
            }
        }
    };
}

/// Define a fieldless enum with `Debug, Clone, Copy, PartialEq, Eq` and wire string helpers.
macro_rules! str_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $ty:ident ($mode:ident) {
            $(
                $(#[$vmeta:meta])*
                $var:ident => $lit:literal
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $vis enum $ty {
            $(
                $(#[$vmeta])*
                $var,
            )*
        }
        impl_str_enum!($mode $ty { $($var => $lit),* });
    };
}

/// Build an [`crate::packages::i18n::I18n`] from `(key, en, ko)` triples.
#[allow(dead_code)]
pub(crate) fn i18n_from_triples(entries: &[(&str, &str, &str)]) -> crate::packages::i18n::I18n {
    let mut en = JsObject::new();
    let mut ko = JsObject::new();
    for (key, en_text, ko_text) in entries {
        en.set(*key, (*en_text).to_owned());
        ko.set(*key, (*ko_text).to_owned());
    }
    crate::packages::i18n::create_i18n(en, ko)
}

/// Build an MCP SDK [`crate::packages::mcp_sdk::types::schema::Shape`] or object schema.
#[allow(unused_macros)]
macro_rules! mcp_shape {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::packages::mcp_sdk::types::schema::shape(vec![$(($k, $v)),*])
    };
}

#[allow(unused_macros)]
macro_rules! mcp_obj {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::packages::mcp_sdk::types::schema::object(mcp_shape!($($k => $v),*))
    };
}

#[allow(unused_macros)]
macro_rules! mcp_loose {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::packages::mcp_sdk::types::schema::loose_object(mcp_shape!($($k => $v),*))
    };
}

/// Build a [`crate::packages::zod::ZodShape`] from `"key" => schema` pairs.
#[allow(unused_macros)]
macro_rules! zshape {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::packages::zod::z::shape(vec![$(($k, $v)),*])
    };
}

/// Define a [`crate::shell::mcp::mcp_server::McpToolDefinition`] compactly.
#[allow(unused_macros)]
macro_rules! mcp_tool {
    ($name:expr, $desc:expr, [$($k:expr => $v:expr),* $(,)?], $handler:expr $(,)?) => {
        $crate::shell::mcp::mcp_server::McpToolDefinition {
            name: $name.to_owned(),
            description: $desc.to_owned(),
            input_schema: Some($crate::packages::zod::z::shape(vec![$(($k, $v)),*])),
            handler: ::std::boxed::Box::new($handler),
        }
    };
    ($name:expr, $desc:expr, None, $handler:expr $(,)?) => {
        $crate::shell::mcp::mcp_server::McpToolDefinition {
            name: $name.to_owned(),
            description: $desc.to_owned(),
            input_schema: None,
            handler: ::std::boxed::Box::new($handler),
        }
    };
}

/// Define plain DTO structs compactly while preserving all derives, attributes,
/// visibility, and field types identically.
#[allow(unused_macros)]
macro_rules! dtos {
    (
        #[derive($($drv:path),* $(,)?)]
        $(
            $(#[$meta:meta])*
            $vis:vis struct $name:ident {
                $($(#[$fmeta:meta])* $fvis:vis $fname:ident : $fty:ty),* $(,)?
            }
        )*
    ) => {
        $(
            $(#[$meta])*
            #[derive($($drv),*)]
            $vis struct $name {
                $($(#[$fmeta])* $fvis $fname: $fty,)*
            }
        )*
    };
}

/// Define plain DTO struct(s) compactly while preserving all derives, attributes,
/// generics, visibility, and field types identically.
#[allow(unused_macros)]
macro_rules! dto {
    ($($item:item)*) => { $($item)* };
}

/// Define plain enum(s) compactly while preserving all derives, attributes,
/// generics, visibility, and variant payloads identically.
#[allow(unused_macros)]
macro_rules! plain_enum {
    ($($item:item)*) => { $($item)* };
}

/// Define tuple newtype IDs (`#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct Id(pub T);`).
#[allow(unused_macros)]
macro_rules! newtype_ids {
    ($($(#[$meta:meta])* $vis:vis struct $name:ident ($fvis:vis $inner:ty);)*) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
            $vis struct $name($fvis $inner);
        )*
    };
}

/// Implement [`std::fmt::Display`] for a type with a concise format expression.
#[allow(unused_macros)]
macro_rules! impl_display {
    ($ty:ty : |$s:ident, $f:ident| $body:expr) => {
        impl ::std::fmt::Display for $ty {
            fn fmt(&self, $f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                #[allow(unused_variables)]
                let $s = self;
                $body
            }
        }
    };
}

/// Implement trivial `From<Source> for Target` conversions in one line.
#[allow(unused_macros)]
macro_rules! impl_from_err {
    ($($src:ty => $dst:ty : |$e:pat_param| $body:expr);* $(;)?) => {
        $(
            impl From<$src> for $dst {
                fn from($e: $src) -> Self {
                    $body
                }
            }
        )*
    };
}

/// Generate a distinct editor AI-attachments facade backed by
/// [`crate::diagram::ai_attachments`], giving the module its own
/// `AttachmentsHost` trait so a host type can implement several editors' traits.
macro_rules! ai_attachments_facade {
    (@title) => {
        impl AiAttachments {
            pub fn set_provisional_title_hook(&mut self, set: bool) {
                self.0.set_provisional_title_hook(set);
            }
        }
        pub fn provisional_title(
            state: &AiAttachments,
            has_file: &mut dyn FnMut() -> bool,
            title: Option<&::jscompat::JsonValue>,
        ) -> Option<String> {
            $crate::diagram::ai_attachments::provisional_title(&state.0, has_file, title)
        }
    };
    (@notitle) => {};
    ($kind:tt) => {
        pub use $crate::diagram::ai_attachments::{
            ATTACHMENT_IMAGE_MAX_BYTES, ATTACHMENT_MAX_BYTES, ATTACHMENT_READ_MAX_CHARS, FileStat,
            ParsedText, PastedImage, attachment_exts,
        };

        pub trait AttachmentsHost {
            fn lang(&mut self) -> $crate::packages::i18n::Lang;
            fn stat(&mut self, path: &str) -> Result<FileStat, String>;
            fn diagram_picture_ext_of(&mut self, path: &str) -> Option<&'static str>;
            fn temp_dir(&mut self) -> String;
            fn now_ms(&mut self) -> f64;
            fn make_dir(&mut self, dir: &str) -> Result<(), String>;
            fn read_dir(&mut self, dir: &str) -> Result<Vec<String>, String>;
            fn unlink(&mut self, path: &str) -> Result<(), String>;
            fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String>;
            fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String>;
            fn parse_file_to_text(&mut self, path: &str) -> Result<ParsedText, String>;
        }

        struct HostBridge<'a>(&'a mut dyn AttachmentsHost);

        impl $crate::diagram::ai_attachments::AttachmentsHost for HostBridge<'_> {
            fn lang(&mut self) -> $crate::packages::i18n::Lang {
                self.0.lang()
            }
            fn stat(&mut self, path: &str) -> Result<FileStat, String> {
                self.0.stat(path)
            }
            fn diagram_picture_ext_of(&mut self, path: &str) -> Option<&'static str> {
                self.0.diagram_picture_ext_of(path)
            }
            fn temp_dir(&mut self) -> String {
                self.0.temp_dir()
            }
            fn now_ms(&mut self) -> f64 {
                self.0.now_ms()
            }
            fn make_dir(&mut self, dir: &str) -> Result<(), String> {
                self.0.make_dir(dir)
            }
            fn read_dir(&mut self, dir: &str) -> Result<Vec<String>, String> {
                self.0.read_dir(dir)
            }
            fn unlink(&mut self, path: &str) -> Result<(), String> {
                self.0.unlink(path)
            }
            fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
                self.0.write_file(path, bytes)
            }
            fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
                self.0.read_file(path)
            }
            fn parse_file_to_text(&mut self, path: &str) -> Result<ParsedText, String> {
                self.0.parse_file_to_text(path)
            }
        }

        #[derive(Debug, Default)]
        pub struct AiAttachments($crate::diagram::ai_attachments::AiAttachments);

        impl AiAttachments {
            pub fn new() -> Self {
                Self($crate::diagram::ai_attachments::AiAttachments::new())
            }
            pub fn save_pasted_image(
                &mut self,
                host: &mut dyn AttachmentsHost,
                data: Option<&[u8]>,
                ext: Option<&::jscompat::JsonValue>,
            ) -> Result<PastedImage, String> {
                self.0.save_pasted_image(&mut HostBridge(host), data, ext)
            }
            pub fn add_pasted_image(
                &mut self,
                host: &mut dyn AttachmentsHost,
                data: Option<&[u8]>,
                ext: Option<&::jscompat::JsonValue>,
            ) -> Result<::jscompat::JsonValue, String> {
                self.0.add_pasted_image(&mut HostBridge(host), data, ext)
            }
            pub fn read_attachment_page(
                &mut self,
                host: &mut dyn AttachmentsHost,
                open_files: &$crate::packages::electron_utils::unsaved_files::OpenFilesHolder,
                file_path: Option<&::jscompat::JsonValue>,
                offset: Option<&::jscompat::JsonValue>,
                max_chars: Option<&::jscompat::JsonValue>,
            ) -> ::jscompat::JsonValue {
                self.0.read_attachment_page(
                    &mut HostBridge(host),
                    open_files,
                    file_path,
                    offset,
                    max_chars,
                )
            }
        }

        pub fn collect_attachments(
            host: &mut dyn AttachmentsHost,
            paths: &[::jscompat::JsonValue],
        ) -> ::jscompat::JsonValue {
            $crate::diagram::ai_attachments::collect_attachments(&mut HostBridge(host), paths)
        }

        pub fn read_attachment_image(
            host: &mut dyn AttachmentsHost,
            file_path: Option<&::jscompat::JsonValue>,
        ) -> ::jscompat::JsonValue {
            $crate::diagram::ai_attachments::read_attachment_image(&mut HostBridge(host), file_path)
        }

        pub fn pick_attachments<D: $crate::packages::electron_utils::dialog_memory::Dialog>(
            host: &mut dyn AttachmentsHost,
            memory: &mut $crate::packages::electron_utils::dialog_memory::DialogMemory,
            dialog: &mut D,
            parent: Option<&D::Window>,
        ) -> Result<Option<::jscompat::JsonValue>, String> {
            $crate::diagram::ai_attachments::pick_attachments(
                &mut HostBridge(host),
                memory,
                dialog,
                parent,
            )
        }

        ai_attachments_facade!(@$kind);
    };
}
