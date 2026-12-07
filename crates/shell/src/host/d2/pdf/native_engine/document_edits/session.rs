//! Request-bound transport for a single isolated pdf-lib document.
use crate::host::d2::pdf::pdfium_session::{
    SessionTransport, close_session_request, dispatch_session, exchange_session,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use shell_contract::runtime::{CancelSubscription, CancelToken};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};

static NEXT: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Arc<SessionTransport<String>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(in super::super) struct Session {
    id: u64,
    commands: mpsc::Sender<Value>,
    results: mpsc::Receiver<Result<Value, String>>,
    cancel: CancelToken,
    _subscription: CancelSubscription,
}
impl Session {
    pub(in super::super) fn open(bytes: &[u8], cancel: CancelToken) -> Result<Self, String> {
        let internal = CancelToken::default();
        let forwarded = internal.clone();
        let subscription = cancel.on_cancel(move || forwarded.cancel());
        let cancel = internal;
        let id = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "PDF document session identities exhausted")?;
        if id > 9_007_199_254_740_991 {
            return Err("PDF document session identities exhausted".into());
        }
        let (commands, receiver) = mpsc::channel();
        let (sender, results) = mpsc::channel();
        let transport = Arc::new(SessionTransport {
            commands: Mutex::new(receiver),
            results: sender.clone(),
            request_id: Mutex::new(None),
            cancel: cancel.clone(),
        });
        SESSIONS
            .lock()
            .map_err(|_| "PDF document session registry poisoned")?
            .insert(id, transport);
        let worker_cancel = cancel.clone();
        std::thread::spawn(move || {
            let result = crate::engine_host::call_without_timeout_cancellable(
                "pdf.documentEditSession",
                &json!({"session":id}),
                &worker_cancel,
            );
            if let Err(error) = result {
                let _ = sender.send(Err(error.message));
            }
            if let Ok(mut sessions) = SESSIONS.lock() {
                sessions.remove(&id);
            }
        });
        let mut session = Self {
            id,
            commands,
            results,
            cancel,
            _subscription: subscription,
        };
        session.exchange(json!({"op":"open","bytesBase64":STANDARD.encode(bytes)}))?;
        Ok(session)
    }
    pub(in super::super) fn exchange(&mut self, command: Value) -> Result<Value, String> {
        exchange_session(
            &self.commands,
            &self.results,
            &self.cancel,
            command,
            "PDF document",
            false,
        )
    }
    pub(super) fn handle(&mut self, command: Value) -> Result<u64, String> {
        self.exchange(command)?
            .as_u64()
            .ok_or_else(|| "invalid PDF object handle".into())
    }
    pub(super) fn optional(&mut self, command: Value) -> Result<Option<u64>, String> {
        let value = self.exchange(command)?;
        if value.is_null() {
            Ok(None)
        } else {
            value
                .as_u64()
                .map(Some)
                .ok_or_else(|| "invalid PDF object handle".into())
        }
    }
    pub(super) fn read(
        &mut self,
        target: u64,
        key: &str,
        resolve: bool,
    ) -> Result<Option<u64>, String> {
        self.optional(json!({"op":"read","target":target,"key":key,"resolve":resolve}))
    }
    pub(super) fn read_typed(
        &mut self,
        target: u64,
        key: &str,
        kind: &str,
    ) -> Result<Option<u64>, String> {
        self.optional(json!({"op":"readMaybe","target":target,"key":key,"type":kind}))
    }
    pub(super) fn set(&mut self, target: u64, key: &str, value: Value) -> Result<(), String> {
        self.exchange(json!({"op":"set","target":target,"key":key,"value":value}))?;
        Ok(())
    }
    pub(super) fn inspect(&mut self, target: u64) -> Result<Value, String> {
        self.exchange(json!({"op":"inspect","target":target}))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Ok(mut sessions) = SESSIONS.lock() {
            sessions.remove(&self.id);
        }
    }
}
pub(crate) fn dispatch(
    request_id: u64,
    operation: &str,
    input: &Value,
    original: &Value,
    cancel: &CancelToken,
) -> Result<Value, String> {
    dispatch_session(
        &SESSIONS,
        "pdfDocument.next",
        "PDF document",
        request_id,
        operation,
        input,
        original,
        cancel,
        |error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("PDF document operation failed")
                .to_owned()
        },
    )
}
pub(crate) fn close_request(request_id: u64) {
    close_session_request(&SESSIONS, request_id, "PDF document");
}
