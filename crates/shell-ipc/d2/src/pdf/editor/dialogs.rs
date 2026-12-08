//! The shared `Dialogs` host in the shapes `main-core`'s ports call: the
//! message box of the recovery prompt and the save conflict, and the open
//! dialog of `showOpenDialogWithMemory`. Plus the editor's own dialog words
//! (`tDlg` of pdf-main.ts).

use jscompat::{JsObject, JsonValue};
pub(super) use shell_ipc_common::adapters::{HostDialog as Files, HostMessageBox as Boxes, Parent};

/// The paths of an open dialog's answer; empty when cancelled
pub(super) fn picked_paths(result: &JsonValue) -> Vec<String> {
    if matches!(
        result.get("canceled").as_deref(),
        Some(JsonValue::Bool(true))
    ) {
        return Vec::new();
    }
    match result.get("filePaths").as_deref() {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|i| match i {
                JsonValue::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// An options object literal for the dialog ports
pub(super) fn options(entries: Vec<(&str, JsonValue)>) -> JsObject<JsonValue> {
    let mut o = JsObject::new();
    for (k, v) in entries {
        o.set(k, v);
    }
    o
}

pub(super) fn pdf_filter(name: &str) -> JsonValue {
    let mut f = JsObject::new();
    f.set("name", JsonValue::String(name.to_owned()));
    f.set(
        "extensions",
        JsonValue::Array(vec![JsonValue::String("pdf".into())]),
    );
    JsonValue::Array(vec![JsonValue::Object(f)])
}

pub(super) fn props(names: &[&str]) -> JsonValue {
    JsonValue::Array(
        names
            .iter()
            .map(|n| JsonValue::String((*n).into()))
            .collect(),
    )
}

/// The keys of `tDlg`
#[derive(Clone, Copy)]
pub(super) enum Dlg {
    ExportImages,
    Insert,
    Split,
    Merge,
    Replace,
    RedactCopy,
    PickCertificate,
    SignedCopy,
    FilterCertificate,
    FilterPdf,
    CloseUnsavedMsg,
    CloseUnsavedDetail,
    BtnSave,
    BtnDontSave,
    BtnCancel,
}

/// `tm(key)`: `tDlg(getUiLang(), key)`
pub(super) fn tm(lang: &str, key: Dlg) -> &'static str {
    let ko = lang == "ko";
    let (en, k) = match key {
        Dlg::ExportImages => ("Export Images to Folder", "이미지를 폴더로 내보내기"),
        Dlg::Insert => ("Choose a PDF to Import", "가져올 PDF 선택"),
        Dlg::Split => ("Split PDF into Folder", "PDF를 폴더로 분할"),
        Dlg::Merge => ("Choose PDFs to Merge", "병합할 PDF 선택"),
        Dlg::Replace => ("Choose a Replacement PDF", "교체할 PDF 선택"),
        Dlg::RedactCopy => ("Save Redacted Copy As", "마스킹된 복사본 저장"),
        Dlg::PickCertificate => ("Choose a Certificate File", "인증서 파일 선택"),
        Dlg::SignedCopy => ("Save Signed Copy As", "서명된 사본 저장"),
        Dlg::FilterCertificate => ("Certificate Files (.p12, .pfx)", "인증서 파일 (.p12, .pfx)"),
        Dlg::FilterPdf => ("PDF Documents", "PDF 문서"),
        Dlg::CloseUnsavedMsg => (
            "This PDF has unsaved changes.",
            "이 PDF에 저장하지 않은 변경 사항이 있습니다.",
        ),
        Dlg::CloseUnsavedDetail => (
            "Do you want to save them before closing?",
            "닫기 전에 저장하시겠습니까?",
        ),
        Dlg::BtnSave => ("Save", "저장"),
        Dlg::BtnDontSave => ("Don't Save", "저장 안 함"),
        Dlg::BtnCancel => ("Cancel", "취소"),
    };
    if ko { k } else { en }
}
