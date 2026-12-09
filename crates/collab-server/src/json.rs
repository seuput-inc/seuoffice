//! JSON as the JavaScript server reads and writes it: `JSON.parse` of a text
//! frame and `JSON.stringify` of what it sends back. The server never reads
//! `ops` or a selection, but it writes them again inside its own frames, so a
//! client receives exactly the text the JavaScript server would send:
//!
//! - an object keeps its first key position and its last value for a key
//!   given twice; integer keys come first in ascending order when written,
//!   the way JavaScript orders the keys of an object;
//! - a number is a double, written as JavaScript writes it (`1.0` is `1`,
//!   `1e21` is `1e+21`, `1e400` is `null`, `-0` is `0`);
//! - a string may hold a lone surrogate (`"\ud800"`), which JavaScript keeps
//!   and writes back as the same escape.
//!
//! Parsing is iterative, so nesting costs no stack; it is bounded by
//! [`MAX_DEPTH`] because writing and dropping a value recurse.

use std::collections::HashMap;
use std::fmt;

/// The deepest nesting of arrays and objects a text may have. JavaScript's
/// `JSON.parse` has no such bound; its `JSON.stringify` is bounded by the
/// engine's stack, a few thousand levels in Node. Selections are bounded to
/// 64 levels and 4 KiB, so only an edit this deep differs.
pub const MAX_DEPTH: usize = 4096;

/// A JavaScript string: UTF-8 text, or UTF-16 code units when it holds a lone
/// surrogate. A string that can be text is always text, so equal strings are
/// equal values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum JsString {
    Text(String),
    Units(Box<[u16]>),
}

impl JsString {
    /// The text, unless the string holds a lone surrogate.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsString::Text(text) => Some(text),
            JsString::Units(_) => None,
        }
    }

    /// `string.length`: its UTF-16 code units.
    pub fn utf16_len(&self) -> usize {
        match self {
            JsString::Text(text) => utf16_len(text),
            JsString::Units(units) => units.len(),
        }
    }

    /// The string of these code units, as text when every surrogate is paired.
    pub fn from_units(units: Vec<u16>) -> JsString {
        match String::from_utf16(&units) {
            Ok(text) => JsString::Text(text),
            Err(_) => JsString::Units(units.into_boxed_slice()),
        }
    }
}

impl From<&str> for JsString {
    fn from(text: &str) -> Self {
        JsString::Text(text.to_owned())
    }
}

impl From<String> for JsString {
    fn from(text: String) -> Self {
        JsString::Text(text)
    }
}

/// `text.length` of a Rust string: its UTF-16 code units.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// A value `JSON.parse` gives. Keys of an object are distinct.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(JsString),
    Array(Vec<Json>),
    Object(Vec<(JsString, Json)>),
}

/// The text is not JSON, or nests deeper than [`MAX_DEPTH`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    /// byte offset where reading stopped
    pub at: usize,
}

impl fmt::Display for JsonError {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "not JSON at byte {}", self.at)
    }
}

impl std::error::Error for JsonError {}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Json::String(text.into())
    }
}

impl From<String> for Json {
    fn from(text: String) -> Self {
        Json::String(text.into())
    }
}

impl From<f64> for Json {
    fn from(x: f64) -> Self {
        Json::Number(x)
    }
}

impl From<bool> for Json {
    fn from(flag: bool) -> Self {
        Json::Bool(flag)
    }
}

impl Json {
    /// `JSON.parse(text)`.
    pub fn parse(text: &str) -> Result<Json, JsonError> {
        Parser {
            bytes: text.as_bytes(),
            text,
            at: 0,
        }
        .document()
    }

    /// `JSON.stringify(value)`.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// `JSON.stringify(value)`, appended to `out`.
    pub fn write_json(&self, out: &mut String) {
        write_value(self, out);
    }

    /// The value of an object's own key.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(name, _)| name.as_str() == Some(key))
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// Whether an object owns `key` (`Object.hasOwn`).
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// How deep arrays and objects nest: 0 for a scalar.
    pub fn depth(&self) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(self, 0usize)];
        while let Some((value, depth)) = stack.pop() {
            deepest = deepest.max(depth);
            match value {
                Json::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
                Json::Object(entries) => {
                    stack.extend(entries.iter().map(|(_, item)| (item, depth + 1)))
                }
                _ => {}
            }
        }
        deepest
    }
}

/// Dropping a value walks it with a stack of its own: a deep value would
/// overflow the thread's stack if each level dropped the next.
impl Drop for Json {
    fn drop(&mut self) {
        let mut stack: Vec<Json> = Vec::new();
        let detach = |value: &mut Json, stack: &mut Vec<Json>| match value {
            Json::Array(items) => stack.append(items),
            Json::Object(entries) => stack.extend(entries.drain(..).map(|(_, item)| item)),
            _ => {}
        };
        detach(self, &mut stack);
        while let Some(mut value) = stack.pop() {
            detach(&mut value, &mut stack);
        }
    }
}

impl fmt::Display for Json {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.to_json_string())
    }
}

/// An object being read: its entries, an index once it has many, and the key
/// whose value is being read.
struct OpenObject {
    entries: Vec<(JsString, Json)>,
    index: Option<HashMap<JsString, usize>>,
    key: JsString,
}

/// Objects with more keys than this find a repeated key through a map.
const LINEAR_KEYS: usize = 16;

impl OpenObject {
    /// A key given twice keeps its first place and takes the last value.
    fn insert(&mut self, value: Json) {
        let key = std::mem::replace(&mut self.key, JsString::Text(String::new()));
        let found = match &self.index {
            Some(index) => index.get(&key).copied(),
            None => self.entries.iter().position(|(name, _)| *name == key),
        };
        if let Some(at) = found {
            if let Some(entry) = self.entries.get_mut(at) {
                entry.1 = value;
            }
            return;
        }
        if let Some(index) = &mut self.index {
            index.insert(key.clone(), self.entries.len());
        }
        self.entries.push((key, value));
        if self.index.is_none() && self.entries.len() > LINEAR_KEYS {
            self.index = Some(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(at, (name, _))| (name.clone(), at))
                    .collect(),
            );
        }
    }
}

enum Open {
    Array(Vec<Json>),
    Object(OpenObject),
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn fail<T>(&self) -> Result<T, JsonError> {
        Err(JsonError { at: self.at })
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// JSON white space: space, tab, line feed, carriage return
    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), JsonError> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            self.fail()
        }
    }

    fn document(mut self) -> Result<Json, JsonError> {
        let mut stack: Vec<Open> = Vec::new();
        self.space();
        loop {
            // one value starts here; a nested one opens and is read in a later pass
            let mut value = match self.peek() {
                Some(b'{') => {
                    self.at += 1;
                    self.space();
                    if self.peek() == Some(b'}') {
                        self.at += 1;
                        Json::Object(Vec::new())
                    } else {
                        if stack.len() >= MAX_DEPTH {
                            return self.fail();
                        }
                        let key = self.key()?;
                        stack.push(Open::Object(OpenObject {
                            entries: Vec::new(),
                            index: None,
                            key,
                        }));
                        continue;
                    }
                }
                Some(b'[') => {
                    self.at += 1;
                    self.space();
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        Json::Array(Vec::new())
                    } else {
                        if stack.len() >= MAX_DEPTH {
                            return self.fail();
                        }
                        stack.push(Open::Array(Vec::new()));
                        continue;
                    }
                }
                Some(b'"') => {
                    self.at += 1;
                    Json::String(self.string()?)
                }
                Some(b't') => self.literal("true", Json::Bool(true))?,
                Some(b'f') => self.literal("false", Json::Bool(false))?,
                Some(b'n') => self.literal("null", Json::Null)?,
                Some(b'-' | b'0'..=b'9') => self.number()?,
                _ => return self.fail(),
            };
            // the value is whole: hand it to the array or object it is in
            loop {
                self.space();
                match stack.last_mut() {
                    None => {
                        return if self.at == self.bytes.len() {
                            Ok(value)
                        } else {
                            self.fail()
                        };
                    }
                    Some(Open::Array(items)) => {
                        items.push(value);
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                self.space();
                                break;
                            }
                            Some(b']') => {
                                self.at += 1;
                                let Some(Open::Array(items)) = stack.pop() else {
                                    return self.fail();
                                };
                                value = Json::Array(items);
                            }
                            _ => return self.fail(),
                        }
                    }
                    Some(Open::Object(object)) => {
                        object.insert(value);
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                self.space();
                                object.key = self.key()?;
                                break;
                            }
                            Some(b'}') => {
                                self.at += 1;
                                let Some(Open::Object(object)) = stack.pop() else {
                                    return self.fail();
                                };
                                value = Json::Object(object.entries);
                            }
                            _ => return self.fail(),
                        }
                    }
                }
            }
        }
    }

    /// `"key"` and its colon, leaving white space after it read
    fn key(&mut self) -> Result<JsString, JsonError> {
        self.expect(b'"')?;
        let key = self.string()?;
        self.space();
        self.expect(b':')?;
        self.space();
        Ok(key)
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, JsonError> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            self.fail()
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    /// `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`, the double
    /// nearest its digits
    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return self.fail(),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return self.fail();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return self.fail();
            }
        }
        match self.text[start..self.at].parse::<f64>() {
            Ok(x) => Ok(Json::Number(x)),
            Err(_) => self.fail(),
        }
    }

    fn hex4(&mut self) -> Result<u16, JsonError> {
        let Some(digits) = self.text.get(self.at..self.at + 4) else {
            return self.fail();
        };
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return self.fail();
        }
        let unit = u16::from_str_radix(digits, 16).or_else(|_| self.fail())?;
        self.at += 4;
        Ok(unit)
    }

    /// The rest of a string after its opening quote
    fn string(&mut self) -> Result<JsString, JsonError> {
        let mut out = StringBuilder::default();
        loop {
            let start = self.at;
            while matches!(self.peek(), Some(byte) if byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.at += 1;
            }
            if self.at > start {
                out.text(&self.text[start..self.at]);
            }
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out.finish());
                }
                Some(b'\\') => {
                    self.at += 1;
                    let Some(escape) = self.peek() else {
                        return self.fail();
                    };
                    self.at += 1;
                    match escape {
                        b'"' => out.text("\""),
                        b'\\' => out.text("\\"),
                        b'/' => out.text("/"),
                        b'b' => out.text("\u{8}"),
                        b'f' => out.text("\u{c}"),
                        b'n' => out.text("\n"),
                        b'r' => out.text("\r"),
                        b't' => out.text("\t"),
                        b'u' => {
                            let unit = self.hex4()?;
                            out.unit(unit);
                        }
                        _ => {
                            self.at -= 1;
                            return self.fail();
                        }
                    }
                }
                // the end of the text, or a control character that must be escaped
                _ => return self.fail(),
            }
        }
    }
}

/// A string as it is read: text until a lone surrogate turns it into units.
#[derive(Default)]
struct StringBuilder {
    text: String,
    units: Option<Vec<u16>>,
    /// a `\uD8xx` escape waiting to see whether a `\uDCxx` escape follows
    high: Option<u16>,
}

impl StringBuilder {
    fn lone(&mut self, unit: u16) {
        let units = self
            .units
            .get_or_insert_with(|| std::mem::take(&mut self.text).encode_utf16().collect());
        units.push(unit);
    }

    fn flush_high(&mut self) {
        if let Some(high) = self.high.take() {
            self.lone(high);
        }
    }

    fn text(&mut self, text: &str) {
        self.flush_high();
        match &mut self.units {
            Some(units) => units.extend(text.encode_utf16()),
            None => self.text.push_str(text),
        }
    }

    fn unit(&mut self, unit: u16) {
        match unit {
            0xd800..=0xdbff => {
                self.flush_high();
                self.high = Some(unit);
            }
            0xdc00..=0xdfff => match self.high.take() {
                Some(high) => {
                    let point =
                        0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00);
                    let c = char::from_u32(point).unwrap_or(char::REPLACEMENT_CHARACTER);
                    self.text(c.encode_utf8(&mut [0; 4]));
                }
                None => self.lone(unit),
            },
            _ => {
                let c = char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER);
                self.text(c.encode_utf8(&mut [0; 4]));
            }
        }
    }

    fn finish(mut self) -> JsString {
        self.flush_high();
        match self.units {
            Some(units) => JsString::Units(units.into_boxed_slice()),
            None => JsString::Text(self.text),
        }
    }
}

/// `JSON.stringify(text)`: the well-formed form, which escapes a lone
/// surrogate as `\udxxx`.
pub fn quote(text: &JsString, out: &mut String) {
    out.push('"');
    match text {
        JsString::Text(text) => quote_text(text, out),
        JsString::Units(units) => {
            for unit in char::decode_utf16(units.iter().copied()) {
                match unit {
                    Ok(c) => quote_char(c, out),
                    Err(lone) => out.push_str(&format!("\\u{:04x}", lone.unpaired_surrogate())),
                }
            }
        }
    }
    out.push('"');
}

/// `JSON.stringify(text)` of a Rust string
pub fn quote_str(text: &str, out: &mut String) {
    out.push('"');
    quote_text(text, out);
    out.push('"');
}

fn quote_text(text: &str, out: &mut String) {
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte < 0x20 || byte == b'"' || byte == b'\\' {
            out.push_str(&text[start..at]);
            quote_char(char::from(byte), out);
            start = at + 1;
        }
    }
    out.push_str(&text[start..]);
}

fn quote_char(c: char, out: &mut String) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\u{c}' => out.push_str("\\f"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
        c => out.push(c),
    }
}

/// A number as `JSON.stringify` writes it
pub fn write_number(x: f64, out: &mut String) {
    if x.is_finite() {
        out.push_str(&jscompat::number_to_string(x));
    } else {
        out.push_str("null");
    }
}

/// The entries of an object in the order JavaScript writes them: integer keys
/// ascending, then the others in the order they were made.
fn ordered(entries: &[(JsString, Json)]) -> Vec<&(JsString, Json)> {
    let mut indexed: Vec<(u32, &(JsString, Json))> = Vec::new();
    let mut named = Vec::new();
    for entry in entries {
        match entry.0.as_str().and_then(jscompat::array_index) {
            Some(index) => indexed.push((index, entry)),
            None => named.push(entry),
        }
    }
    if indexed.is_empty() {
        return named;
    }
    indexed.sort_by_key(|(index, _)| *index);
    indexed
        .into_iter()
        .map(|(_, entry)| entry)
        .chain(named)
        .collect()
}

enum Writing<'a> {
    Array(std::slice::Iter<'a, Json>, bool),
    Object(std::vec::IntoIter<&'a (JsString, Json)>, bool),
}

fn write_value(value: &Json, out: &mut String) {
    let mut stack: Vec<Writing> = Vec::new();
    let mut next = Some(value);
    loop {
        if let Some(value) = next.take() {
            match value {
                Json::Null => out.push_str("null"),
                Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
                Json::Number(x) => write_number(*x, out),
                Json::String(text) => quote(text, out),
                Json::Array(items) if items.is_empty() => out.push_str("[]"),
                Json::Array(items) => {
                    out.push('[');
                    stack.push(Writing::Array(items.iter(), true));
                }
                Json::Object(entries) if entries.is_empty() => out.push_str("{}"),
                Json::Object(entries) => {
                    out.push('{');
                    stack.push(Writing::Object(ordered(entries).into_iter(), true));
                }
            }
        }
        match stack.last_mut() {
            None => return,
            Some(Writing::Array(items, first)) => match items.next() {
                Some(item) => {
                    if !std::mem::replace(first, false) {
                        out.push(',');
                    }
                    next = Some(item);
                }
                None => {
                    out.push(']');
                    stack.pop();
                }
            },
            Some(Writing::Object(entries, first)) => match entries.next() {
                Some((key, item)) => {
                    if !std::mem::replace(first, false) {
                        out.push(',');
                    }
                    quote(key, out);
                    out.push(':');
                    next = Some(item);
                }
                None => {
                    out.push('}');
                    stack.pop();
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(text: &str) -> String {
        Json::parse(text).expect(text).to_json_string()
    }

    #[test]
    fn writes_what_json_stringify_of_json_parse_writes() {
        // each answer is what Node 22 prints for JSON.stringify(JSON.parse(text))
        for (text, written) in [
            ("1.0", "1"),
            ("1e21", "1e+21"),
            ("1e400", "null"),
            ("-0", "0"),
            ("0.000001", "0.000001"),
            ("1e-7", "1e-7"),
            ("123456789012345678901234", "1.2345678901234569e+23"),
            (" [ 1 , 2 ] ", "[1,2]"),
            (
                r#"{"b":1,"2":2,"a":3,"1":4}"#,
                r#"{"1":4,"2":2,"b":1,"a":3}"#,
            ),
            (r#"{"a":1,"b":2,"a":3}"#, r#"{"a":3,"b":2}"#),
            (
                r#"{"01":1,"1":2,"4294967295":3,"4294967294":4}"#,
                r#"{"1":2,"4294967294":4,"01":1,"4294967295":3}"#,
            ),
            (
                r#""\u0041\/\b\f\n\r\t\u001F\u007f""#,
                "\"A/\\b\\f\\n\\r\\t\\u001f\u{7f}\"",
            ),
            (r#""\ud83d\ude00""#, "\"\u{1f600}\""),
            (r#""\ud800""#, r#""\ud800""#),
            (r#""a\udc00b\ud800""#, r#""a\udc00b\ud800""#),
            (r#""\ud800\ud800\udc00""#, "\"\\ud800\u{10000}\""),
            (r#"{"__proto__":1}"#, r#"{"__proto__":1}"#),
            ("\"\u{2028}é\"", "\"\u{2028}é\""),
        ] {
            assert_eq!(round(text), written, "{text}");
        }
    }

    #[test]
    fn refuses_what_json_parse_refuses() {
        for text in [
            "",
            " ",
            "01",
            "1.",
            ".1",
            "1e",
            "+1",
            "-",
            "[1,]",
            "{\"a\":1,}",
            "[1 2]",
            "{a:1}",
            "'a'",
            "\"\t\"",
            "\"\\x\"",
            "\"\\u12\"",
            "tru",
            "nul",
            "[",
            "{\"a\"}",
            "1 2",
            "NaN",
        ] {
            assert!(Json::parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn keys_of_many_entries_still_take_their_last_value() {
        let keys: Vec<String> = (0..40).map(|i| format!("\"k{i}\":{i}")).collect();
        let text = format!("{{{},\"k3\":\"last\"}}", keys.join(","));
        let value = Json::parse(&text).unwrap();
        assert_eq!(value.get("k3"), Some(&Json::from("last")));
        let Json::Object(entries) = &value else {
            panic!("object")
        };
        assert_eq!(entries.len(), 40);
        assert_eq!(entries[3].0, JsString::from("k3"));
    }

    #[test]
    fn nests_to_its_bound_and_no_further_without_using_the_stack() {
        let deep = |depth: usize| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
        // a thread with a small stack: writing and dropping recurse no deeper than the bound
        std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                let value = Json::parse(&deep(MAX_DEPTH)).unwrap();
                assert_eq!(value.depth(), MAX_DEPTH);
                assert_eq!(value.to_json_string(), deep(MAX_DEPTH));
                drop(value);
                assert!(Json::parse(&deep(MAX_DEPTH + 1)).is_err());
                let objects = format!("{}0{}", "{\"a\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
                assert_eq!(round(&objects), objects);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
