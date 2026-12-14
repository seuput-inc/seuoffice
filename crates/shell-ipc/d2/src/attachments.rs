//! Shared D2 chat attachment helpers built on `shell_ipc_common::attachments`.

use std::fs;
use std::path::Path;

use jscompat::JsonValue;
use jscompat::node_path::host::basename;
use main_core::node_fs::namespaced;
use main_core::packages::electron_utils::unsaved_files::{
    OpenFileState, OpenFilesHolder, OpenFilesSourceFailed, assert_file_saved,
};
use main_core::packages::i18n::Lang;
use main_core::shell::recent_files::StatInfo;
use shell_contract::{BytesKind, IpcError, IpcValue};

use crate::kit::{self, IntoIpc, obj};

pub(crate) use shell_ipc_common::attachments::{
    AttachState, IMAGE_MAX_BYTES, MAX_BYTES, PastedImage, attachable_max_bytes,
    collect_attachments, diagram_picture_ext_of_name, ext_of, format_text_page, image_mime,
    is_attachable, is_image, js_number, own_pasted_seq, pick_dialog_options, read_error, rejected,
    save_pasted_image, shared_pasted_seq, tm,
};

/// `name.split('.').pop()?.toLowerCase() ?? ''`
pub(crate) fn last_ext(name: &str) -> String {
    name.rsplit('.').next().unwrap_or_default().to_lowercase()
}

/// Node's `TypeError [ERR_INVALID_ARG_TYPE]` for a non-string `"path"` argument.
pub(crate) fn path_type_error(v: &IpcValue) -> IpcError {
    let received = match v {
        IpcValue::Undefined => "undefined".to_owned(),
        IpcValue::Null => "null".to_owned(),
        IpcValue::Bool(b) => format!("type boolean ({b})"),
        IpcValue::Number(n) => format!("type number ({})", jscompat::number_to_string(*n)),
        IpcValue::String(_) => unreachable!("a string is a path"),
        IpcValue::Bytes(BytesKind::ArrayBuffer, _) => "an instance of ArrayBuffer".to_owned(),
        IpcValue::Bytes(BytesKind::Uint8Array, _) => "an instance of Uint8Array".to_owned(),
        IpcValue::Date(_) => "an instance of Date".to_owned(),
        IpcValue::Array(_) => "an instance of Array".to_owned(),
        IpcValue::Object(_) => "an instance of Object".to_owned(),
    };
    kit::named_error(
        "TypeError [ERR_INVALID_ARG_TYPE]",
        format!("The \"path\" argument must be of type string. Received {received}"),
    )
}

/// The shared attachment service's `readAttachmentImage(filePath)`: an image
/// attachment into `{ ok: true, base64, mime }` or `{ ok: false, error: "{name}: ..." }`.
/// A path that is not a string comes as `""`.
pub(crate) fn read_image_attachment(path: &str, lang: Lang) -> IpcValue {
    let name = basename(path, None);
    let ext = ext_of(&name);
    let fail = |key: &str| read_error(format!("{name}: {}", tm(lang, key)));
    let Some(mime) = image_mime(&ext).filter(|_| !path.is_empty()) else {
        return fail("errNotImage");
    };
    let read = fs::metadata(namespaced(path)).and_then(|meta| {
        if meta.len() > IMAGE_MAX_BYTES {
            return Ok(None);
        }
        fs::read(namespaced(path)).map(Some)
    });
    match read {
        Ok(Some(bytes)) => obj([
            ("ok", true.into_ipc()),
            ("base64", jscompat::base64(&bytes).into_ipc()),
            ("mime", mime.into_ipc()),
        ]),
        Ok(None) => fail("errImageTooLarge"),
        Err(_) => fail("errUnreadable"),
    }
}

/// Extract non-empty `filePaths` from a non-canceled open-dialog result.
pub(crate) fn picked_paths(result: &JsonValue) -> Option<Vec<IpcValue>> {
    let JsonValue::Object(result) = result else {
        return None;
    };
    if result.get("canceled").is_some_and(JsonValue::truthy) {
        return None;
    }
    let paths: Vec<IpcValue> = match result.get("filePaths") {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|p| match p {
                JsonValue::String(s) => Some(s.as_str().into_ipc()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    (!paths.is_empty()).then_some(paths)
}

/// `${stat.mtimeMs}:${stat.size}` cache key.
pub(crate) fn stamp_of(meta: &fs::Metadata) -> String {
    let info = StatInfo::of(meta);
    format!(
        "{}:{}",
        jscompat::number_to_string(info.mtime_ms),
        info.size
    )
}

/// `assertFileSaved(path)` over a snapshot of open files from the host.
pub(crate) fn assert_open_files_saved(
    files: Option<Result<Vec<OpenFileState>, OpenFilesSourceFailed>>,
    path: &str,
) -> Result<(), String> {
    let Some(files) = files else {
        return Ok(());
    };
    let mut holder = OpenFilesHolder::new();
    holder.set_open_files_source(Some(Box::new(move || files.clone())));
    assert_file_saved(&holder, path).map_err(str::to_owned)
}

/// Save a pasted image and collect its attachment metadata (or rejection);
/// `next_seq` numbers it ([`own_pasted_seq`] or [`shared_pasted_seq`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paste_attachment(
    state: &mut AttachState,
    temp_dir: &Path,
    now_ms: f64,
    lang: Lang,
    data: &IpcValue,
    ext: &IpcValue,
    next_seq: impl FnOnce(&mut AttachState) -> u64,
    diagram_ext: impl FnMut(&str) -> Option<&'static str>,
) -> Result<IpcValue, IpcError> {
    Ok(
        match save_pasted_image(state, temp_dir, now_ms, data, ext, next_seq)? {
            PastedImage::TooLarge => rejected(tm(lang, "errImageTooLarge")),
            PastedImage::NotImage => rejected(tm(lang, "errNotImage")),
            PastedImage::Saved(path) => collect_attachments(&[path.into_ipc()], lang, diagram_ext),
        },
    )
}
