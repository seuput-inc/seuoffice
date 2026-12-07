//! Map applied content edits to their final pages for save read-back verification.

use super::super::job_source::{ipc_array, ipc_as_num, ipc_field, ipc_num, ipc_obj, ipc_str};
use shell_contract::IpcValue;
use shell_ipc_d2::pdf::editor::hosts::SaveSkips;

fn final_page(request: &IpcValue, page: f64) -> Option<f64> {
    if let Some(IpcValue::Array(order)) = ipc_field(request, "pageOrder") {
        return order
            .iter()
            .position(|value| ipc_as_num(Some(value)) == Some(page))
            .map(|index| index as f64);
    }
    let deleted = ipc_array(request, "deletedPages");
    if deleted
        .iter()
        .any(|value| ipc_as_num(Some(value)) == Some(page))
    {
        return None;
    }
    Some(
        page - deleted
            .iter()
            .filter(|value| ipc_as_num(Some(value)).is_some_and(|deleted| deleted < page))
            .count() as f64,
    )
}

pub(super) struct Verification {
    pub texts: Vec<IpcValue>,
    pub images: Vec<IpcValue>,
    pub password: Option<String>,
}

pub(super) fn verification(request: &IpcValue, skips: &SaveSkips) -> Verification {
    let mut texts = Vec::new();
    for edit in ipc_array(request, "textEdits") {
        let Some(page) = ipc_num(edit, "pageIndex") else {
            continue;
        };
        if skips.text_edits.iter().any(|skip| {
            ipc_num(skip, "pageIndex") == Some(page)
                && ipc_str(skip, "oldText") == ipc_str(edit, "oldText")
        }) {
            continue;
        }
        if let (Some(page), Some(value)) = (final_page(request, page), ipc_field(edit, "newText")) {
            texts.push(ipc_obj!("pageIndex" => IpcValue::Number(page), "newText" => value.clone()));
        }
    }
    for (index, edit) in ipc_array(request, "textInserts").iter().enumerate() {
        if skips
            .text_inserts
            .iter()
            .any(|skip| ipc_num(skip, "editIndex") == Some(index as f64))
        {
            continue;
        }
        if let (Some(page), Some(value)) = (
            ipc_num(edit, "pageIndex").and_then(|page| final_page(request, page)),
            ipc_field(edit, "text"),
        ) {
            texts.push(ipc_obj!("pageIndex" => IpcValue::Number(page), "newText" => value.clone()));
        }
    }
    let mut images = Vec::new();
    for (index, edit) in ipc_array(request, "imageEdits").iter().enumerate() {
        if ipc_str(edit, "kind") == Some("deleteImage")
            || skips
                .image_edits
                .iter()
                .any(|skip| ipc_num(skip, "editIndex") == Some(index as f64))
        {
            continue;
        }
        if let (Some(page), Some(rect)) = (
            ipc_num(edit, "pageIndex").and_then(|page| final_page(request, page)),
            ipc_field(edit, "rect"),
        ) {
            images.push(ipc_obj!("pageIndex" => IpcValue::Number(page), "rect" => rect.clone()));
        }
    }
    let protection = if matches!(
        ipc_field(request, "protectionDirty"),
        Some(IpcValue::Bool(false))
    ) {
        "decryption"
    } else {
        "encryption"
    };
    let password = ipc_field(request, protection)
        .and_then(|value| ipc_str(value, "userPassword"))
        .map(str::to_owned);
    Verification {
        texts,
        images,
        password,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn object(entries: Vec<(&str, IpcValue)>) -> IpcValue {
        IpcValue::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }
    #[test]
    fn removed_and_skipped_edits_are_not_verified() {
        let edit = |page, value: &str| {
            object(vec![
                ("pageIndex", IpcValue::Number(page)),
                ("oldText", IpcValue::String(value.into())),
                ("newText", IpcValue::String(value.into())),
            ])
        };
        let request = object(vec![
            ("deletedPages", IpcValue::Array(vec![IpcValue::Number(0.0)])),
            (
                "textEdits",
                IpcValue::Array(vec![edit(0.0, "removed"), edit(2.0, "kept")]),
            ),
        ]);
        let result = verification(&request, &SaveSkips::default());
        assert_eq!(
            result.texts,
            vec![object(vec![
                ("pageIndex", IpcValue::Number(1.0)),
                ("newText", IpcValue::String("kept".into()))
            ])]
        );
    }
}
