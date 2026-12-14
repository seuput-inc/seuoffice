//! Shared D1 AI chat attachment helpers layered over [`shell_ipc_common::attachments`].
//! Preserves D1's exact IPC shapes (`{ok, base64, mime}` for images, `{name}: <err>` errors,
//! and per-app extension/size policies such as Mindmap's `FileParse` host).

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use jscompat::node_path::host::{basename, extname, join};
use jscompat::{JsObject, JsonValue, to_iso_string};
use main_core::node_fs::node_error;
use main_core::packages::i18n::Lang;
use shell_contract::{IpcError, IpcValue};

pub(crate) use shell_ipc_common::attachments::{
    ATTACHABLE_EXTS, IMAGE_MAX_BYTES, MAX_BYTES, TextCache, attachable_max_bytes,
    diagram_picture_ext_of_name, ext_of, format_text_page, image_mime, image_too_large,
    is_attachable, is_image, js_number, next_shared_pasted_seq, read_error, rejected, tm,
    too_large_for,
};

use crate::value::{as_bytes, num, obj, string, thrown};

/// Per-app rules for attachment validation and text parsing.
pub(crate) trait Policy {
    fn is_attachable(&self, ext: &str) -> bool {
        is_attachable(ext)
    }
    fn is_image(&self, ext: &str) -> bool {
        is_image(ext)
    }
    fn max_bytes(&self, ext: &str) -> f64 {
        attachable_max_bytes(ext)
    }
    fn image_max_bytes(&self) -> u64 {
        IMAGE_MAX_BYTES
    }
    /// What a file over its limit is refused with: by default the editors'
    /// older text, which names `ATTACHABLE_MAX_BYTES` whatever the limit; the
    /// shared attachment service names the file's own limit
    /// ([`too_large_for`]).
    fn too_large(&self, lang: Lang, _ext: &str) -> String {
        too_large(lang, MAX_BYTES as f64)
    }
    /// What a picture over its limit is refused with: by default the older
    /// text, which names 5 MB; the shared attachment service names the limit
    /// ([`image_too_large`]).
    fn image_too_large(&self, lang: Lang) -> String {
        tm(lang, "errImageTooLarge").to_owned()
    }
    fn ext_of_name(&self, name: &str) -> String {
        ext_of(name)
    }
    fn diagram_picture_ext(&self, path: &str) -> Result<Option<String>, String>;
    fn cap_ext(&self, path: &str) -> String {
        diagram_picture_ext_of_name(&basename(path, None))
            .map(str::to_owned)
            .unwrap_or_else(|| extname(path))
    }
}

/// `name.split('.').pop()?.toLowerCase() ?? ''` (used by Slides and Sheets).
pub(crate) fn last_segment(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_lowercase()
}

pub(crate) fn mtime_ms(meta: &fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

pub(crate) fn mtime_stamp(meta: &fs::Metadata) -> String {
    format!(
        "{}:{}",
        jscompat::number_to_string(mtime_ms(meta)),
        meta.len()
    )
}

pub(crate) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

pub(crate) fn unsupported_ext(lang: Lang, ext: &str) -> String {
    tm(lang, "errUnsupportedExt").replace("{ext}", ext)
}

pub(crate) fn too_large(lang: Lang, default_max_bytes: f64) -> String {
    let mb = jscompat::number_to_string((default_max_bytes / 1024.0 / 1024.0).round());
    tm(lang, "errTooLarge").replace("{mb}", &mb)
}

/// Resolve the attachment extension of `path` using `policy`.
pub(crate) fn resolved_ext(policy: &dyn Policy, path: &str, name: &str) -> Result<String, String> {
    Ok(policy
        .diagram_picture_ext(path)?
        .unwrap_or_else(|| policy.ext_of_name(name)))
}

/// Validate and stat one attachment path under `policy`.
pub(crate) fn stat_attachment(
    policy: &dyn Policy,
    lang: Lang,
    path: &str,
) -> Result<IpcValue, String> {
    let name = basename(path, None);
    let ext = resolved_ext(policy, path, &name)?;
    if !policy.is_attachable(&ext) {
        return Err(format!("{name}: {}", unsupported_ext(lang, &ext)));
    }
    let Ok(meta) = fs::metadata(path) else {
        return Err(format!("{name}: {}", tm(lang, "errUnreadable")));
    };
    if !meta.is_file() {
        return Err(format!("{name}: {}", tm(lang, "errNotFile")));
    }
    let size = meta.len();
    let img = policy.is_image(&ext);
    if !img && size as f64 > policy.max_bytes(&ext) {
        return Err(format!("{name}: {}", policy.too_large(lang, &ext)));
    }
    if img && size > policy.image_max_bytes() {
        return Err(format!("{name}: {}", policy.image_too_large(lang)));
    }
    Ok(obj([
        ("path", string(path)),
        ("name", string(name)),
        ("ext", string(ext)),
        ("sizeBytes", num(size as f64)),
    ]))
}

/// Stat a list of IPC path values into `{accepted, rejected}`.
pub(crate) fn collect_attachments<'a>(
    policy: &dyn Policy,
    lang: Lang,
    paths: impl IntoIterator<Item = &'a IpcValue>,
) -> IpcValue {
    let mut accepted = Vec::new();
    let mut rejected_items = Vec::new();
    for path in paths {
        let IpcValue::String(path) = path else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        match stat_attachment(policy, lang, path) {
            Ok(meta) => accepted.push(meta),
            Err(reason) => rejected_items.push(string(reason)),
        }
    }
    obj([
        ("accepted", IpcValue::Array(accepted)),
        ("rejected", IpcValue::Array(rejected_items)),
    ])
}

/// Build open-dialog options for picking attachments with custom extension list.
pub(crate) fn pick_dialog_options(lang: Lang, exts: Vec<String>) -> JsObject<JsonValue> {
    let filter = |name: &str, items: Vec<String>| {
        let mut o = JsObject::new();
        o.set("name", JsonValue::String(name.into()));
        o.set(
            "extensions",
            JsonValue::Array(items.into_iter().map(JsonValue::String).collect()),
        );
        JsonValue::Object(o)
    };
    let mut options = JsObject::new();
    options.set(
        "title",
        JsonValue::String(tm(lang, "dlgAddAttachment").into()),
    );
    options.set(
        "filters",
        JsonValue::Array(vec![
            filter(tm(lang, "filterSupported"), exts),
            filter(tm(lang, "filterAll"), vec!["*".into()]),
        ]),
    );
    options.set(
        "properties",
        JsonValue::Array(vec![
            JsonValue::String("openFile".into()),
            JsonValue::String("multiSelections".into()),
        ]),
    );
    options
}

/// Extract selected file paths from a `show_open_dialog_with_memory` result.
pub(crate) fn picked_paths(result: &JsonValue) -> Option<Vec<IpcValue>> {
    let JsonValue::Object(obj) = result else {
        return None;
    };
    if obj.get("canceled").is_some_and(JsonValue::truthy) {
        return None;
    }
    let paths: Vec<IpcValue> = match obj.get("filePaths") {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                JsonValue::String(p) => Some(string(p.clone())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    (!paths.is_empty()).then_some(paths)
}

/// Remove pasted images older than 7 days from `dir`.
pub(crate) fn prune_pasted_dir(dir: &str, now: f64) {
    let cutoff = now - shell_ipc_common::attachments::WEEK_MS;
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if fs::metadata(&path).is_ok_and(|meta| mtime_ms(&meta) < cutoff) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Outcome of validating and saving a pasted image in D1.
pub(crate) enum PastedOutcome {
    Saved(String),
    NotImage,
    TooLarge,
}

/// Validate and save a pasted image into `<temp_dir>/seuoffice-pasted`.
/// When `max_bytes` is `Some(cap)`, oversized payloads are rejected before writing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_pasted_image(
    temp_dir: &Path,
    now: f64,
    data: &IpcValue,
    ext: &IpcValue,
    is_img: impl FnOnce(&str) -> bool,
    max_bytes: Option<u64>,
    prune_once: impl FnOnce(&str),
    next_seq: impl FnOnce() -> u64,
) -> Result<PastedOutcome, IpcError> {
    let clean = match ext {
        IpcValue::String(ext) => ext.to_lowercase(),
        _ => String::new(),
    };
    let Some(bytes) = as_bytes(data).filter(|b| is_img(&clean) && !b.is_empty()) else {
        return Ok(PastedOutcome::NotImage);
    };
    if max_bytes.is_some_and(|cap| bytes.len() as u64 > cap) {
        return Ok(PastedOutcome::TooLarge);
    }
    let dir = join(&[&temp_dir.to_string_lossy(), "seuoffice-pasted"]);
    fs::create_dir_all(&dir).map_err(|e| thrown(node_error(&e, "mkdir", &dir).message))?;
    prune_once(&dir);
    let iso = to_iso_string(now).unwrap_or_default();
    let stamp = iso
        .chars()
        .take(19)
        .filter(|c| *c != '-' && *c != ':')
        .collect::<String>()
        .replacen('T', "-", 1);
    let seq = next_seq();
    let path = join(&[&dir, &format!("pasted-{stamp}-{seq}.{clean}")]);
    fs::write(&path, bytes).map_err(|e| thrown(node_error(&e, "open", &path).message))?;
    Ok(PastedOutcome::Saved(path))
}

/// Format a UTF-16 paged text response using JS `Number` coercion on `offset` and `max_chars`.
pub(crate) fn text_page(
    name: &str,
    text: &str,
    offset: &IpcValue,
    max_chars: &IpcValue,
) -> IpcValue {
    format_text_page(name, text, js_number(offset), js_number(max_chars))
}

/// Read an image attachment into D1's `{ok: true, base64, mime}` or `{ok: false, error: "{name}: ..."}`,
/// under `policy`'s picture limit and naming of extensions.
pub(crate) fn read_image(policy: &dyn Policy, path: &str, lang: Lang) -> IpcValue {
    let name = basename(path, None);
    let mime = image_mime(&policy.ext_of_name(&name));
    let (false, Some(mime)) = (path.is_empty(), mime) else {
        return read_error(format!("{name}: {}", tm(lang, "errNotImage")));
    };
    let Ok(meta) = fs::metadata(path) else {
        return read_error(format!("{name}: {}", tm(lang, "errUnreadable")));
    };
    if meta.len() > policy.image_max_bytes() {
        return read_error(format!("{name}: {}", policy.image_too_large(lang)));
    }
    match fs::read(path) {
        Ok(bytes) => obj([
            ("ok", IpcValue::Bool(true)),
            ("base64", string(jscompat::base64(&bytes))),
            ("mime", string(mime)),
        ]),
        Err(_) => read_error(format!("{name}: {}", tm(lang, "errUnreadable"))),
    }
}
