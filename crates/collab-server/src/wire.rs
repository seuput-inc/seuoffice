//! The frames between the engine and the server (protocol `p: 1`): JSON text
//! frames, and binary frames that carry nothing but a base file. The client
//! frame parser is the boundary: it accepts exactly the shapes the
//! JavaScript server accepts and nothing else. Server frames are written key
//! by key in the order the JavaScript server writes them, so the text a
//! client receives is the same byte for byte.

use std::sync::Arc;

use crate::json::{JsString, Json, quote_str, utf16_len};
use crate::model::{Change, Format, Peer};

/// A selection frame may be this large on the wire, in UTF-8 bytes
pub const MAX_PRESENCE_BYTES: usize = 4096;
/// The server relays one selection per socket at most this often, in milliseconds
pub const PRESENCE_INTERVAL_MS: u64 = 100;
/// The default limit on one text frame, so on one submitted change
pub const MAX_CHANGE_BYTES: usize = 8 * 1024 * 1024;
/// Selections nested this deep are dropped
const PRESENCE_DEPTH: usize = 64;

/// What an `error` frame says
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    BadFrame,
    Forbidden,
    TooLarge,
    SchemaMismatch,
    Reset,
    Superseded,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadFrame => "bad_frame",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::SchemaMismatch => "schema_mismatch",
            ErrorCode::Reset => "reset",
            ErrorCode::Superseded => "superseded",
        }
    }

    pub fn parse(text: &str) -> Option<ErrorCode> {
        Some(match text {
            "bad_frame" => ErrorCode::BadFrame,
            "forbidden" => ErrorCode::Forbidden,
            "too_large" => ErrorCode::TooLarge,
            "schema_mismatch" => ErrorCode::SchemaMismatch,
            "reset" => ErrorCode::Reset,
            "superseded" => ErrorCode::Superseded,
            _ => return None,
        })
    }
}

/// `hello.resume`: the client continues its place in an epoch
#[derive(Debug, Clone, PartialEq)]
pub struct Resume {
    pub epoch: String,
    pub client: String,
    pub v: u64,
    /// the client's connection attempt; only a higher one than the last welcomed takes over
    pub attempt: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub presence: bool,
    pub format: Format,
    pub file_hash: String,
    pub resume: Option<Resume>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Submit {
    pub seq: u64,
    pub base: u64,
    pub ops: Vec<Json>,
}

/// A selection at version `v`
#[derive(Debug, Clone, PartialEq)]
pub struct Presence {
    pub v: u64,
    pub at: Json,
}

/// A frame from a client
#[derive(Debug, Clone, PartialEq)]
pub enum ClientFrame {
    Hello(Hello),
    Submit(Submit),
    Presence(Presence),
    Fingerprint {
        v: u64,
        fp: String,
    },
    Saved {
        v: u64,
    },
    /// a binary frame: always a whole base file
    Bytes(Vec<u8>),
}

/// The frame does not have one of the accepted shapes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadFrame;

impl std::fmt::Display for BadFrame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("bad frame")
    }
}

impl std::error::Error for BadFrame {}

type Checked<T> = Result<T, BadFrame>;

fn fields(value: Option<&Json>) -> Checked<&Json> {
    match value {
        Some(value @ Json::Object(_)) => Ok(value),
        _ => Err(BadFrame),
    }
}

/// `Number.isSafeInteger(value) && value >= 0`
pub(crate) fn count(value: Option<&Json>) -> Checked<u64> {
    match value {
        Some(Json::Number(x)) if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_991.0 => {
            if *x < 0.0 {
                Err(BadFrame)
            } else {
                Ok(*x as u64)
            }
        }
        _ => Err(BadFrame),
    }
}

/// A string of 1 to 256 UTF-16 code units. A lone surrogate is refused: an id
/// is Rust text from here on (JavaScript would take it).
fn id(value: Option<&Json>) -> Checked<String> {
    match value {
        Some(Json::String(JsString::Text(text))) if (1..=256).contains(&utf16_len(text)) => {
            Ok(text.clone())
        }
        _ => Err(BadFrame),
    }
}

fn text(value: Option<&Json>) -> Checked<String> {
    match value {
        Some(Json::String(JsString::Text(text))) => Ok(text.clone()),
        _ => Err(BadFrame),
    }
}

/// `/^[0-9a-f]{64}$/`
fn hash(value: Option<&Json>) -> Checked<String> {
    match value {
        Some(Json::String(JsString::Text(text)))
            if text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Ok(text.clone())
        }
        _ => Err(BadFrame),
    }
}

fn format(value: Option<&Json>) -> Checked<Format> {
    let f = fields(value)?;
    Ok(Format {
        name: id(f.get("name"))?,
        schema: count(f.get("schema"))?,
    })
}

fn ops(value: Option<Json>) -> Checked<Vec<Json>> {
    // taken out of the value: `Json` drops its children itself
    let mut value = value.ok_or(BadFrame)?;
    let Json::Array(items) = &mut value else {
        return Err(BadFrame);
    };
    Ok(std::mem::take(items))
}

fn take(object: &mut Json, key: &str) -> Option<Json> {
    let Json::Object(entries) = object else {
        return None;
    };
    let at = entries
        .iter()
        .position(|(name, _)| name.as_str() == Some(key))?;
    Some(entries.swap_remove(at).1)
}

fn presence(mut f: Json) -> Checked<Presence> {
    let v = count(f.get("v"))?;
    let at = take(&mut f, "at").ok_or(BadFrame)?;
    Ok(Presence { v, at })
}

/// A frame as it arrives on a socket
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Text(String),
    Binary(Vec<u8>),
}

/// `parseClientFrame`
pub fn parse_client_frame(raw: Incoming) -> Checked<ClientFrame> {
    match raw {
        Incoming::Binary(bytes) => Ok(ClientFrame::Bytes(bytes)),
        Incoming::Text(text) => parse_client_text(&text),
    }
}

pub fn parse_client_text(raw: &str) -> Checked<ClientFrame> {
    let mut f = Json::parse(raw).map_err(|_| BadFrame)?;
    fields(Some(&f))?;
    let kind = match f.get("t") {
        Some(Json::String(JsString::Text(kind))) => kind.clone(),
        _ => return Err(BadFrame),
    };
    match kind.as_str() {
        "hello" => {
            if f.get("p") != Some(&Json::Number(1.0)) {
                return Err(BadFrame);
            }
            let mut hello = Hello {
                presence: f.get("presence") == Some(&Json::Bool(true)),
                format: format(f.get("format"))?,
                file_hash: hash(f.get("fileHash"))?,
                resume: None,
            };
            if let Some(resume) = f.get("resume") {
                let r = fields(Some(resume))?;
                hello.resume = Some(Resume {
                    epoch: id(r.get("epoch"))?,
                    client: id(r.get("client"))?,
                    v: count(r.get("v"))?,
                    attempt: count(r.get("attempt"))?,
                });
            }
            Ok(ClientFrame::Hello(hello))
        }
        "submit" => {
            let seq = count(f.get("seq"))?;
            let base = count(f.get("base"))?;
            Ok(ClientFrame::Submit(Submit {
                seq,
                base,
                ops: ops(take(&mut f, "ops"))?,
            }))
        }
        "presence" => Ok(ClientFrame::Presence(presence(f)?)),
        "fingerprint" => Ok(ClientFrame::Fingerprint {
            v: count(f.get("v"))?,
            fp: id(f.get("fp"))?,
        }),
        "saved" => Ok(ClientFrame::Saved {
            v: count(f.get("v"))?,
        }),
        _ => Err(BadFrame),
    }
}

/// `withinBytes`: `text` is at most `max` bytes in UTF-8, measured without
/// encoding it when its length alone decides
pub fn within_bytes(text: &str, max: usize) -> bool {
    // a Rust string is UTF-8 already: its length is the UTF-8 size
    let units = utf16_len(text);
    units <= max && (units * 3 <= max || text.len() <= max)
}

/// Whether a selection nests no deeper than 64 levels (`shallowPresence`)
fn shallow(at: &Json) -> bool {
    let mut stack = vec![(at, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        match value {
            Json::Array(items) => {
                if depth >= PRESENCE_DEPTH {
                    return false;
                }
                stack.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Json::Object(entries) => {
                if depth >= PRESENCE_DEPTH {
                    return false;
                }
                stack.extend(entries.iter().map(|(_, item)| (item, depth + 1)));
            }
            _ => {}
        }
    }
    true
}

/// `encodePresence(frame)` of a frame from a client: its canonical text when
/// it fits the selection budget
pub fn encode_presence(frame: &Presence) -> Option<String> {
    let mut text = String::from("{\"t\":\"presence\",\"v\":");
    push_count(frame.v, &mut text);
    text.push_str(",\"at\":");
    frame.at.write_json(&mut text);
    text.push('}');
    (within_bytes(&text, MAX_PRESENCE_BYTES) && shallow(&frame.at)).then_some(text)
}

fn push_count(n: u64, out: &mut String) {
    out.push_str(&n.to_string());
}

/// A frame the server sends: text shared by every socket it goes to
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Text(TextFrame),
    Binary(bytes::Bytes),
}

/// The text of a JSON frame, shared without copying
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFrame(bytes::Bytes);

impl TextFrame {
    pub fn as_str(&self) -> &str {
        // built from a String and never changed
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    /// the UTF-8 bytes
    pub fn into_bytes(self) -> bytes::Bytes {
        self.0
    }
}

impl From<String> for TextFrame {
    fn from(text: String) -> Self {
        TextFrame(bytes::Bytes::from(text))
    }
}

impl From<String> for Outgoing {
    fn from(text: String) -> Self {
        Outgoing::Text(text.into())
    }
}

/// The server frames, each written as the JavaScript server's `JSON.stringify` writes it
pub mod server_frame {
    use super::*;

    struct Writer(String);

    impl Writer {
        fn new(kind: &str) -> Writer {
            let mut out = String::from("{\"t\":");
            quote_str(kind, &mut out);
            Writer(out)
        }
        fn key(&mut self, key: &str) -> &mut String {
            self.0.push(',');
            quote_str(key, &mut self.0);
            self.0.push(':');
            &mut self.0
        }
        fn count(mut self, key: &str, n: u64) -> Self {
            push_count(n, self.key(key));
            self
        }
        fn text(mut self, key: &str, text: &str) -> Self {
            quote_str(text, self.key(key));
            self
        }
        fn flag(mut self, key: &str, flag: bool) -> Self {
            self.key(key).push_str(if flag { "true" } else { "false" });
            self
        }
        fn peers(mut self, key: &str, peers: &[Peer]) -> Self {
            let out = self.key(key);
            out.push('[');
            for (i, peer) in peers.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"client\":");
                quote_str(&peer.client, out);
                out.push_str(",\"name\":");
                quote_str(&peer.name, out);
                out.push('}');
            }
            out.push(']');
            self
        }
        fn json(mut self, key: &str, value: &Json) -> Self {
            value.write_json(self.key(key));
            self
        }
        fn ops(mut self, key: &str, ops: &[Json]) -> Self {
            let out = self.key(key);
            out.push('[');
            for (i, op) in ops.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                op.write_json(out);
            }
            out.push(']');
            self
        }
        fn done(mut self) -> String {
            self.0.push('}');
            self.0
        }
    }

    pub fn need_base() -> String {
        Writer::new("need_base").done()
    }

    pub fn base(bytes: usize) -> String {
        Writer::new("base").count("bytes", bytes as u64).done()
    }

    pub struct Welcome<'a> {
        pub epoch: &'a str,
        pub client: &'a str,
        pub name: &'a str,
        pub start: u64,
        pub head: u64,
        pub saved: u64,
        pub can_edit: bool,
        pub peers: &'a [Peer],
        pub presence: bool,
    }

    pub fn welcome(w: &Welcome) -> String {
        let mut frame = Writer::new("welcome")
            .text("epoch", w.epoch)
            .text("client", w.client)
            .text("name", w.name)
            .count("start", w.start)
            .count("head", w.head)
            .count("saved", w.saved)
            .flag("canEdit", w.can_edit)
            .peers("peers", w.peers);
        if w.presence {
            frame = frame.flag("presence", true);
        }
        frame.done()
    }

    pub fn change(change: &Change) -> String {
        Writer::new("change")
            .count("v", change.v)
            .text("client", &change.client)
            .count("seq", change.seq)
            .text("author", &change.author)
            .ops("ops", &change.ops)
            .done()
    }

    pub fn ack(v: u64, seq: u64) -> String {
        Writer::new("ack").count("v", v).count("seq", seq).done()
    }

    pub fn stale(seq: u64, base: u64, head: u64) -> String {
        Writer::new("stale")
            .count("seq", seq)
            .count("base", base)
            .count("head", head)
            .done()
    }

    pub fn saved(v: u64) -> String {
        Writer::new("saved").count("v", v).done()
    }

    pub fn peers(peers: &[Peer]) -> String {
        Writer::new("peers").peers("peers", peers).done()
    }

    /// A selection relayed from `client`: `{ ...frame, client }`
    pub fn presence(v: u64, at: &Json, client: &str) -> String {
        Writer::new("presence")
            .count("v", v)
            .json("at", at)
            .text("client", client)
            .done()
    }

    /// A departing socket's selection cleared
    pub fn presence_cleared(client: &str, v: u64) -> String {
        Writer::new("presence")
            .text("client", client)
            .count("v", v)
            .json("at", &Json::Null)
            .done()
    }

    pub fn diverged(v: u64) -> String {
        Writer::new("diverged").count("v", v).done()
    }

    pub fn error(code: ErrorCode, reason: Option<&str>) -> String {
        let frame = Writer::new("error").text("code", code.as_str());
        match reason {
            Some(reason) if !reason.is_empty() => frame.text("reason", reason).done(),
            _ => frame.done(),
        }
    }
}

/// A frame from the server, as a client reads it (`parseServerFrame`). The
/// server never reads these; tests and Rust clients do.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerFrame {
    NeedBase,
    Base {
        bytes: u64,
    },
    Welcome {
        epoch: String,
        client: String,
        name: String,
        start: u64,
        head: u64,
        saved: u64,
        can_edit: bool,
        peers: Vec<Peer>,
        presence: bool,
    },
    Change(Change),
    Ack {
        v: u64,
        seq: u64,
    },
    Stale {
        seq: u64,
        base: u64,
        head: u64,
    },
    Saved {
        v: u64,
    },
    Peers(Vec<Peer>),
    Presence {
        client: String,
        v: u64,
        at: Json,
    },
    Diverged {
        v: u64,
    },
    Error {
        code: ErrorCode,
        reason: Option<String>,
    },
    Bytes(Vec<u8>),
}

/// Characters of an error frame's sentence a client keeps
pub const MAX_ERROR_REASON: usize = 1024;

fn peers(value: Option<&Json>) -> Checked<Vec<Peer>> {
    let Some(Json::Array(items)) = value else {
        return Err(BadFrame);
    };
    items
        .iter()
        .map(|entry| {
            let f = fields(Some(entry))?;
            Ok(Peer {
                client: id(f.get("client"))?,
                name: text(f.get("name"))?,
            })
        })
        .collect()
}

pub fn parse_server_frame(raw: Incoming) -> Checked<ServerFrame> {
    let text_frame = match raw {
        Incoming::Binary(bytes) => return Ok(ServerFrame::Bytes(bytes)),
        Incoming::Text(text) => text,
    };
    let mut f = Json::parse(&text_frame).map_err(|_| BadFrame)?;
    fields(Some(&f))?;
    let kind = match f.get("t") {
        Some(Json::String(JsString::Text(kind))) => kind.clone(),
        _ => return Err(BadFrame),
    };
    Ok(match kind.as_str() {
        "need_base" => ServerFrame::NeedBase,
        "base" => ServerFrame::Base {
            bytes: count(f.get("bytes"))?,
        },
        "welcome" => ServerFrame::Welcome {
            epoch: id(f.get("epoch"))?,
            client: id(f.get("client"))?,
            name: text(f.get("name"))?,
            start: count(f.get("start"))?,
            head: count(f.get("head"))?,
            saved: count(f.get("saved"))?,
            can_edit: match f.get("canEdit") {
                Some(Json::Bool(flag)) => *flag,
                _ => return Err(BadFrame),
            },
            peers: peers(f.get("peers"))?,
            presence: f.get("presence") == Some(&Json::Bool(true)),
        },
        "change" => {
            let v = count(f.get("v"))?;
            let client = id(f.get("client"))?;
            let seq = count(f.get("seq"))?;
            let author = text(f.get("author"))?;
            ServerFrame::Change(Change {
                v,
                client,
                seq,
                author,
                ops: Arc::from(ops(take(&mut f, "ops"))?),
            })
        }
        "ack" => ServerFrame::Ack {
            v: count(f.get("v"))?,
            seq: count(f.get("seq"))?,
        },
        "stale" => ServerFrame::Stale {
            seq: count(f.get("seq"))?,
            base: count(f.get("base"))?,
            head: count(f.get("head"))?,
        },
        "saved" => ServerFrame::Saved {
            v: count(f.get("v"))?,
        },
        "peers" => ServerFrame::Peers(peers(f.get("peers"))?),
        "presence" => {
            let client = id(f.get("client"))?;
            let Presence { v, at } = presence(f)?;
            ServerFrame::Presence { client, v, at }
        }
        "diverged" => ServerFrame::Diverged {
            v: count(f.get("v"))?,
        },
        "error" => {
            let code = match f.get("code") {
                Some(Json::String(JsString::Text(code))) => {
                    ErrorCode::parse(code).ok_or(BadFrame)?
                }
                _ => return Err(BadFrame),
            };
            let reason = match f.get("reason") {
                Some(Json::String(reason)) => {
                    let units: Vec<u16> = match reason {
                        JsString::Text(text) => text.encode_utf16().collect(),
                        JsString::Units(units) => units.to_vec(),
                    };
                    let kept = units.get(..MAX_ERROR_REASON).unwrap_or(&units).to_vec();
                    Some(String::from_utf16_lossy(&kept))
                }
                _ => None,
            };
            ServerFrame::Error { code, reason }
        }
        _ => return Err(BadFrame),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Checked<ClientFrame> {
        parse_client_text(text)
    }

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn reads_a_hello_and_drops_unknown_keys() {
        let text = format!(
            r#"{{"t":"hello","p":1.0,"presence":true,"format":{{"name":"docx","schema":2,"x":1}},"fileHash":"{HASH}","resume":{{"epoch":"e","client":"c","v":3,"attempt":4}},"extra":0}}"#
        );
        assert_eq!(
            parse(&text),
            Ok(ClientFrame::Hello(Hello {
                presence: true,
                format: Format {
                    name: "docx".into(),
                    schema: 2
                },
                file_hash: HASH.into(),
                resume: Some(Resume {
                    epoch: "e".into(),
                    client: "c".into(),
                    v: 3,
                    attempt: 4
                }),
            }))
        );
    }

    #[test]
    fn refuses_every_shape_the_javascript_parser_refuses() {
        let good = format!(r#""format":{{"name":"n","schema":1}},"fileHash":"{HASH}""#);
        for text in [
            "[]".to_owned(),
            "null".to_owned(),
            r#"{"t":"nope"}"#.to_owned(),
            r#"{"t":["hello"]}"#.to_owned(),
            format!(r#"{{"t":"hello","p":2,{good}}}"#),
            format!(r#"{{"t":"hello","p":"1",{good}}}"#),
            format!(r#"{{"t":"hello","p":1,{good},"resume":null}}"#),
            format!(r#"{{"t":"hello","p":1,{good},"resume":{{"epoch":"e","client":"c","v":0}}}}"#),
            format!(
                r#"{{"t":"hello","p":1,"format":{{"name":"","schema":1}},"fileHash":"{HASH}"}}"#
            ),
            format!(
                r#"{{"t":"hello","p":1,"format":{{"name":"n","schema":1}},"fileHash":"{}"}}"#,
                HASH.to_uppercase()
            ),
            r#"{"t":"submit","seq":1,"base":0}"#.to_owned(),
            r#"{"t":"submit","seq":1,"base":0,"ops":{}}"#.to_owned(),
            r#"{"t":"submit","seq":-1,"base":0,"ops":[]}"#.to_owned(),
            r#"{"t":"submit","seq":1.5,"base":0,"ops":[]}"#.to_owned(),
            r#"{"t":"submit","seq":9007199254740992,"base":0,"ops":[]}"#.to_owned(),
            r#"{"t":"presence","v":0}"#.to_owned(),
            r#"{"t":"fingerprint","v":0,"fp":""}"#.to_owned(),
            format!(r#"{{"t":"fingerprint","v":0,"fp":"{}"}}"#, "x".repeat(257)),
            r#"{"t":"saved"}"#.to_owned(),
        ] {
            assert_eq!(parse(&text), Err(BadFrame), "{text}");
        }
    }

    #[test]
    fn takes_what_javascript_takes_at_the_edges() {
        assert_eq!(
            parse(r#"{"t":"submit","seq":-0,"base":1e2,"ops":[]}"#),
            Ok(ClientFrame::Submit(Submit {
                seq: 0,
                base: 100,
                ops: vec![]
            }))
        );
        assert_eq!(
            parse(&format!(
                r#"{{"t":"fingerprint","v":0,"fp":"{}"}}"#,
                "é".repeat(256)
            )),
            Ok(ClientFrame::Fingerprint {
                v: 0,
                fp: "é".repeat(256)
            })
        );
        // a selection of null is a selection
        assert_eq!(
            parse(r#"{"t":"presence","v":0,"at":null}"#),
            Ok(ClientFrame::Presence(Presence {
                v: 0,
                at: Json::Null
            }))
        );
    }

    #[test]
    fn writes_server_frames_in_the_javascript_key_order() {
        let change = Change {
            v: 2,
            client: "c".into(),
            seq: 1,
            author: "u\"".into(),
            ops: Arc::from(vec![Json::parse(r#"{"b":1.50,"0":[]}"#).unwrap()]),
        };
        assert_eq!(
            server_frame::change(&change),
            r#"{"t":"change","v":2,"client":"c","seq":1,"author":"u\"","ops":[{"0":[],"b":1.5}]}"#
        );
        assert_eq!(
            server_frame::presence_cleared("c", 3),
            r#"{"t":"presence","client":"c","v":3,"at":null}"#
        );
        assert_eq!(
            server_frame::presence(3, &Json::from("x"), "c"),
            r#"{"t":"presence","v":3,"at":"x","client":"c"}"#
        );
        assert_eq!(
            server_frame::error(ErrorCode::Reset, None),
            r#"{"t":"error","code":"reset"}"#
        );
        let peers = [Peer {
            client: "c".into(),
            name: "n".into(),
        }];
        assert_eq!(
            server_frame::welcome(&server_frame::Welcome {
                epoch: "e",
                client: "c",
                name: "n",
                start: 0,
                head: 1,
                saved: 0,
                can_edit: true,
                peers: &peers,
                presence: true,
            }),
            r#"{"t":"welcome","epoch":"e","client":"c","name":"n","start":0,"head":1,"saved":0,"canEdit":true,"peers":[{"client":"c","name":"n"}],"presence":true}"#
        );
    }

    #[test]
    fn measures_bytes_as_within_bytes_does() {
        assert!(within_bytes(&"x".repeat(10), 10));
        assert!(!within_bytes(&"x".repeat(11), 10));
        assert!(within_bytes(&"é".repeat(5), 10));
        assert!(!within_bytes(&"é".repeat(6), 10));
        assert!(within_bytes("\u{1f600}\u{1f600}", 8));
        assert!(!within_bytes("\u{1f600}\u{1f600}", 7));
    }

    #[test]
    fn keeps_selections_within_their_budget_and_depth() {
        let at = |text: &str| Presence {
            v: 0,
            at: Json::parse(text).unwrap(),
        };
        let deep = |depth: usize| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
        assert!(encode_presence(&at(&deep(64))).is_some());
        assert!(encode_presence(&at(&deep(65))).is_none());
        let room = MAX_PRESENCE_BYTES - r#"{"t":"presence","v":0,"at":""}"#.len();
        assert!(encode_presence(&at(&format!("\"{}\"", "x".repeat(room)))).is_some());
        assert!(encode_presence(&at(&format!("\"{}\"", "x".repeat(room + 1)))).is_none());
    }
}
