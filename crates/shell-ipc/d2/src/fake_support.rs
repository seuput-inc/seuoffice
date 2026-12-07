//! Shared fake-host and ipc-probe helpers used across D2's tests and probe
//! triggers: `ProbeLog`, `CaseAnswers`, `NoNetwork`, and trigger outcome/arg
//! utilities.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use main_core::packages::electron_utils::recovery_store::{
    RecoveryFileIdentity, RecoveryIdentity, RecoveryUntitledIdentity,
};
use main_core::packages::electron_utils::safe_remote_url::{
    AbortSignal, FetchError, FetchInit, Fetcher, GlobalDispatcher, LookupAddress, Resolver,
    Response,
};
use serde_json::Value;
use shell_contract::editors::{SaveMode, Then};
use shell_contract::ipc::Reply;
use shell_contract::{IpcValue, WindowId};

use crate::kit::{IntoIpc, obj};

/// Case host log used by ipc-probe (`tools/ipc-diff/README.md`, "Batch hosts").
pub type ProbeLog = Arc<Mutex<Vec<Value>>>;

/// Append one line to an optional probe log.
pub(crate) fn push_log(log: &Option<ProbeLog>, line: Value) {
    if let Some(log) = log {
        log.lock().unwrap().push(line);
    }
}

/// Lowercase hex encoding of bytes, matching probe log format.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Extract `{ "error": "..." }` if present on a JSON value.
pub(crate) fn error_of(v: &Value) -> Option<String> {
    v.get("error").and_then(Value::as_str).map(str::to_owned)
}

/// Answers queued by method name from a JSON case object.
pub(crate) struct CaseAnswers {
    case: Value,
    queued: Mutex<HashMap<String, VecDeque<Value>>>,
    probe: Option<ProbeLog>,
}

impl CaseAnswers {
    pub(crate) fn new(case: &Value, probe: Option<ProbeLog>) -> Self {
        let mut queued = HashMap::new();
        if let Value::Object(map) = case {
            for (k, v) in map {
                let q: VecDeque<Value> = match v {
                    Value::Array(items) => items.iter().cloned().collect(),
                    other => VecDeque::from([other.clone()]),
                };
                queued.insert(k.clone(), q);
            }
        }
        Self {
            case: case.clone(),
            queued: Mutex::new(queued),
            probe,
        }
    }

    pub(crate) fn log(&self, line: Value) {
        push_log(&self.probe, line);
    }

    pub(crate) fn raw(&self, key: &str) -> Option<&Value> {
        self.case.get(key)
    }

    pub(crate) fn has(&self, key: &str) -> bool {
        self.raw(key).is_some()
    }

    pub(crate) fn listed(&self, key: &str, path: &str) -> bool {
        self.raw(key)
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|i| i.as_str() == Some(path)))
    }

    /// Pop the next queued answer, repeating the last item once reached.
    pub(crate) fn next_repeat(&self, method: &str) -> Option<Value> {
        let mut queued = self.queued.lock().unwrap();
        let q = queued.get_mut(method)?;
        if q.len() > 1 {
            q.pop_front()
        } else {
            q.front().cloned()
        }
    }

    /// Pop the next queued answer when the case gave an array (returning `None`
    /// past its end); a non-array value repeats on every call.
    pub(crate) fn next_once(&self, method: &str) -> Option<Value> {
        if !matches!(self.case.get(method)?, Value::Array(_)) {
            return self.case.get(method).cloned();
        }
        self.queued.lock().unwrap().get_mut(method)?.pop_front()
    }

    /// Pop with `next_repeat` when `takes_turns` is true and the case array is
    /// non-empty, otherwise return the raw case value.
    pub(crate) fn take_turns(&self, method: &str, takes_turns: bool) -> Option<Value> {
        if takes_turns
            && matches!(self.case.get(method), Some(Value::Array(items)) if !items.is_empty())
        {
            self.next_repeat(method)
        } else {
            self.case.get(method).cloned()
        }
    }

    /// Like `take_turns`, converting `{ "error": "..." }` into `Err`.
    pub(crate) fn get_turns(
        &self,
        method: &str,
        takes_turns: bool,
    ) -> Result<Option<Value>, String> {
        match self.take_turns(method, takes_turns) {
            Some(v) if error_of(&v).is_some() => Err(error_of(&v).unwrap_or_default()),
            v => Ok(v),
        }
    }
}

/// A resolver and fetcher with no network: every lookup and fetch fails.
pub(crate) struct NoNetwork;

impl Resolver for NoNetwork {
    fn lookup_all(&mut self, host: &str) -> Result<Vec<LookupAddress>, FetchError> {
        Err(FetchError(format!("getaddrinfo ENOTFOUND {host}")))
    }
}

impl Fetcher for NoNetwork {
    fn global_dispatcher(&mut self) -> GlobalDispatcher {
        GlobalDispatcher::NotAnObject
    }

    fn fetch<'signal>(
        &mut self,
        url: &str,
        _init: &FetchInit<'_, 'signal>,
    ) -> Result<Box<dyn Response + 'signal>, FetchError> {
        Err(FetchError(format!("fetch failed: {url}")))
    }

    fn close_dispatcher(&mut self) {}

    fn sleep(&mut self, _ms: f64, _signal: Option<&dyn AbortSignal>) {}
}

/// Shared probe trigger helpers for argument parsing and async outcome slots.
pub(crate) mod trigger {
    use super::*;

    pub(crate) struct OutcomeSlot(RefCell<Option<Reply>>);

    impl OutcomeSlot {
        pub(crate) const fn new() -> Self {
            Self(RefCell::new(None))
        }

        pub(crate) fn clear(&self) {
            *self.0.borrow_mut() = None;
        }

        pub(crate) fn set(&self, reply: Reply) {
            *self.0.borrow_mut() = Some(reply);
        }

        pub(crate) fn value(&self) -> IpcValue {
            match self.0.borrow().clone() {
                None => IpcValue::Null,
                Some(Ok(value)) => obj([("value", value)]),
                Some(Err(error)) => obj([("error", error.to_string().into_ipc())]),
            }
        }
    }

    pub(crate) fn str_arg(args: &Value, i: usize) -> Option<&str> {
        args.get(i).and_then(Value::as_str)
    }

    pub(crate) fn text_arg(args: &Value, i: usize) -> String {
        str_arg(args, i).unwrap_or_default().to_owned()
    }

    pub(crate) fn parent_window(args: &Value, i: usize) -> Option<WindowId> {
        args.get(i)
            .and_then(Value::as_u64)
            .map(|w| WindowId(w as u32))
    }

    pub(crate) fn save_mode(args: &Value, i: usize) -> SaveMode {
        if str_arg(args, i) == Some("saveAs") {
            SaveMode::SaveAs
        } else {
            SaveMode::Save
        }
    }

    #[allow(dead_code)]
    pub(crate) fn reply_ipc<T: IntoIpc + 'static>(then: Then<IpcValue>) -> Then<T> {
        Box::new(move |r| then(r.map(IntoIpc::into_ipc)))
    }

    #[allow(dead_code)]
    pub(crate) fn recovery_identity_ipc(identity: Option<RecoveryIdentity>) -> IpcValue {
        match identity {
            None => IpcValue::Null,
            Some(RecoveryIdentity::File(f)) => obj([
                ("kind", f.kind.into_ipc()),
                ("filePath", f.file_path.into_ipc()),
            ]),
            Some(RecoveryIdentity::Untitled(u)) => obj([
                ("kind", u.kind.into_ipc()),
                ("untitledId", u.untitled_id.into_ipc()),
                ("ext", u.ext.into_ipc()),
            ]),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn parse_recovery_identity(
        v: &Value,
        default_kind: &str,
        default_ext: &str,
    ) -> RecoveryIdentity {
        let kind = v["kind"].as_str().unwrap_or(default_kind).to_owned();
        match v["filePath"].as_str() {
            Some(path) => RecoveryIdentity::File(RecoveryFileIdentity {
                kind,
                file_path: path.to_owned(),
            }),
            None => RecoveryIdentity::Untitled(RecoveryUntitledIdentity {
                kind,
                untitled_id: v["untitledId"].as_str().unwrap_or_default().to_owned(),
                ext: v["ext"].as_str().unwrap_or(default_ext).to_owned(),
            }),
        }
    }
}
