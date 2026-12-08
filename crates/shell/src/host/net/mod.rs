//! Batch A's hosts (host/net): the network of the AI runtime ([`http::HttpNet`]:
//! reqwest for `fetch`, hyper for the loopback servers of sign-ins, on
//! Tauri's tokio runtime) and the ports of A's channels. A port whose module
//! is not built has no factory, so the shell refuses to start
//! (`MissingHost`), unless it is started partial (`SEUOFFICE_SHELL_PARTIAL=1`):
//! then such a port answers "not built yet" and the built ones work.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use jscompat::JsonValue;
use main_core::shell::app_settings::read_app_settings;
use shell_contract::Hosts;
use shell_contract::ids::ViewId;
use shell_contract::provided::Provided;

use super::HostContext;
use crate::paths::ShellPaths;

pub mod ai;
pub mod http;
pub mod tools;

macro_rules! json_obj {
    ($($k:expr => $v:expr),* $(,)?) => {{
        let mut o = jscompat::JsObject::new();
        $(o.set($k, $v);)*
        jscompat::JsonValue::Object(o)
    }};
    ($($k:expr => $v:expr),* ; $(? $ok:expr => $ov:expr),* $(,)?) => {{
        let mut o = jscompat::JsObject::new();
        $(o.set($k, $v);)*
        $(if let Some(v) = $ov { o.set($ok, v); })*
        jscompat::JsonValue::Object(o)
    }};
}
pub(in crate::host::net) use json_obj;

pub(in crate::host::net) fn empty_obj() -> JsonValue {
    JsonValue::Object(jscompat::JsObject::new())
}

pub(in crate::host::net) fn obj_prop<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    match value {
        JsonValue::Object(o) => o.get(key),
        _ => None,
    }
}

pub(in crate::host::net) fn str_prop<'a>(value: &'a JsonValue, key: &str) -> Option<&'a str> {
    match obj_prop(value, key) {
        Some(JsonValue::String(s)) => Some(s),
        _ => None,
    }
}

pub(in crate::host::net) fn bool_prop(value: &JsonValue, key: &str) -> bool {
    matches!(obj_prop(value, key), Some(JsonValue::Bool(true)))
}

pub(in crate::host::net) fn lock_mutex<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(in crate::host::net) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

pub(in crate::host::net) fn current_theme() -> String {
    let path = ShellPaths::new().settings_file();
    let settings = read_app_settings(&path.to_string_lossy());
    match settings.get("theme") {
        Some(JsonValue::String(theme)) if theme == "light" || theme == "dark" => theme.clone(),
        _ => "system".to_owned(),
    }
}

pub(in crate::host::net) fn header_str(
    headers: &reqwest::header::HeaderMap,
    name: &str,
) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

pub(in crate::host::net) fn provided_first<T: ?Sized + 'static>(
    provided: &Provided,
) -> Option<std::rc::Rc<T>> {
    provided.all::<T>().into_iter().next()
}

pub(in crate::host::net) fn on_core_provided<T: ?Sized + 'static, R: Send + 'static>(
    f: impl FnOnce(&T) -> R + Send + 'static,
) -> Option<R> {
    crate::host::w::on_core(|provided| provided_first::<T>(provided).map(|v| f(&v))).flatten()
}

pub(in crate::host::net) fn on_core_local_cb<A>(
    done: Box<dyn FnOnce(A)>,
    fallback: impl FnOnce() -> A,
    work: impl FnOnce(&Provided, Box<dyn FnOnce(A)>),
) {
    let mut done = Some(done);
    let started = crate::host::w::on_core_local(|provided| {
        if let Some(done) = done.take() {
            work(provided, done);
        }
    });
    if !started && let Some(done) = done.take() {
        done(fallback());
    }
}

pub(in crate::host::net) fn parse_view_id(id: f64) -> Option<ViewId> {
    (id.is_finite() && id.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&id))
        .then_some(ViewId(id as u32))
}

pub fn install(hosts: &mut Hosts, cx: &HostContext) {
    let spawn: http::Spawn = Arc::new(|future| {
        tauri::async_runtime::spawn(future);
    });
    let net: shell_ipc_a::NetHost = Arc::new(http::HttpNet::new(spawn));
    hosts.insert(net);
    hosts.insert(shell_ipc_a::template_selection::factory());
    hosts.insert(shell_ipc_a::zotero::factory());
    ai::install(hosts, cx);
    tools::install(hosts, cx);
    if std::env::var(crate::PARTIAL_ENV).is_ok_and(|v| v == "1") {
        shell_ipc_a::insert_unbuilt_ports(hosts);
    }
}
