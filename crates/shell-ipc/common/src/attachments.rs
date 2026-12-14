//! Shared AI chat attachment helpers (`attachable.ts` constants, file stat/collect,
//! pasted image saving/pruning, 8-entry text cache, UTF-16 paged text responses,
//! image data-URL responses, and localized strings) across D1 and D2 editors.

use std::fs;
use std::path::Path;

use jscompat::node_path::host::{basename, join};
use jscompat::{JsObject, JsonValue, slice_utf16};
use main_core::node_fs::{namespaced, node_error};
use main_core::packages::i18n::Lang;
use main_core::shell::recent_files::StatInfo;
use shell_contract::{BytesKind, IpcError, IpcValue};

use crate::value::{IntoIpc, as_bytes, as_str, obj, thrown};

/// `ATTACHABLE_EXTS`, in the exact order shown in file picker filters.
pub const ATTACHABLE_EXTS: [&str; 49] = [
    "txt",
    "md",
    "markdown",
    "csv",
    "tsv",
    "json",
    "yaml",
    "yml",
    "xml",
    "html",
    "htm",
    "log",
    "js",
    "ts",
    "tsx",
    "jsx",
    "py",
    "java",
    "c",
    "h",
    "cpp",
    "go",
    "rs",
    "rb",
    "sh",
    "sql",
    "css",
    "doc",
    "docx",
    "odt",
    "pdf",
    "pptx",
    "ppt",
    "xlsx",
    "xlsm",
    "xls",
    "xmind",
    "hwp",
    "hwpx",
    "epub",
    "drawio",
    "dio",
    "drawio.svg",
    "drawio.png",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
];

pub const IMAGE_EXTS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
pub const SIZE_FREE_EXTS: [&str; 9] = [
    "docx", "pptx", "xlsx", "xlsm", "hwpx", "odt", "epub", "xmind", "pdf",
];

pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
pub const IMAGE_MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const READ_MAX_CHARS: f64 = 48_000.0;
pub const TEXT_CACHE_SIZE: usize = 8;
pub const WEEK_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;

pub fn is_attachable(ext: &str) -> bool {
    ATTACHABLE_EXTS.contains(&ext)
}

pub fn is_image(ext: &str) -> bool {
    IMAGE_EXTS.contains(&ext)
}

pub fn attachable_max_bytes(ext: &str) -> f64 {
    let clean = ext.strip_prefix('.').unwrap_or(ext).to_lowercase();
    if is_image(&clean) {
        IMAGE_MAX_BYTES as f64
    } else if SIZE_FREE_EXTS.contains(&clean.as_str()) {
        f64::INFINITY
    } else {
        MAX_BYTES as f64
    }
}

pub fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

pub fn diagram_picture_ext_of_name(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    if name.ends_with(".drawio.svg") {
        Some("drawio.svg")
    } else if name.ends_with(".drawio.png") {
        Some("drawio.png")
    } else {
        None
    }
}

pub fn ext_of(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_lowercase())
}

/// Localized attachment UI & error strings (`ATTACH_STRINGS`).
pub fn tm(lang: Lang, key: &str) -> &'static str {
    let ko = lang == Lang::Ko;
    match key {
        "dlgAddAttachment" if ko => "첨부 파일 추가",
        "dlgAddAttachment" => "Add Attachments",
        "filterSupported" if ko => "지원되는 파일",
        "filterSupported" => "Supported Files",
        "filterAll" if ko => "모든 파일",
        "filterAll" => "All Files",
        "errUnsupportedExt" if ko => ".{ext} 형식은 지원되지 않습니다",
        "errUnsupportedExt" => ".{ext} files are not supported",
        "errNotFile" if ko => "파일이 아닙니다",
        "errNotFile" => "not a file",
        "errTooLarge" if ko => "{mb}MB 제한을 초과했습니다",
        "errTooLarge" => "exceeds the {mb}MB limit",
        "errImageTooLarge" if ko => "이미지가 5MB 제한을 초과했습니다",
        "errImageTooLarge" => "image exceeds the 5MB limit",
        "errUnreadable" if ko => "읽을 수 없습니다",
        "errUnreadable" => "cannot be read",
        "errFileTooLarge" if ko => "파일이 크기 제한을 초과했습니다",
        "errFileTooLarge" => "File exceeds the size limit",
        "errParseFailed" if ko => "파일을 분석하지 못했습니다",
        "errParseFailed" => "Failed to parse file",
        "errImageNoText" if ko => {
            "이미지 첨부 파일은 텍스트를 제공하지 않으며, 이미지 형태로 사용자 메시지와 함께 전송되므로 이미지를 직접 확인하면 됩니다"
        }
        "errImageNoText" => {
            "Image attachments have no text; the image is sent along with the user message"
        }
        "errNotImage" if ko => "지원되지 않는 이미지 형식입니다",
        "errNotImage" => "not a supported image type",
        _ => "",
    }
}

/// `Math.max(1, Math.round(bytes / 1024 / 1024))`: a size limit as the shared
/// attachment service (`@seuoffice/electron-utils/ai-attachments`) names it
pub fn limit_mb(bytes: f64) -> f64 {
    let mb = jscompat::math_round(bytes / 1024.0 / 1024.0);
    if mb.is_nan() { mb } else { mb.max(1.0) }
}

/// The shared attachment service's `tm('errTooLarge', { mb })` for a file
/// over a limit of `max_bytes`.
pub fn too_large_for(lang: Lang, max_bytes: f64) -> String {
    let mb = jscompat::number_to_string(limit_mb(max_bytes));
    tm(lang, "errTooLarge").replace("{mb}", &mb)
}

/// The shared attachment service's `tm('errImageTooLarge', { mb: imageMaxMb })`
/// for a picture over a limit of `image_max_bytes`. [`tm`]'s own
/// `errImageTooLarge` is the editors' older text, which names 5 MB whatever
/// the limit.
pub fn image_too_large(lang: Lang, image_max_bytes: f64) -> String {
    let template = if lang == Lang::Ko {
        "이미지가 {mb}MB 제한을 초과했습니다"
    } else {
        "image exceeds the {mb}MB limit"
    };
    template.replace(
        "{mb}",
        &jscompat::number_to_string(limit_mb(image_max_bytes)),
    )
}

thread_local! {
    /// `Symbol.for('seuoffice.ai-attachments-pasted-seq')`: the shared
    /// attachment service numbers pasted pictures once for the whole process,
    /// whichever editor took them. The handlers run on the shell's one core
    /// thread, so the count lives there (and starts over with a new one).
    static SHARED_PASTED_SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `nextPastedImageSeq()` of the shared attachment service
pub fn next_shared_pasted_seq() -> u64 {
    SHARED_PASTED_SEQ.with(|seq| {
        let next = seq.get() + 1;
        seq.set(next);
        next
    })
}

/// 8-slot insertion-ordered text cache keyed by `(path, mtimeMs:size)`.
#[derive(Default)]
pub struct TextCache {
    entries: Vec<(String, String, String)>,
}

impl TextCache {
    pub fn get(&self, path: &str, stamp: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(p, s, _)| p == path && s == stamp)
            .map(|(_, _, text)| text.clone())
    }

    /// [`Self::get`] as the shared attachment service's cache answers: a hit
    /// becomes the most recent entry, the last to be dropped.
    pub fn get_recent(&mut self, path: &str, stamp: &str) -> Option<String> {
        let at = self
            .entries
            .iter()
            .position(|(p, s, _)| p == path && s == stamp)?;
        let entry = self.entries.remove(at);
        let text = entry.2.clone();
        self.entries.push(entry);
        Some(text)
    }

    pub fn put(&mut self, path: &str, stamp: String, text: String) {
        match self.entries.iter_mut().find(|(p, _, _)| p == path) {
            Some(entry) => *entry = (path.to_owned(), stamp, text),
            None => self.entries.push((path.to_owned(), stamp, text)),
        }
        if self.entries.len() > TEXT_CACHE_SIZE {
            self.entries.remove(0);
        }
    }
}

/// Shared mutable attachment state per editor instance.
#[derive(Default)]
pub struct AttachState {
    pub text_cache: TextCache,
    pub pasted_seq: u64,
    pub pasted_pruned: bool,
}

/// JavaScript `Number(v)`. An array or a `Uint8Array` is the number its
/// `String(v)` spells: `Number([])` is 0, `Number([2])` is 2.
pub fn js_number(v: &IpcValue) -> f64 {
    match v {
        IpcValue::Number(n) => *n,
        IpcValue::Null => 0.0,
        IpcValue::Bool(b) => f64::from(u8::from(*b)),
        IpcValue::String(s) => jscompat::to_number(s),
        IpcValue::Date(ms) => *ms,
        IpcValue::Array(_) | IpcValue::Bytes(BytesKind::Uint8Array, _) => {
            jscompat::to_number(&js_string_of_element(v))
        }
        IpcValue::Undefined | IpcValue::Bytes(BytesKind::ArrayBuffer, _) | IpcValue::Object(_) => {
            f64::NAN
        }
    }
}

/// `String(v)` of a value as `Array.prototype.join` spells it (null and
/// undefined are empty); a date's spelling is never a number, so a stand-in
/// does for it.
fn js_string_of_element(v: &IpcValue) -> String {
    match v {
        IpcValue::Undefined | IpcValue::Null => String::new(),
        IpcValue::Bool(b) => b.to_string(),
        IpcValue::Number(n) => jscompat::number_to_string(*n),
        IpcValue::String(s) => s.clone(),
        IpcValue::Date(_) => "Invalid Date".to_owned(),
        IpcValue::Array(items) => items
            .iter()
            .map(js_string_of_element)
            .collect::<Vec<_>>()
            .join(","),
        IpcValue::Bytes(BytesKind::Uint8Array, bytes) => bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(","),
        IpcValue::Bytes(BytesKind::ArrayBuffer, _) => "[object ArrayBuffer]".to_owned(),
        IpcValue::Object(_) => "[object Object]".to_owned(),
    }
}

/// JavaScript `Math.floor(n) || fallback`.
pub fn floor_or(n: f64, fallback: f64) -> f64 {
    let n = n.floor();
    if n == 0.0 || n.is_nan() { fallback } else { n }
}

pub fn read_error(error: impl Into<String>) -> IpcValue {
    obj([("ok", false.into_ipc()), ("error", error.into().into_ipc())])
}

pub fn rejected(reason: &str) -> IpcValue {
    obj([
        ("accepted", IpcValue::Array(Vec::new())),
        ("rejected", vec![reason.into_ipc()].into_ipc()),
    ])
}

/// Build the `JsObject` options passed to `show_open_dialog_with_memory`.
pub fn pick_dialog_options(lang: Lang) -> JsObject<JsonValue> {
    let strings = |items: &[&str]| {
        JsonValue::Array(
            items
                .iter()
                .map(|s| JsonValue::String((*s).into()))
                .collect(),
        )
    };
    let filter = |name: &str, exts: &[&str]| {
        let mut obj = JsObject::new();
        obj.set("name", JsonValue::String(name.into()));
        obj.set("extensions", strings(exts));
        JsonValue::Object(obj)
    };
    let mut options = JsObject::new();
    options.set(
        "title",
        JsonValue::String(tm(lang, "dlgAddAttachment").into()),
    );
    options.set(
        "filters",
        JsonValue::Array(vec![
            filter(tm(lang, "filterSupported"), &ATTACHABLE_EXTS),
            filter(tm(lang, "filterAll"), &["*"]),
        ]),
    );
    options.set("properties", strings(&["openFile", "multiSelections"]));
    options
}

/// Validate and stat one attachment path, resolving diagram picture extensions via `diagram_ext`.
pub fn stat_attachment(
    path: &str,
    lang: Lang,
    diagram_ext: impl FnOnce(&str) -> Option<&'static str>,
) -> Result<IpcValue, String> {
    let name = basename(path, None);
    let ext = diagram_ext(path).map_or_else(|| ext_of(&name), str::to_owned);
    if !is_attachable(&ext) {
        return Err(format!(
            "{name}: {}",
            tm(lang, "errUnsupportedExt").replace("{ext}", &ext)
        ));
    }
    let Ok(meta) = fs::metadata(namespaced(path)) else {
        return Err(format!("{name}: {}", tm(lang, "errUnreadable")));
    };
    if !meta.is_file() {
        return Err(format!("{name}: {}", tm(lang, "errNotFile")));
    }
    let size = meta.len() as f64;
    if !is_image(&ext) && size > attachable_max_bytes(&ext) {
        let mb = (MAX_BYTES / 1024 / 1024).to_string();
        return Err(format!(
            "{name}: {}",
            tm(lang, "errTooLarge").replace("{mb}", &mb)
        ));
    }
    if is_image(&ext) && size > IMAGE_MAX_BYTES as f64 {
        return Err(format!("{name}: {}", tm(lang, "errImageTooLarge")));
    }
    Ok(obj([
        ("path", path.into_ipc()),
        ("name", name.into_ipc()),
        ("ext", ext.into_ipc()),
        ("sizeBytes", size.into_ipc()),
    ]))
}

/// Stat a list of IPC path values into `{accepted, rejected}`.
pub fn collect_attachments(
    paths: &[IpcValue],
    lang: Lang,
    mut diagram_ext: impl FnMut(&str) -> Option<&'static str>,
) -> IpcValue {
    let mut accepted = Vec::new();
    let mut rejected_items = Vec::new();
    for path in paths {
        let Some(path) = as_str(path).filter(|p| !p.is_empty()) else {
            continue;
        };
        match stat_attachment(path, lang, |p| diagram_ext(p)) {
            Ok(meta) => accepted.push(meta),
            Err(error) => rejected_items.push(error.into_ipc()),
        }
    }
    obj([
        ("accepted", IpcValue::Array(accepted)),
        ("rejected", IpcValue::Array(rejected_items)),
    ])
}

/// Outcome of [`save_pasted_image`].
pub enum PastedImage {
    Saved(String),
    TooLarge,
    NotImage,
}

/// Prune pasted images older than 7 days from `dir`, once per state instance.
pub fn prune_pasted_images(state: &mut AttachState, dir: &str, now_ms: f64) {
    if state.pasted_pruned {
        return;
    }
    state.pasted_pruned = true;
    let cutoff = now_ms - WEEK_MS;
    let Ok(entries) = fs::read_dir(namespaced(dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = fs::metadata(&path)
            && StatInfo::of(&meta).mtime_ms < cutoff
        {
            let _ = fs::remove_file(&path);
        }
    }
}

/// The editor's own count of pasted pictures (`++pastedImageSeq`)
pub fn own_pasted_seq(state: &mut AttachState) -> u64 {
    state.pasted_seq += 1;
    state.pasted_seq
}

/// The shared attachment service's count, kept for the whole process
/// ([`next_shared_pasted_seq`]); `state`'s own is left as it is.
pub fn shared_pasted_seq(_state: &mut AttachState) -> u64 {
    next_shared_pasted_seq()
}

/// Validate and save a pasted image under `<temp_dir>/seuoffice-pasted`,
/// numbered by `next_seq` ([`own_pasted_seq`] or [`shared_pasted_seq`]).
pub fn save_pasted_image(
    state: &mut AttachState,
    temp_dir: &Path,
    now_ms: f64,
    data: &IpcValue,
    ext: &IpcValue,
    next_seq: impl FnOnce(&mut AttachState) -> u64,
) -> Result<PastedImage, IpcError> {
    let clean = as_str(ext).map(str::to_lowercase).unwrap_or_default();
    if !is_image(&clean) {
        return Ok(PastedImage::NotImage);
    }
    let Some(bytes) = as_bytes(data).filter(|b| !b.is_empty()) else {
        return Ok(PastedImage::NotImage);
    };
    if bytes.len() as u64 > IMAGE_MAX_BYTES {
        return Ok(PastedImage::TooLarge);
    }
    let dir = join(&[&temp_dir.to_string_lossy(), "seuoffice-pasted"]);
    fs::create_dir_all(namespaced(&dir))
        .map_err(|e| thrown(node_error(&e, "mkdir", &dir).message))?;
    prune_pasted_images(state, &dir, now_ms);
    let iso = jscompat::to_iso_string(now_ms).unwrap_or_default();
    let stamp = iso
        .chars()
        .take(19)
        .filter(|c| *c != '-' && *c != ':')
        .collect::<String>()
        .replacen('T', "-", 1);
    let seq = next_seq(state);
    let path = join(&[&dir, &format!("pasted-{stamp}-{seq}.{clean}")]);
    fs::write(namespaced(&path), bytes)
        .map_err(|e| thrown(node_error(&e, "open", &path).message))?;
    Ok(PastedImage::Saved(path))
}

/// Format a UTF-16 paged text response `{ok: true, name, totalChars, offset, text}`.
pub fn format_text_page(name: &str, text: &str, offset: f64, max_chars: f64) -> IpcValue {
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = floor_or(offset, 0.0).max(0.0);
    let size = floor_or(max_chars, 1.0).clamp(1.0, READ_MAX_CHARS);
    let at = start.min(units.len() as f64) as usize;
    let end = (start + size).min(units.len() as f64) as usize;
    let page = slice_utf16(text, at as f64, Some(end as f64));
    obj([
        ("ok", true.into_ipc()),
        ("name", name.into_ipc()),
        ("totalChars", (units.len() as f64).into_ipc()),
        ("offset", start.into_ipc()),
        ("text", page.into_ipc()),
    ])
}

/// Read an image attachment as `{ok: true, name, mimeType, base64}` (or `{ok: false, error}`).
pub fn read_image_file(
    path: &str,
    lang: Lang,
    diagram_ext: impl FnOnce(&str) -> Option<&'static str>,
) -> IpcValue {
    let name = basename(path, None);
    let ext = diagram_ext(path).map_or_else(|| ext_of(&name), str::to_owned);
    let Some(mime) = image_mime(&ext) else {
        return read_error(tm(lang, "errNotImage"));
    };
    let Ok(meta) = fs::metadata(namespaced(path)) else {
        return read_error(tm(lang, "errUnreadable"));
    };
    if !meta.is_file() {
        return read_error(tm(lang, "errNotFile"));
    }
    if meta.len() > IMAGE_MAX_BYTES {
        return read_error(tm(lang, "errImageTooLarge"));
    }
    let Ok(bytes) = fs::read(namespaced(path)) else {
        return read_error(tm(lang, "errUnreadable"));
    };
    obj([
        ("ok", true.into_ipc()),
        ("name", name.into_ipc()),
        ("mimeType", mime.into_ipc()),
        ("base64", jscompat::base64(&bytes).into_ipc()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(x: f64) -> IpcValue {
        IpcValue::Number(x)
    }

    fn s(text: &str) -> IpcValue {
        IpcValue::String(text.to_owned())
    }

    #[test]
    fn js_number_reads_an_array_as_the_number_its_string_spells() {
        assert_eq!(js_number(&IpcValue::Array(vec![])), 0.0);
        assert_eq!(js_number(&IpcValue::Array(vec![n(2.0)])), 2.0);
        assert_eq!(js_number(&IpcValue::Array(vec![s(" 3 ")])), 3.0);
        assert_eq!(js_number(&IpcValue::Array(vec![IpcValue::Null])), 0.0);
        assert_eq!(
            js_number(&IpcValue::Array(vec![IpcValue::Array(vec![n(4.0)])])),
            4.0
        );
        assert!(js_number(&IpcValue::Array(vec![n(1.0), n(2.0)])).is_nan());
        assert!(js_number(&IpcValue::Array(vec![IpcValue::Bool(true)])).is_nan());
        // `String([-0])` is "0"
        assert!(js_number(&IpcValue::Array(vec![n(-0.0)])).is_sign_positive());
        assert_eq!(
            js_number(&IpcValue::Bytes(BytesKind::Uint8Array, vec![7])),
            7.0
        );
        assert!(js_number(&IpcValue::Bytes(BytesKind::ArrayBuffer, vec![7])).is_nan());
        assert!(js_number(&IpcValue::Object(Vec::new())).is_nan());
        assert!(js_number(&IpcValue::Undefined).is_nan());
    }

    #[test]
    fn a_limit_is_named_in_whole_megabytes_and_never_below_one() {
        assert_eq!(limit_mb(50.0 * 1024.0 * 1024.0), 50.0);
        assert_eq!(limit_mb(1.0), 1.0);
        assert_eq!(limit_mb(2.5 * 1024.0 * 1024.0), 3.0);
        assert_eq!(
            image_too_large(Lang::En, 5.0 * 1024.0 * 1024.0),
            tm(Lang::En, "errImageTooLarge")
        );
        assert_eq!(
            image_too_large(Lang::Ko, 5.0 * 1024.0 * 1024.0),
            tm(Lang::Ko, "errImageTooLarge")
        );
        assert_eq!(
            image_too_large(Lang::En, 10.0),
            "image exceeds the 1MB limit"
        );
        assert_eq!(too_large_for(Lang::En, 10.0), "exceeds the 1MB limit");
    }

    #[test]
    fn a_cache_hit_is_the_last_entry_dropped() {
        let mut cache = TextCache::default();
        for i in 0..TEXT_CACHE_SIZE {
            cache.put(&format!("p{i}"), "s".into(), format!("t{i}"));
        }
        assert_eq!(cache.get_recent("p0", "s").as_deref(), Some("t0"));
        cache.put("p8", "s".into(), "t8".into());
        // p1 was the one used longest ago, not p0
        assert_eq!(cache.get("p0", "s").as_deref(), Some("t0"));
        assert_eq!(cache.get("p1", "s"), None);
        assert_eq!(cache.get_recent("p0", "other"), None);
    }
}
