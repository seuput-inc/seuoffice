//! `Command::Invoke`: a TypeScript export called by name with its arguments
//! positionally, as the `@seuoffice/docx-engine` binding makes it. The table
//! that answers it is generated (`table.rs`, from the export manifest); the
//! exports that have no row there are the hand routes of `routes.rs`. The
//! `pptx.` prefix is the pptx engine's table (`pptx_table.rs`, with the hand
//! routes of `pptx_routes.rs` and the argument kinds of `pptx.rs`).
//!
//! Crossings JSON cannot carry:
//! - A `Uint8Array` argument is `{"$blob": n}`, the request blob `n`; one that
//!   is returned is `{"$blob": n}` too, the reply blob `n`.
//! - A function argument is a callback: the header names it, `callbacks:
//!   { name: slot }`, and the engine calls it through `seu_host.host_callback`
//!   ([`host::call_host`]) with JSON in and JSON out, for the length of the call.
//! - The media converters that only the host has are answered two-pass
//!   ([`host::RecordingHost`]): a miss is recorded and the reply is
//!   `{ pending: [...] }`; the host converts and calls again with `resolved`.

use std::collections::HashMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// What a dispatch row answers: `None` is `undefined`.
pub type Out = Result<Option<Value>, String>;

pub(crate) fn at<'a>(args: Args<'a>, index: usize) -> &'a Value {
    args.get(index).unwrap_or(&Value::Null)
}

/// The argument `index` as `T`; absent and `null` are `None`. Read from
/// the request in place: a model argument or a long text is not copied first.
pub(crate) fn opt<T: DeserializeOwned>(args: Args<'_>, index: usize) -> Result<Option<T>, String> {
    let read = match (args.text(index)?, args.get(index)) {
        (Some(text), _) => T::deserialize(
            serde::de::value::StrDeserializer::<serde_json::Error>::new(text),
        ),
        (None, None | Some(Value::Null)) => return Ok(None),
        (None, Some(value)) => T::deserialize(value),
    };
    read.map(Some)
        .map_err(|error| format!("TypeError: argument {index}: {error}"))
}

/// A text argument, borrowed from the request.
pub(crate) fn ostr<'a>(args: Args<'a>, index: usize) -> Result<Option<&'a str>, String> {
    if let Some(text) = args.text(index)? {
        return Ok(Some(text));
    }
    match args.get(index) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("TypeError: argument {index}: expected a string")),
    }
}

pub(crate) fn rstr<'a>(args: Args<'a>, index: usize) -> Result<&'a str, String> {
    ostr(args, index)?.ok_or_else(|| format!("TypeError: argument {index} is missing"))
}

pub(crate) fn req<T: DeserializeOwned>(args: Args<'_>, index: usize) -> Result<T, String> {
    opt(args, index)?.ok_or_else(|| format!("TypeError: argument {index} is missing"))
}

/// The property `key` of an object argument as `T`.
pub(crate) fn field<T: DeserializeOwned>(object: &Value, key: &str) -> Result<Option<T>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => T::deserialize(value)
            .map(Some)
            .map_err(|error| format!("TypeError: {key}: {error}")),
    }
}

/// A number argument: `null` is NaN; NaN and the infinities, which JSON
/// cannot carry, cross as their JavaScript spelling (`jscompat::js_f64`).
pub(crate) fn num(args: Args<'_>, index: usize) -> Result<f64, String> {
    match args.get(index) {
        None => Ok(f64::NAN),
        Some(value @ (Value::Null | Value::Number(_) | Value::String(_))) => {
            jscompat::js_f64(value).map_err(|error| format!("TypeError: argument {index}: {error}"))
        }
        Some(_) => Err(format!("TypeError: argument {index} is not a number")),
    }
}

/// An optional number argument: absent and `null` are `None`.
pub(crate) fn onum(args: Args<'_>, index: usize) -> Result<Option<f64>, String> {
    match args.get(index) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(args, index).map(Some),
    }
}

/// A list of numbers, each as `num` reads one; `null` items are `None`.
pub(crate) fn onums(args: Args<'_>, index: usize) -> Result<Vec<Option<f64>>, String> {
    let items: Vec<Value> = req(args, index)?;
    items
        .iter()
        .map(|item| match item {
            Value::Null => Ok(None),
            item => jscompat::js_f64(item)
                .map(Some)
                .map_err(|error| format!("TypeError: argument {index}: {error}")),
        })
        .collect()
}

/// A list of numbers; a `null` item is NaN.
pub(crate) fn nums(args: Args<'_>, index: usize) -> Result<Vec<f64>, String> {
    Ok(onums(args, index)?
        .into_iter()
        .map(|item| item.unwrap_or(f64::NAN))
        .collect())
}

/// An optional list of numbers; absent and `null` are `None`.
pub(crate) fn opt_nums(args: Args<'_>, index: usize) -> Result<Option<Vec<f64>>, String> {
    match args.get(index) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => nums(args, index).map(Some),
    }
}

/// The answer as JSON, a non-finite number as the host revives it.
pub(crate) fn to_json(value: &impl Serialize) -> Result<Value, String> {
    jscompat::writing_for_host(|| serde_json::to_value(value)).map_err(|error| error.to_string())
}

pub(crate) fn put(value: impl Serialize) -> Out {
    to_json(&value).map(Some)
}

/// Declarative dispatch macro for `invoke/table.rs` (docx exports).
macro_rules! docx_invoke {
    ($env:ident, $name:ident, $args:ident; $( $key:literal => $kind:ident $body:tt );* $(;)?) => {
        match $name {
            $( $key => docx_invoke!(@arm $env, $args, $kind $body), )*
            _ => Err(format!("no function {}", $name)),
        }
    };
    (@arm $env:ident, $args:ident, route ($f:path)) => {
        $f($env, &$args.resolved()?)
    };
    (@arm $env:ident, $args:ident, val ($e:expr)) => {
        put($e)
    };
    (@arm $env:ident, $args:ident, err ($e:expr)) => {
        put($e.map_err(|error| error.to_string())?)
    };
    (@arm $env:ident, $args:ident, blob ($e:expr)) => {
        Ok(Some($env.put_blob($e)))
    };
    (@arm $env:ident, $args:ident, blob_err ($e:expr)) => {
        Ok(Some($env.put_blob($e.map_err(|error| error.to_string())?)))
    };
    (@arm $env:ident, $args:ident, raw $b:block) => {
        $b
    };
}

/// Declarative dispatch macro for `invoke/pptx_table.rs` (pptx exports).
macro_rules! pptx_invoke {
    ($env:ident, $name:ident, $args:ident; $( $key:literal => $kind:ident $body:tt );* $(;)?) => {
        match $name {
            $( $key => pptx_invoke!(@arm $env, $args, $kind $body), )*
            _ => Err(format!("no function pptx.{}", $name)),
        }
    };
    (@arm $env:ident, $args:ident, route ($f:path)) => {
        $f($env, &$args.resolved()?)
    };
    (@arm $env:ident, $args:ident, val ($e:expr)) => {
        reply($e)
    };
    (@arm $env:ident, $args:ident, err ($e:expr)) => {
        reply($e.map_err(|error| error.to_string())?)
    };
    (@arm $env:ident, $args:ident, blob ($e:expr)) => {
        Ok(Some(pptx::answer(Some($env.put_blob($e)), vec![])))
    };
    (@arm $env:ident, $args:ident, blob_err ($e:expr)) => {
        Ok(Some(pptx::answer(Some($env.put_blob($e.map_err(|error| error.to_string())?)), vec![])))
    };
    (@arm $env:ident, $args:ident, opened ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_opened($env, at($args, 0))?;
        let r = $e;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, pptx::answer_opened($env, $p)?)])))
    }};
    (@arm $env:ident, $args:ident, opened_err ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_opened($env, at($args, 0))?;
        let r = $e.map_err(|error| error.to_string())?;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, pptx::answer_opened($env, $p)?)])))
    }};
    (@arm $env:ident, $args:ident, opened_void ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_opened($env, at($args, 0))?;
        $e;
        Ok(Some(pptx::answer(None, vec![(0, pptx::answer_opened($env, $p)?)])))
    }};
    (@arm $env:ident, $args:ident, opened_void_err ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_opened($env, at($args, 0))?;
        $e.map_err(|error| error.to_string())?;
        Ok(Some(pptx::answer(None, vec![(0, pptx::answer_opened($env, $p)?)])))
    }};
    (@arm $env:ident, $args:ident, archive ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_archive($env, at($args, 0))?;
        let r = $e;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, pptx::answer_archive($env, &$p.sent, &$p.archive))])))
    }};
    (@arm $env:ident, $args:ident, archive_err ($p:ident => $e:expr)) => {{
        let mut $p = pptx::read_archive($env, at($args, 0))?;
        let r = $e.map_err(|error| error.to_string())?;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, pptx::answer_archive($env, &$p.sent, &$p.archive))])))
    }};
    (@arm $env:ident, $args:ident, mut0 ($p:ident : $t:ty => $e:expr)) => {{
        let mut $p: $t = req($args, 0)?;
        let r = $e;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, to_json(&$p)?)])))
    }};
    (@arm $env:ident, $args:ident, mut0_err ($p:ident : $t:ty => $e:expr)) => {{
        let mut $p: $t = req($args, 0)?;
        let r = $e.map_err(|error| error.to_string())?;
        let value = to_json(&r)?;
        Ok(Some(pptx::answer(Some(value), vec![(0, to_json(&$p)?)])))
    }};
    (@arm $env:ident, $args:ident, mut0_void ($p:ident : $t:ty => $e:expr)) => {{
        let mut $p: $t = req($args, 0)?;
        $e;
        Ok(Some(pptx::answer(None, vec![(0, to_json(&$p)?)])))
    }};
    (@arm $env:ident, $args:ident, mut0_void_err ($p:ident : $t:ty => $e:expr)) => {{
        let mut $p: $t = req($args, 0)?;
        $e.map_err(|error| error.to_string())?;
        Ok(Some(pptx::answer(None, vec![(0, to_json(&$p)?)])))
    }};
    (@arm $env:ident, $args:ident, raw $b:block) => {
        $b
    };
}

pub mod file_parse;
pub mod host;
pub mod pptx;
pub mod pptx_routes;
pub mod pptx_table;
pub mod routes;
pub mod table;

/// What one `invoke` call has: its blobs, the host's callbacks and clock.
pub struct InvokeEnv<'a> {
    blobs: &'a [&'a [u8]],
    reply_blobs: Vec<Vec<u8>>,
    callbacks: HashMap<String, u32>,
    /// the host's clock (`Date.now()`) for the functions that stamp a time
    pub now_ms: f64,
    /// the converters the host answers, and the conversions it still owes
    pub media: host::RecordingHost,
}

impl<'a> InvokeEnv<'a> {
    pub fn new(
        blobs: &'a [&'a [u8]],
        callbacks: HashMap<String, u32>,
        now_ms: f64,
        media: host::RecordingHost,
    ) -> Self {
        Self {
            blobs,
            reply_blobs: Vec::new(),
            callbacks,
            now_ms,
            media,
        }
    }

    /// The request blob a `{"$blob": n}` names.
    pub fn blob(&self, value: &Value) -> Result<&'a [u8], String> {
        let index = value
            .get("$blob")
            .and_then(Value::as_u64)
            .ok_or("TypeError: expected a Uint8Array")?;
        self.blobs
            .get(index as usize)
            .copied()
            .ok_or_else(|| format!("blob {index} is missing"))
    }

    /// `bytes` as a reply blob; the `{"$blob": n}` that names it.
    pub fn put_blob(&mut self, bytes: Vec<u8>) -> Value {
        let index = self.reply_blobs.len();
        self.reply_blobs.push(bytes);
        let mut object = Map::new();
        object.insert("$blob".to_owned(), Value::from(index));
        Value::Object(object)
    }

    /// The reply blobs, in the order of their indexes.
    pub fn into_reply_blobs(self) -> (Vec<Vec<u8>>, host::RecordingHost) {
        (self.reply_blobs, self.media)
    }

    /// Calls the host function registered under `name` with `args`.
    pub fn callback(&self, name: &str, args: &Value) -> Result<Value, String> {
        let slot = self
            .callbacks
            .get(name)
            .ok_or_else(|| format!("no callback {name}"))?;
        host::call_host(*slot, args)
    }
}

/// The positional arguments of a call. A long text crosses beside the JSON
/// header as `{"$text": n}`, the UTF-8 of request blob `n`: an argument that
/// is one is read from the blob in place ([`Args::text`]); one inside an
/// argument was made a string by [`Args::new`].
#[derive(Clone, Copy)]
pub struct Args<'a> {
    values: &'a [Value],
    blobs: &'a [&'a [u8]],
}

impl<'a> Args<'a> {
    /// `values` with the texts nested in them resolved.
    pub fn new(values: &'a mut [Value], blobs: &'a [&'a [u8]]) -> Result<Self, String> {
        for value in values.iter_mut().filter(|value| text_blob(value).is_none()) {
            texts_in(value, blobs)?;
        }
        Ok(Self { values, blobs })
    }

    /// The argument `index`, borrowed from the request.
    pub fn get(&self, index: usize) -> Option<&'a Value> {
        self.values.get(index)
    }

    /// The text argument `index` crossed as a blob, if it did.
    pub fn text(&self, index: usize) -> Result<Option<&'a str>, String> {
        match self.values.get(index).and_then(text_blob) {
            Some(blob) => text_of(self.blobs, blob).map(Some),
            None => Ok(None),
        }
    }

    /// The arguments as JSON alone, a text crossed as a blob made a string.
    pub fn resolved(&self) -> Result<std::borrow::Cow<'a, [Value]>, String> {
        if !self.values.iter().any(|value| text_blob(value).is_some()) {
            return Ok(std::borrow::Cow::Borrowed(self.values));
        }
        let mut values = self.values.to_vec();
        for value in &mut values {
            texts_in(value, self.blobs)?;
        }
        Ok(std::borrow::Cow::Owned(values))
    }
}

impl std::ops::Deref for Args<'_> {
    type Target = [Value];

    fn deref(&self) -> &[Value] {
        self.values
    }
}

/// The blob index of `{"$text": n}`.
fn text_blob(value: &Value) -> Option<u64> {
    match value {
        Value::Object(map) if map.len() == 1 => map.get("$text").and_then(Value::as_u64),
        _ => None,
    }
}

fn text_of<'a>(blobs: &[&'a [u8]], index: u64) -> Result<&'a str, String> {
    let bytes = blobs
        .get(index as usize)
        .ok_or_else(|| format!("blob {index} is missing"))?;
    std::str::from_utf8(bytes).map_err(|error| error.to_string())
}

/// `value` with every `{"$text": n}` replaced by the text of request blob `n`.
fn texts_in(value: &mut Value, blobs: &[&[u8]]) -> Result<(), String> {
    if let Some(index) = text_blob(value) {
        *value = Value::String(text_of(blobs, index)?.to_owned());
        return Ok(());
    }
    match value {
        Value::Object(map) => {
            for inner in map.values_mut() {
                texts_in(inner, blobs)?;
            }
        }
        Value::Array(items) => {
            for inner in items {
                texts_in(inner, blobs)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `value` with every `{"$bytes": base64}` replaced by `{"$blob": n}`, the
/// bytes pushed on `blobs` at index `n`.
pub fn blobify(value: &mut Value, blobs: &mut Vec<Vec<u8>>) {
    match value {
        Value::Object(map) => {
            if map.len() == 1
                && let Some(text) = map.get("$bytes")
                && let Ok(bytes) = serde_json::from_value::<docx_engine::model::Bytes>(
                    Value::Object(Map::from_iter([("$bytes".to_owned(), text.clone())])),
                )
            {
                let index = blobs.len();
                blobs.push(bytes.0);
                *value = Value::Object(Map::from_iter([("$blob".to_owned(), Value::from(index))]));
                return;
            }
            for inner in map.values_mut() {
                blobify(inner, blobs);
            }
        }
        Value::Array(items) => {
            for inner in items {
                blobify(inner, blobs);
            }
        }
        _ => {}
    }
}
