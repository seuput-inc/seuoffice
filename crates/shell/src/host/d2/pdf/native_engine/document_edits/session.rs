//! Request-bound transport for a single isolated pdf-lib document.
use crate::host::d2::pdf::pdfium_session::{
    SessionTransport, close_session_request, dispatch_session, exchange_session,
    open_session_transport,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use shell_contract::runtime::{CancelSubscription, CancelToken};
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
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
        let t = open_session_transport(
            &NEXT,
            &SESSIONS,
            "pdf.documentEditSession",
            "PDF document",
            cancel,
        )?;
        let mut session = Self {
            id: t.id,
            commands: t.commands,
            results: t.results,
            cancel: t.cancel,
            _subscription: t.subscription,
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
    pub(super) fn cmd(&mut self, command: Value) -> Result<(), String> {
        self.exchange(command).map(|_| ())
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
        self.cmd(json!({"op":"set","target":target,"key":key,"value":value}))
    }
    pub(super) fn delete(&mut self, target: u64, key: &str) -> Result<(), String> {
        self.cmd(json!({"op":"delete","target":target,"key":key}))
    }
    pub(super) fn inspect(&mut self, target: u64) -> Result<Value, String> {
        self.exchange(json!({"op":"inspect","target":target}))
    }
    pub(super) fn catalog(&mut self) -> Result<u64, String> {
        self.handle(json!({"op":"catalog"}))
    }
    pub(super) fn page(&mut self, index: usize) -> Result<u64, String> {
        self.handle(json!({"op":"page","index":index}))
    }
    pub(super) fn page_ref(&mut self, index: usize) -> Result<u64, String> {
        self.handle(json!({"op":"pageRef","index":index}))
    }
    pub(super) fn rotation(&mut self, index: usize) -> Result<f64, String> {
        self.exchange(json!({"op":"rotation","index":index}))?
            .as_f64()
            .ok_or_else(|| "invalid PDF page rotation".into())
    }
    pub(super) fn resolve(&mut self, target: u64) -> Result<u64, String> {
        self.handle(json!({"op":"resolve","target":target}))
    }
    pub(super) fn make_dict(&mut self, dict: Value) -> Result<u64, String> {
        self.handle(json!({"op":"make","register":true,"value":{"dict":dict}}))
    }
    pub(super) fn make_stream(&mut self, bytes_b64: &str, dict: Value) -> Result<u64, String> {
        self.handle(json!({"op":"stream","register":true,"bytesBase64":bytes_b64,"dict":dict}))
    }
    pub(super) fn array_read(&mut self, target: u64, index: usize) -> Result<u64, String> {
        self.handle(json!({"op":"arrayRead","target":target,"index":index}))
    }
    pub(super) fn append_annot_dict(&mut self, page: usize, dict: Value) -> Result<u64, String> {
        let annot = self.make_dict(dict)?;
        let node = self.page(page)?;
        if let Some(array) = self.read_typed(node, "Annots", "array")? {
            self.cmd(json!({"op":"push","target":array,"value":{"ref":annot}}))?;
        } else {
            self.set(node, "Annots", json!({"array":[{"ref":annot}]}))?;
        }
        Ok(annot)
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
