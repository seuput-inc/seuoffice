//! The texts the main process shows itself: `i18n-main.ts` and the strings
//! of `ai-attachments.ts`.

use main_core::packages::i18n::Lang;

/// `tm(key)` of `i18n-main.ts` in `lang`; an unknown key is the key, as `createI18n` does
pub fn main_text(lang: Lang, key: &str) -> String {
    let (en, ko) = match key {
        "dlgSaveTitle" => ("Save Mind Map", "마인드맵 저장"),
        "filterMindmap" => ("Mind Maps", "마인드맵"),
        "filterPng" => ("PNG Image", "PNG 이미지"),
        "filterSvg" => ("SVG Image", "SVG 이미지"),
        "filterPdf" => ("PDF Documents", "PDF 문서"),
        "filterOutline" => ("Markdown Outline", "마크다운 개요"),
        "untitledFile" => ("Untitled", "제목 없음"),
        "closeUnsavedMsg" => (
            "This document has unsaved changes.",
            "이 문서에 저장하지 않은 변경 사항이 있습니다.",
        ),
        "closeUnsavedDetail" => (
            "Do you want to save them before closing?",
            "닫기 전에 저장하시겠습니까?",
        ),
        "btnSave" => ("Save", "저장"),
        "btnDontSave" => ("Don't Save", "저장 안 함"),
        "btnCancel" => ("Cancel", "취소"),
        _ => return key.to_owned(),
    };
    match lang {
        Lang::En => en,
        Lang::Ko => ko,
    }
    .to_owned()
}

#[cfg(test)]
fn attach_text(lang: Lang, key: &str, vars: &[(&str, String)]) -> String {
    let mut text = shell_ipc_common::attachments::tm(lang, key).to_owned();
    if text.is_empty() {
        return key.to_owned();
    }
    for (name, value) in vars {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_fill_and_unknown_keys_stay() {
        assert_eq!(
            attach_text(Lang::En, "errUnsupportedExt", &[("ext", "zip".into())]),
            ".zip files are not supported"
        );
        assert_eq!(main_text(Lang::Ko, "btnCancel"), "취소");
        assert_eq!(main_text(Lang::En, "nope"), "nope");
    }
}
