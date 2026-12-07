//! The fake every port is under `probe`: it answers a channel from the
//! case's `hosts.a` value.
//!
//! `hosts.a.<channel>` is the answer as plain JSON; `{"$throw": message}`
//! rejects with `Error: message`; a channel the case does not name answers
//! `undefined`.

pub mod agent;
pub mod ai_core;
pub mod ai_naming;
pub mod app_ai_image;
pub mod drive;
pub mod free_ai;
pub mod generate;
pub mod integrations;
pub mod knowledge_base;
pub mod mcp;
pub mod slides_ai;
pub mod subscription;
pub mod template_selection;
pub mod user_skills;
pub mod zotero;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use jscompat::{JsonValue, json_value_from_serde};
use serde_json::{Value, json};
use shell_contract::ipc::Responder;
use shell_contract::{IpcError, IpcValue};
use shell_ipc_common::value::from_serde;

pub(super) use crate::secrets::FakeSafeStorage;

pub struct Fake {
    answers: Value,
}

impl Fake {
    pub fn new(case: &Value) -> Self {
        Fake {
            answers: case.clone(),
        }
    }

    pub fn answer(&self, channel: &str, reply: Responder) {
        let answer = match self.answers.get(channel) {
            None => Ok(IpcValue::Undefined),
            Some(Value::Object(o)) if o.len() == 1 && o.contains_key("$throw") => Err(IpcError {
                name: Some("Error".into()),
                message: o["$throw"].as_str().unwrap_or_default().to_owned(),
            }),
            Some(value) => Ok(from_serde(value)),
        };
        reply.reply(answer)
    }
}

/// The case's host log (tools/ipc-diff/README.md)
pub type Log = Arc<std::sync::Mutex<Vec<Value>>>;

fn push(log: &Option<Log>, line: Value) {
    if let Some(log) = log {
        log.lock().expect("the log").push(line);
    }
}

/// Typed reader over a probe case JSON node.
#[derive(Clone, Copy)]
pub(super) struct CaseView<'a>(pub &'a Value);

impl<'a> CaseView<'a> {
    pub fn get(self, key: &str) -> Self {
        Self(&self.0[key])
    }

    pub fn str_or(self, fallback: &str) -> String {
        self.0.as_str().unwrap_or(fallback).to_owned()
    }

    pub fn opt_str(self) -> Option<String> {
        self.0.as_str().map(str::to_owned)
    }

    pub fn bool_or(self, fallback: bool) -> bool {
        self.0.as_bool().unwrap_or(fallback)
    }

    pub fn strings(self) -> Vec<String> {
        self.0
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn string_pairs(self) -> Vec<(String, String)> {
        self.0
            .as_object()
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn queue(self) -> VecDeque<Value> {
        self.0.as_array().cloned().unwrap_or_default().into()
    }

    pub fn json_or_empty_obj(self) -> JsonValue {
        if self.0.is_null() {
            json_value_from_serde(&json!({}))
        } else {
            json_value_from_serde(self.0)
        }
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect()
}

/// `currentLang()` text: `hosts.a.lang` (`ko` by default)
pub(super) fn lang_str(case: &Value) -> &str {
    case["lang"].as_str().unwrap_or("ko")
}

/// `currentLang()`: `hosts.a.lang` (`ko` by default)
fn case_lang(case: &Value) -> main_core::packages::i18n::Lang {
    main_core::packages::i18n::normalize_lang(Some(lang_str(case)))
}

/// Ensure a default `SecretCodecHost` is inserted for probe cases that read plain settings.
pub(super) fn ensure_secret_codec(hosts: &mut shell_contract::Hosts, case: &Value) {
    use crate::secrets::{KeyPlace, OsSafeStorage, SecretCodecHost, ShellSecretCodec};
    if hosts.get::<SecretCodecHost>().is_none() {
        let dir = PathBuf::from(case["dir"].as_str().unwrap_or("."));
        hosts.insert::<SecretCodecHost>(Arc::new(ShellSecretCodec::new(Arc::new(
            OsSafeStorage::new(KeyPlace {
                app_name: "seuoffice".into(),
                user_data: dir,
            }),
        ))));
    }
}

/// Build a [`FakeSafeStorage`] from a probe case JSON node.
pub(super) fn fake_safe_storage(case: &Value, default_available: bool) -> FakeSafeStorage {
    let view = CaseView(case);
    FakeSafeStorage {
        available: view.get("available").bool_or(default_available),
        backend: Some(view.get("backend").str_or("gnome_libsecret")),
        fail_encrypt: view.get("failEncrypt").bool_or(false),
        fail_decrypt: view.get("failDecrypt").bool_or(false),
    }
}

/// `ShellUi` of the shell entry: `hosts.a.documentLocale` (`ko` by default);
/// bringing the shell window forward logs one line
pub struct FakeShellUi {
    locale: String,
    log: Option<Log>,
}

impl FakeShellUi {
    pub fn new(case: &Value, log: Option<Log>) -> Self {
        FakeShellUi {
            locale: CaseView(case).get("documentLocale").str_or("ko"),
            log,
        }
    }
}

impl crate::shell_ai_prefs::ShellUi for FakeShellUi {
    fn document_locale(&self) -> String {
        self.locale.clone()
    }

    fn show_home_tab(&self) {
        push(&self.log, json!(["shellWindow.showHomeTab"]));
    }
}

/// The shell entry's values for outbound-confirm
pub struct FakeOutboundShell(main_core::packages::i18n::Lang);

impl FakeOutboundShell {
    pub fn new(case: &Value) -> Self {
        FakeOutboundShell(case_lang(case))
    }
}

impl crate::outbound::OutboundShell for FakeOutboundShell {
    fn lang(&self) -> main_core::packages::i18n::Lang {
        self.0
    }
}
