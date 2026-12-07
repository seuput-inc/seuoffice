//! Request-scoped PDFium primitive transport. Runs only on native worker threads.
use base64::Engine;
use serde_json::{Value, json};
use shell_contract::runtime::{CancelSubscription, CancelToken};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::Duration;

const SERVICE: &str = "pdf.pdfiumSession";
const MAX_ID: u64 = 9_007_199_254_740_991;
static NEXT: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Arc<Transport>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn wire_number(value: f64) -> Value {
    let special = if value.is_nan() {
        Some("NaN")
    } else if value == f64::INFINITY {
        Some("Infinity")
    } else if value == f64::NEG_INFINITY {
        Some("-Infinity")
    } else if value == 0.0 && value.is_sign_negative() {
        Some("-0")
    } else {
        None
    };
    match special {
        Some(value) => json!({"type":"number","value":value}),
        None => json!(value),
    }
}
pub(crate) fn read_number(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        return Some(n);
    }
    if value.get("type").and_then(Value::as_str) != Some("number") {
        return None;
    }
    match value.get("value").and_then(Value::as_str)? {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "-0" => Some(-0.0),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PdfiumError {
    pub message: String,
    pub code: Option<u32>,
}
impl std::fmt::Display for PdfiumError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for PdfiumError {}
impl From<String> for PdfiumError {
    fn from(message: String) -> Self {
        Self {
            message,
            code: None,
        }
    }
}
impl From<PdfiumError> for String {
    fn from(error: PdfiumError) -> Self {
        error.message
    }
}

pub(crate) fn ptr(id: u64) -> Value {
    json!({"ref": id})
}
pub(crate) fn ptr_at(id: u64, offset: usize) -> Value {
    json!({"ref": id, "offset": offset})
}
pub(crate) fn parse_f64(value: &Value) -> Result<f64, PdfiumError> {
    read_number(value).ok_or_else(|| PdfiumError::from("invalid PDFium numeric result".to_owned()))
}
pub(crate) fn parse_i64(value: &Value) -> Result<i64, PdfiumError> {
    value
        .as_i64()
        .ok_or_else(|| PdfiumError::from("invalid PDFium integer result".to_owned()))
}
pub(crate) fn parse_handle(value: &Value) -> Result<Option<u64>, PdfiumError> {
    if value.as_u64() == Some(0) {
        return Ok(None);
    }
    value
        .get("ref")
        .and_then(Value::as_u64)
        .filter(|id| *id != 0)
        .map(Some)
        .ok_or_else(|| PdfiumError::from("invalid PDFium handle result".to_owned()))
}
pub(crate) fn parse_handle_u32(value: &Value) -> Result<Option<u32>, PdfiumError> {
    parse_handle(value)?
        .map(|id| {
            u32::try_from(id).map_err(|_| PdfiumError::from("invalid PDFium handle".to_owned()))
        })
        .transpose()
}
fn read_le<const N: usize>(bytes: &[u8], at: usize, err: &str) -> Result<[u8; N], PdfiumError> {
    bytes
        .get(at..at + N)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| PdfiumError::from(err.to_owned()))
}
pub(crate) fn f32_le(bytes: &[u8], at: usize) -> Result<f64, PdfiumError> {
    Ok(f64::from(f32::from_le_bytes(read_le(
        bytes,
        at,
        "invalid PDFium float buffer",
    )?)))
}
pub(crate) fn f64_le(bytes: &[u8], at: usize) -> Result<f64, PdfiumError> {
    Ok(f64::from_le_bytes(read_le(
        bytes,
        at,
        "invalid PDFium double buffer",
    )?))
}
pub(crate) fn u32_le(bytes: &[u8], at: usize) -> Result<u32, PdfiumError> {
    Ok(u32::from_le_bytes(read_le(
        bytes,
        at,
        "invalid PDFium integer buffer",
    )?))
}
pub(crate) fn floats_le<const N: usize>(bytes: &[u8]) -> Result<[f64; N], PdfiumError> {
    if bytes.len() != N * 4 {
        return Err(PdfiumError::from("invalid PDFium float buffer".to_owned()));
    }
    let mut out = [0.0; N];
    for (slot, chunk) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *slot = f64::from(f32::from_le_bytes(*chunk));
    }
    Ok(out)
}
pub(crate) fn f32_le_at(bytes: &[u8], at: usize) -> f64 {
    f32::from_le_bytes(bytes[at..at + 4].try_into().expect("PDFium scratch buffer")) as f64
}
pub(crate) fn u32_le_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("PDFium scratch buffer"))
}
pub(crate) const IDENTITY_MATRIX: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
pub(crate) fn concat_matrix(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}
pub(crate) fn transform_rect(rect: [f64; 4], matrix: [f64; 6]) -> [f64; 4] {
    let mut result = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (x, y) in [
        (rect[0], rect[1]),
        (rect[2], rect[1]),
        (rect[0], rect[3]),
        (rect[2], rect[3]),
    ] {
        let px = matrix[0] * x + matrix[2] * y + matrix[4];
        let py = matrix[1] * x + matrix[3] * y + matrix[5];
        result[0] = jscompat::math_min(result[0], px);
        result[1] = jscompat::math_min(result[1], py);
        result[2] = jscompat::math_max(result[2], px);
        result[3] = jscompat::math_max(result[3], py);
    }
    result
}
pub(crate) fn rects_intersect(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0].min(a[2]) < b[0].max(b[2])
        && a[0].max(a[2]) > b[0].min(b[2])
        && a[1].min(a[3]) < b[1].max(b[3])
        && a[1].max(a[3]) > b[1].min(b[3])
}
pub(crate) fn finish_with<T, E>(
    result: Result<T, E>,
    cleanup: impl FnOnce() -> Result<(), E>,
) -> Result<T, E> {
    let cleaned = cleanup();
    match result {
        Err(error) => Err(error),
        Ok(value) => {
            cleaned?;
            Ok(value)
        }
    }
}

macro_rules! fpdf {
    (i64 $s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call_i64($name, &[$(serde_json::json!($arg)),*])
    };
    (f64 $s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call_f64($name, &[$(serde_json::json!($arg)),*])
    };
    (bool $s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call_bool($name, &[$(serde_json::json!($arg)),*])
    };
    (handle $s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call_handle($name, &[$(serde_json::json!($arg)),*])
    };
    (u32 $s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call_handle_u32($name, &[$(serde_json::json!($arg)),*])
    };
    ($s:expr, $name:expr $(, $arg:expr)* $(,)?) => {
        $s.call($name, &[$(serde_json::json!($arg)),*])
    };
}
pub(crate) use fpdf;

pub(crate) struct SessionTransport<E> {
    pub(crate) commands: Mutex<mpsc::Receiver<Value>>,
    pub(crate) results: mpsc::Sender<Result<Value, E>>,
    pub(crate) request_id: Mutex<Option<u64>>,
    pub(crate) cancel: CancelToken,
}
type Transport = SessionTransport<PdfiumError>;

pub(crate) fn exchange_session<E: From<String>>(
    commands: &mpsc::Sender<Value>,
    results: &mpsc::Receiver<Result<Value, E>>,
    cancel: &CancelToken,
    command: Value,
    label: &str,
    reject_cancelled_ok: bool,
) -> Result<Value, E> {
    if cancel.is_cancelled() {
        return Err(E::from(format!("{label} session cancelled")));
    }
    commands
        .send(command)
        .map_err(|_| E::from(format!("{label} session closed")))?;
    loop {
        match results.recv_timeout(Duration::from_millis(100)) {
            Ok(_) if reject_cancelled_ok && cancel.is_cancelled() => {
                return Err(E::from(format!("{label} session cancelled")));
            }
            Ok(value) => return value,
            Err(mpsc::RecvTimeoutError::Timeout) if !cancel.is_cancelled() => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(E::from(format!("{label} session cancelled")));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(E::from(format!("{label} session closed")));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn dispatch_session<E>(
    sessions: &Mutex<HashMap<u64, Arc<SessionTransport<E>>>>,
    expected_op: &str,
    label: &str,
    request_id: u64,
    operation: &str,
    input: &Value,
    original: &Value,
    cancel: &CancelToken,
    parse_error: impl FnOnce(&Value) -> E,
) -> Result<Value, String> {
    if operation != expected_op {
        return Err(format!("invalid {label} callback"));
    }
    let id = original
        .get("session")
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
        .ok_or_else(|| format!("invalid {label} session"))?;
    let transport = sessions
        .lock()
        .map_err(|_| format!("{label} session registry poisoned"))?
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("{label} session closed"))?;
    {
        let mut owner = transport
            .request_id
            .lock()
            .map_err(|_| format!("{label} session owner poisoned"))?;
        match *owner {
            Some(owner) if owner != request_id => {
                return Err(format!("{label} session belongs to another request"));
            }
            None => *owner = Some(request_id),
            _ => {}
        }
    }
    if let Some(response) = input.get("response") {
        let result = if let Some(error) = response.get("error") {
            Err(parse_error(error))
        } else {
            Ok(response
                .get("ok")
                .cloned()
                .ok_or_else(|| format!("invalid {label} response"))?)
        };
        transport
            .results
            .send(result)
            .map_err(|_| format!("{label} client closed"))?;
    }
    let receiver = transport
        .commands
        .lock()
        .map_err(|_| format!("{label} session queue poisoned"))?;
    loop {
        if cancel.is_cancelled() || transport.cancel.is_cancelled() {
            return Err(format!("{label} session cancelled"));
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(command) => return Ok(command),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(format!("{label} client closed"));
            }
        }
    }
}

pub(crate) fn close_session_request<E: From<String>>(
    sessions: &Mutex<HashMap<u64, Arc<SessionTransport<E>>>>,
    request_id: u64,
    label: &str,
) {
    if let Ok(sessions) = sessions.lock() {
        for transport in sessions.values() {
            if transport
                .request_id
                .lock()
                .ok()
                .is_some_and(|owner| *owner == Some(request_id))
            {
                transport.cancel.cancel();
                let _ = transport
                    .results
                    .send(Err(E::from(format!("{label} session closed"))));
            }
        }
    }
}

pub(crate) struct OpenedTransport<E> {
    pub(crate) id: u64,
    pub(crate) commands: mpsc::Sender<Value>,
    pub(crate) results: mpsc::Receiver<Result<Value, E>>,
    pub(crate) cancel: CancelToken,
    pub(crate) subscription: CancelSubscription,
}

pub(crate) type SessionRegistry<E> = LazyLock<Mutex<HashMap<u64, Arc<SessionTransport<E>>>>>;

pub(crate) fn open_session_transport<E: From<String> + Send + 'static>(
    next: &AtomicU64,
    sessions: &'static SessionRegistry<E>,
    service: &'static str,
    label: &str,
    cancel: CancelToken,
) -> Result<OpenedTransport<E>, E> {
    let internal = CancelToken::default();
    let forwarded = internal.clone();
    let subscription = cancel.on_cancel(move || forwarded.cancel());
    let id = next
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| E::from(format!("{label} session identities exhausted")))?;
    if id > MAX_ID {
        return Err(E::from(format!("{label} session identities exhausted")));
    }
    let (commands, receiver) = mpsc::channel();
    let (sender, results) = mpsc::channel();
    let transport = Arc::new(SessionTransport {
        commands: Mutex::new(receiver),
        results: sender.clone(),
        request_id: Mutex::new(None),
        cancel: internal.clone(),
    });
    sessions
        .lock()
        .map_err(|_| E::from(format!("{label} session registry poisoned")))?
        .insert(id, transport);
    let worker_cancel = internal.clone();
    std::thread::spawn(move || {
        let result = crate::engine_host::call_without_timeout_cancellable(
            service,
            &json!({"session":id}),
            &worker_cancel,
        );
        if let Err(error) = result {
            let _ = sender.send(Err(E::from(error.message)));
        }
        if let Ok(mut sessions) = sessions.lock() {
            sessions.remove(&id);
        }
    });
    Ok(OpenedTransport {
        id,
        commands,
        results,
        cancel: internal,
        subscription,
    })
}

pub(crate) struct PdfiumSession {
    id: u64,
    document: u64,
    commands: mpsc::Sender<Value>,
    results: mpsc::Receiver<Result<Value, PdfiumError>>,
    cancel: CancelToken,
    _subscription: CancelSubscription,
}
impl PdfiumSession {
    pub(crate) fn open(bytes: &[u8], password: Option<&str>) -> Result<Self, PdfiumError> {
        Self::open_with_cancel(bytes, password, CancelToken::default())
    }
    pub(crate) fn open_with_cancel(
        bytes: &[u8],
        password: Option<&str>,
        cancel: CancelToken,
    ) -> Result<Self, PdfiumError> {
        let t = open_session_transport(&NEXT, &SESSIONS, SERVICE, "PDFium", cancel)?;
        let mut session = Self {
            id: t.id,
            document: 0,
            commands: t.commands,
            results: t.results,
            cancel: t.cancel,
            _subscription: t.subscription,
        };
        let value = session.exchange(json!({"op":"open","bytes":{"type":"bytes","base64":base64::engine::general_purpose::STANDARD.encode(bytes)},"password":password}))?;
        session.document = value
            .get("ref")
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .ok_or_else(|| PdfiumError::from("invalid PDFium document handle".to_owned()))?;
        Ok(session)
    }
    pub(crate) fn document(&self) -> u64 {
        self.document
    }
    fn exchange(&mut self, command: Value) -> Result<Value, PdfiumError> {
        exchange_session(
            &self.commands,
            &self.results,
            &self.cancel,
            command,
            "PDFium",
            true,
        )
    }
    pub(crate) fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, PdfiumError> {
        self.exchange(json!({"op":"call","name":name,"args":args}))
    }
    pub(crate) fn call_f64(&mut self, name: &str, args: &[Value]) -> Result<f64, PdfiumError> {
        let value = self.call(name, args)?;
        read_number(&value).ok_or_else(|| PdfiumError::from(format!("invalid {name} result")))
    }
    pub(crate) fn call_i64(&mut self, name: &str, args: &[Value]) -> Result<i64, PdfiumError> {
        let value = self.call(name, args)?;
        parse_i64(&value)
    }
    pub(crate) fn call_bool(&mut self, name: &str, args: &[Value]) -> Result<bool, PdfiumError> {
        Ok(self.call_i64(name, args)? != 0)
    }
    pub(crate) fn call_handle(
        &mut self,
        name: &str,
        args: &[Value],
    ) -> Result<Option<u64>, PdfiumError> {
        let value = self.call(name, args)?;
        parse_handle(&value)
    }
    pub(crate) fn call_handle_u32(
        &mut self,
        name: &str,
        args: &[Value],
    ) -> Result<Option<u32>, PdfiumError> {
        let value = self.call(name, args)?;
        parse_handle_u32(&value)
    }
    fn with_buf<T, E: From<PdfiumError>>(
        &mut self,
        size: usize,
        f: impl FnOnce(&mut Self, u64) -> Result<T, E>,
    ) -> Result<T, E> {
        let buffer = self.alloc(size)?;
        let result = f(self, buffer);
        finish_with(result, || self.free(buffer).map_err(E::from))
    }
    pub(crate) fn with_buffer<T>(
        &mut self,
        size: usize,
        f: impl FnOnce(&mut Self, u64) -> Result<T, PdfiumError>,
    ) -> Result<T, PdfiumError> {
        self.with_buf(size, f)
    }
    pub(crate) fn with_buffer_str<T>(
        &mut self,
        size: usize,
        f: impl FnOnce(&mut Self, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_buf(size, f)
    }
    pub(crate) fn with_page<T>(
        &mut self,
        doc: u64,
        index: usize,
        f: impl FnOnce(&mut Self, u64) -> Result<T, PdfiumError>,
    ) -> Result<Option<T>, PdfiumError> {
        let Some(page) = self.call_handle("FPDF_LoadPage", &[ptr(doc), json!(index)])? else {
            return Ok(None);
        };
        let result = f(self, page);
        finish_with(result, || {
            self.call("FPDF_ClosePage", &[ptr(page)]).map(|_| ())
        })
        .map(Some)
    }
    pub(crate) fn obj_font_size(&mut self, obj: u64) -> Result<Option<f64>, PdfiumError> {
        self.with_buffer(4, |s, b| {
            if !fpdf!(bool s, "FPDFTextObj_GetFontSize", ptr(obj), ptr(b))? {
                return Ok(None);
            }
            Ok(Some(f32_le(&s.read(b, 0, 4)?, 0)?))
        })
    }
    pub(crate) fn load_font(
        &mut self,
        doc: u64,
        bytes: &[u8],
        truetype: bool,
    ) -> Result<Option<u64>, PdfiumError> {
        self.with_buffer(bytes.len(), |s, b| {
            s.write(b, 0, bytes)?;
            fpdf!(
                handle s, "FPDFText_LoadFont", ptr(doc), ptr(b), bytes.len(),
                if truetype { 2 } else { 1 }, 1
            )
        })
    }
    pub(crate) fn with_text_page<T>(
        &mut self,
        page: u64,
        f: impl FnOnce(&mut Self, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let text_page = fpdf!(handle self, "FPDFText_LoadPage", ptr(page))?
            .ok_or("could not load PDF text page")?;
        let result = f(self, text_page);
        finish_with(result, || {
            fpdf!(self, "FPDFText_ClosePage", ptr(text_page))?;
            Ok(())
        })
    }
    pub(crate) fn call_rect_4ptr_in(
        &mut self,
        name: &str,
        object: u64,
        buf: u64,
    ) -> Result<Option<[f64; 4]>, PdfiumError> {
        if !self.call_bool(
            name,
            &[
                ptr(object),
                ptr_at(buf, 0),
                ptr_at(buf, 4),
                ptr_at(buf, 8),
                ptr_at(buf, 12),
            ],
        )? {
            return Ok(None);
        }
        let bytes = self.read(buf, 0, 16)?;
        Ok(Some(floats_le(&bytes)?))
    }
    pub(crate) fn call_rect_4ptr(
        &mut self,
        name: &str,
        object: u64,
    ) -> Result<Option<[f64; 4]>, PdfiumError> {
        self.with_buffer(16, |s, buf| s.call_rect_4ptr_in(name, object, buf))
    }
    pub(crate) fn obj_bounds_in(
        &mut self,
        object: u64,
        buf: u64,
    ) -> Result<Option<[f64; 4]>, PdfiumError> {
        self.call_rect_4ptr_in("FPDFPageObj_GetBounds", object, buf)
    }
    pub(crate) fn obj_bounds(&mut self, object: u64) -> Result<Option<[f64; 4]>, PdfiumError> {
        self.call_rect_4ptr("FPDFPageObj_GetBounds", object)
    }
    pub(crate) fn obj_matrix_in(&mut self, object: u64, buf: u64) -> Result<[f64; 6], PdfiumError> {
        if !self.call_bool("FPDFPageObj_GetMatrix", &[ptr(object), ptr(buf)])? {
            return Ok(IDENTITY_MATRIX);
        }
        let bytes = self.read(buf, 0, 24)?;
        floats_le(&bytes)
    }
    pub(crate) fn obj_matrix(&mut self, object: u64) -> Result<[f64; 6], PdfiumError> {
        self.with_buffer(24, |s, buf| s.obj_matrix_in(object, buf))
    }
    pub(crate) fn set_obj_matrix_in(
        &mut self,
        object: u64,
        matrix: [f64; 6],
        buf: u64,
    ) -> Result<(), PdfiumError> {
        let mut bytes = [0u8; 24];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(matrix) {
            *chunk = (value as f32).to_le_bytes();
        }
        self.write(buf, 0, &bytes)?;
        self.call("FPDFPageObj_SetMatrix", &[ptr(object), ptr(buf)])?;
        Ok(())
    }
    pub(crate) fn set_obj_matrix(
        &mut self,
        object: u64,
        matrix: [f64; 6],
    ) -> Result<(), PdfiumError> {
        self.with_buffer(24, |s, buf| s.set_obj_matrix_in(object, matrix, buf))
    }
    pub(crate) fn set_text(&mut self, object: u64, value: &str) -> Result<bool, PdfiumError> {
        let bytes: Vec<u8> = value
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        self.with_buffer(bytes.len(), |s, buf| {
            s.write(buf, 0, &bytes)?;
            s.call_bool("FPDFText_SetText", &[ptr(object), ptr(buf)])
        })
    }
    pub(crate) fn obj_rgba_in(
        &mut self,
        name: &str,
        object: u64,
        buf: u64,
    ) -> Result<Option<[u32; 4]>, PdfiumError> {
        if !self.call_bool(
            name,
            &[
                ptr(object),
                ptr_at(buf, 0),
                ptr_at(buf, 4),
                ptr_at(buf, 8),
                ptr_at(buf, 12),
            ],
        )? {
            return Ok(None);
        }
        let bytes = self.read(buf, 0, 16)?;
        Ok(Some([
            u32_le(&bytes, 0)?,
            u32_le(&bytes, 4)?,
            u32_le(&bytes, 8)?,
            u32_le(&bytes, 12)?,
        ]))
    }
    pub(crate) fn obj_rgba(
        &mut self,
        name: &str,
        object: u64,
    ) -> Result<Option<[u32; 4]>, PdfiumError> {
        self.with_buffer(16, |s, buf| s.obj_rgba_in(name, object, buf))
    }
    pub(crate) fn read_utf16le(
        &mut self,
        buf: u64,
        byte_len: usize,
    ) -> Result<String, PdfiumError> {
        let bytes = self.read(buf, 0, byte_len)?;
        let mut units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }
    pub(crate) fn finish_close<T>(
        &mut self,
        result: Result<T, PdfiumError>,
        op: &str,
        handle: u64,
    ) -> Result<T, PdfiumError> {
        finish_with(result, || self.call(op, &[ptr(handle)]).map(|_| ()))
    }
    pub(crate) fn supports_all(&mut self, names: &[&str]) -> Result<bool, PdfiumError> {
        for name in names {
            if !self.supports(name)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub(crate) fn utf16_call(&mut self, name: &str, args: &[Value]) -> Result<String, PdfiumError> {
        let mut query = args.to_vec();
        query.extend([json!(0), json!(0)]);
        let len = self.call_f64(name, &query)? as usize;
        if len <= 2 {
            return Ok(String::new());
        }
        self.with_buffer(len, |s, buf| {
            let mut read = args.to_vec();
            read.extend([ptr(buf), json!(len)]);
            s.call_f64(name, &read)?;
            s.read_utf16le(buf, len)
        })
    }
    pub(crate) fn annot_string(&mut self, annot: u64, key: &str) -> Result<String, PdfiumError> {
        self.with_buffer(key.len() + 1, |s, buf| {
            let mut bytes = key.as_bytes().to_vec();
            bytes.push(0);
            s.write(buf, 0, &bytes)?;
            s.utf16_call("FPDFAnnot_GetStringValue", &[ptr(annot), ptr(buf)])
        })
    }
    pub(crate) fn annot_rect(&mut self, annot: u64) -> Result<Option<[f64; 4]>, PdfiumError> {
        self.with_buffer(16, |s, buf| {
            if !s.call_bool("FPDFAnnot_GetRect", &[ptr(annot), ptr(buf)])? {
                return Ok(None);
            }
            let bytes = s.read(buf, 0, 16)?;
            Ok(Some(floats_le(&bytes)?))
        })
    }
    pub(crate) fn transform_obj(
        &mut self,
        object: u64,
        matrix: [f64; 6],
    ) -> Result<(), PdfiumError> {
        let mut args = vec![ptr(object)];
        args.extend(matrix.into_iter().map(wire_number));
        self.call("FPDFPageObj_Transform", &args)?;
        Ok(())
    }
    pub(crate) fn save_as_copy(&mut self) -> Result<Vec<u8>, PdfiumError> {
        let document = self.document();
        self.save_doc_as_copy(document)
    }
    pub(crate) fn save_doc_as_copy(&mut self, document: u64) -> Result<Vec<u8>, PdfiumError> {
        let writer = self
            .call_handle("PDFiumExt_OpenFileWriter", &[])?
            .ok_or_else(|| PdfiumError::from("PDFium could not create a file writer".to_owned()))?;
        let result = (|| {
            if !self.call_bool("PDFiumExt_SaveAsCopy", &[ptr(document), ptr(writer)])? {
                return Err(PdfiumError::from(
                    "PDFium could not save the document".to_owned(),
                ));
            }
            let size =
                usize::try_from(self.call_i64("PDFiumExt_GetFileWriterSize", &[ptr(writer)])?)
                    .map_err(|_| PdfiumError::from("invalid PDF writer size".to_owned()))?;
            self.with_buffer(size, |s, buf| {
                s.call(
                    "PDFiumExt_GetFileWriterData",
                    &[ptr(writer), ptr(buf), json!(size)],
                )?;
                s.read(buf, 0, size)
            })
        })();
        self.finish_close(result, "PDFiumExt_CloseFileWriter", writer)
    }
    pub(crate) fn batch(
        &mut self,
        calls: &[(&str, Vec<Value>)],
    ) -> Result<Vec<Value>, PdfiumError> {
        let commands: Vec<_> = calls
            .iter()
            .map(|(name, args)| json!({"name":name,"args":args}))
            .collect();
        self.exchange(json!({"op":"batch","calls":commands}))?
            .as_array()
            .cloned()
            .ok_or_else(|| PdfiumError::from("invalid PDFium batch response".to_owned()))
    }
    pub(crate) fn supports(&mut self, name: &str) -> Result<bool, PdfiumError> {
        self.exchange(json!({"op":"supports","name":name}))?
            .as_bool()
            .ok_or_else(|| PdfiumError::from("invalid PDFium capability response".to_owned()))
    }
    pub(crate) fn alloc(&mut self, size: usize) -> Result<u64, PdfiumError> {
        self.exchange(json!({"op":"alloc","size":size}))?
            .get("ref")
            .and_then(Value::as_u64)
            .ok_or_else(|| PdfiumError::from("invalid PDFium buffer handle".to_owned()))
    }
    pub(crate) fn read(
        &mut self,
        buffer: u64,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, PdfiumError> {
        let value = self.exchange(json!({"op":"read","ref":buffer,"offset":offset,"len":len}))?;
        if value.get("type").and_then(Value::as_str) != Some("bytes") {
            return Err(PdfiumError::from("invalid PDFium byte response".to_owned()));
        }
        let bytes = value
            .get("base64")
            .and_then(Value::as_str)
            .ok_or_else(|| PdfiumError::from("invalid PDFium byte response".to_owned()))?;
        base64::engine::general_purpose::STANDARD
            .decode(bytes)
            .map_err(|e| PdfiumError::from(e.to_string()))
    }
    pub(crate) fn write(
        &mut self,
        buffer: u64,
        offset: usize,
        bytes: &[u8],
    ) -> Result<(), PdfiumError> {
        self.exchange(json!({"op":"write","ref":buffer,"offset":offset,"bytes":{"type":"bytes","base64":base64::engine::general_purpose::STANDARD.encode(bytes)}}))?;
        Ok(())
    }
    pub(crate) fn free(&mut self, buffer: u64) -> Result<(), PdfiumError> {
        self.exchange(json!({"op":"free","ref":buffer}))?;
        Ok(())
    }
}

pub(crate) fn render_page_png(
    bytes: &[u8],
    password: Option<&str>,
    page_index: usize,
    scale: f64,
    cancel: &CancelToken,
) -> Result<Option<Vec<u8>>, PdfiumError> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    if !scale.is_finite() || scale <= 0.0 || page_index as u128 > MAX_ID as u128 {
        return Err(PdfiumError::from("invalid PDFium page or scale".to_owned()));
    }
    let mut session = PdfiumSession::open_with_cancel(bytes, password, cancel.clone())?;
    let Some(page_id) =
        fpdf!(handle session, "FPDF_LoadPage", ptr(session.document()), page_index)?
    else {
        return Ok(None);
    };
    let width = fpdf!(f64 session, "FPDF_GetPageWidthF", ptr(page_id))?;
    let height = fpdf!(f64 session, "FPDF_GetPageHeightF", ptr(page_id))?;
    let (w, h) = ((width * scale).ceil(), (height * scale).ceil());
    if !w.is_finite()
        || !h.is_finite()
        || w < 1.0
        || h < 1.0
        || w > 32768.0
        || h > 32768.0
        || w * h > 67_108_864.0
    {
        return Err(PdfiumError::from(
            "invalid PDFium render dimensions".to_owned(),
        ));
    }
    let (w, h) = (w as u32, h as u32);
    let Some(bitmap_id) = fpdf!(handle session, "FPDFBitmap_Create", w, h, 1)? else {
        return Ok(None);
    };
    fpdf!(
        session,
        "FPDFBitmap_FillRect",
        ptr(bitmap_id),
        0,
        0,
        w,
        h,
        u32::MAX
    )?;
    fpdf!(
        session,
        "FPDF_RenderPageBitmap",
        ptr(bitmap_id),
        ptr(page_id),
        0,
        0,
        w,
        h,
        0,
        0
    )?;
    let stride = fpdf!(session, "FPDFBitmap_GetStride", ptr(bitmap_id))?
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| PdfiumError::from("invalid PDFium bitmap stride".to_owned()))?;
    let format = fpdf!(session, "FPDFBitmap_GetFormat", ptr(bitmap_id))?
        .as_u64()
        .ok_or_else(|| PdfiumError::from("invalid PDFium bitmap format".to_owned()))?;
    let memory = fpdf!(handle session, "FPDFBitmap_GetBuffer", ptr(bitmap_id))?
        .ok_or_else(|| PdfiumError::from("invalid PDFium bitmap buffer".to_owned()))?;
    let len = stride
        .checked_mul(h as usize)
        .ok_or_else(|| PdfiumError::from("invalid PDFium bitmap length".to_owned()))?;
    let pixels = session.read(memory, 0, len)?;
    let channels = match format {
        1 => 1,
        2 => 3,
        3 | 4 => 4,
        _ => {
            return Err(PdfiumError::from(
                "unsupported PDFium bitmap format".to_owned(),
            ));
        }
    };
    if stride < (w as usize) * channels {
        return Err(PdfiumError::from("invalid PDFium bitmap stride".to_owned()));
    }
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for row in pixels.chunks_exact(stride) {
        if cancel.is_cancelled() {
            return Err(PdfiumError::from("PDFium session cancelled".to_owned()));
        }
        for pixel in row[..(w as usize) * channels].chunks_exact(channels) {
            match format {
                1 => rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], 255]),
                2 | 3 => rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]),
                4 => rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]),
                _ => unreachable!(),
            }
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, w, h, ExtendedColorType::Rgba8)
        .map_err(|e| PdfiumError::from(e.to_string()))?;
    Ok(Some(png))
}
impl Drop for PdfiumSession {
    fn drop(&mut self) {
        if self.commands.send(json!({"op":"close"})).is_ok() {
            let cancel = self.cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                cancel.cancel();
            });
        } else {
            self.cancel.cancel();
        }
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
        "pdfium.next",
        "PDFium",
        request_id,
        operation,
        input,
        original,
        cancel,
        |error| PdfiumError {
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("PDFium operation failed")
                .to_owned(),
            code: error
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
        },
    )
}
pub(crate) fn close_request(request_id: u64) {
    close_session_request(&SESSIONS, request_id, "PDFium");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callbacks_bind_one_request_and_deliver_typed_response() {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = mpsc::channel();
        let (result_send, result_receive) = mpsc::channel();
        let transport = Arc::new(Transport {
            commands: Mutex::new(receive),
            results: result_send,
            request_id: Mutex::new(None),
            cancel: CancelToken::default(),
        });
        SESSIONS.lock().unwrap().insert(id, transport);
        send.send(json!({"op":"alloc","size":16})).unwrap();
        let cancel = CancelToken::default();
        assert_eq!(
            dispatch(
                91,
                "pdfium.next",
                &json!({}),
                &json!({"session":id}),
                &cancel
            )
            .unwrap(),
            json!({"op":"alloc","size":16})
        );
        send.send(json!({"op":"close"})).unwrap();
        assert_eq!(
            dispatch(
                91,
                "pdfium.next",
                &json!({"response":{"ok":{"ref":7}}}),
                &json!({"session":id}),
                &cancel
            )
            .unwrap(),
            json!({"op":"close"})
        );
        assert_eq!(result_receive.recv().unwrap().unwrap(), json!({"ref":7}));
        assert!(
            dispatch(
                92,
                "pdfium.next",
                &json!({}),
                &json!({"session":id}),
                &cancel
            )
            .unwrap_err()
            .contains("another request")
        );
        SESSIONS.lock().unwrap().remove(&id);
    }
    fn test_session() -> (
        PdfiumSession,
        CancelToken,
        mpsc::Receiver<Value>,
        mpsc::Sender<Result<Value, PdfiumError>>,
    ) {
        let external = CancelToken::default();
        let internal = CancelToken::default();
        let forwarded = internal.clone();
        let subscription = external.on_cancel(move || forwarded.cancel());
        let (send, receive) = mpsc::channel();
        let (result, results) = mpsc::channel();
        let session = PdfiumSession {
            id: 0,
            document: 0,
            commands: send,
            results,
            cancel: internal,
            _subscription: subscription,
        };
        (session, external, receive, result)
    }
    #[test]
    fn cancellation_is_forwarded_without_cancelling_caller_on_drop() {
        let (session, external, _receive, _result) = test_session();
        drop(session);
        assert!(!external.is_cancelled());
    }
    #[test]
    fn cancellation_rejects_an_outstanding_exchange() {
        let (mut session, external, receive, result) = test_session();
        let thread = std::thread::spawn(move || session.exchange(json!({"op":"alloc","size":4})));
        assert_eq!(receive.recv().unwrap(), json!({"op":"alloc","size":4}));
        external.cancel();
        let _ = result.send(Ok(json!({"ref":7})));
        assert!(
            thread
                .join()
                .unwrap()
                .unwrap_err()
                .message
                .contains("cancelled")
        );
    }
    #[test]
    fn numeric_wire_preserves_special_values() {
        assert!(read_number(&wire_number(f64::NAN)).unwrap().is_nan());
        assert_eq!(
            read_number(&wire_number(f64::INFINITY)),
            Some(f64::INFINITY)
        );
        assert!(read_number(&wire_number(-0.0)).unwrap().is_sign_negative());
    }
}
