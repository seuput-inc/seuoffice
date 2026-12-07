//! Shared `main-core` Electron-shaped host adapters (`PathProvider`, `Dialog`,
//! `MessageBox`, `ParentWindow`, and recovery store helpers) over `shell-contract` hosts.

use std::path::PathBuf;

use jscompat::{JsObject, JsonValue};
use main_core::packages::electron_utils::default_save_dir::{PathProvider, Thrown};
use main_core::packages::electron_utils::dialog_memory::Dialog;
use main_core::packages::electron_utils::message_box::{
    MessageBox, MessageBoxOptions, ParentWindow,
};
use shell_contract::WindowId;
use shell_contract::hosts::{self, Dialogs, FileDialog, FileFilter};
use shell_contract::runtime::{AppPaths, PathName};

pub fn path_string(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// `app.getPath(name)` over the shell's [`AppPaths`].
pub struct Paths<'a>(pub &'a dyn AppPaths);

impl PathProvider for Paths<'_> {
    fn get_path(&self, name: &str) -> Result<String, Thrown> {
        let name = match name {
            "home" => PathName::Home,
            "appData" => PathName::AppData,
            "userData" => PathName::UserData,
            "temp" => PathName::Temp,
            "exe" => PathName::Exe,
            "desktop" => PathName::Desktop,
            "documents" => PathName::Documents,
            "downloads" => PathName::Downloads,
            "logs" => PathName::Logs,
            other => return Err(Thrown(format!("Failed to get '{other}' path"))),
        };
        Ok(path_string(self.0.path(name)))
    }
}

fn text_field(options: &JsObject<JsonValue>, key: &str) -> Option<String> {
    match options.get(key) {
        Some(JsonValue::String(value)) => Some(value.clone()),
        _ => None,
    }
}

fn string_list(value: Option<&JsonValue>) -> Vec<String> {
    match value {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                JsonValue::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Convert Electron dialog options (`JsObject<JsonValue>`) to [`FileDialog`].
pub fn file_dialog(options: &JsObject<JsonValue>) -> FileDialog {
    let filters = match options.get("filters") {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                JsonValue::Object(filter) => Some(FileFilter {
                    name: text_field(filter, "name").unwrap_or_default(),
                    extensions: string_list(filter.get("extensions")),
                }),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    FileDialog {
        title: text_field(options, "title"),
        default_path: text_field(options, "defaultPath").map(PathBuf::from),
        button_label: text_field(options, "buttonLabel"),
        filters,
        properties: string_list(options.get("properties")),
    }
}

/// Electron's `dialog` over [`Dialogs`].
/// `canceled_when_empty`: true treats empty `open` result as canceled (D1); false uses `picked.is_none()` (D2).
pub struct HostDialog<'a> {
    dialogs: &'a dyn Dialogs,
    canceled_when_empty: bool,
}

impl<'a> HostDialog<'a> {
    pub fn new(dialogs: &'a dyn Dialogs) -> Self {
        Self {
            dialogs,
            canceled_when_empty: true,
        }
    }

    pub fn none_only_cancel(dialogs: &'a dyn Dialogs) -> Self {
        Self {
            dialogs,
            canceled_when_empty: false,
        }
    }
}

impl Dialog for HostDialog<'_> {
    type Window = WindowId;

    fn show_open_dialog(
        &mut self,
        parent: Option<&WindowId>,
        options: &JsObject<JsonValue>,
    ) -> JsonValue {
        let picked = self.dialogs.open(parent.copied(), &file_dialog(options));
        let canceled = if self.canceled_when_empty {
            picked.as_ref().is_none_or(Vec::is_empty)
        } else {
            picked.is_none()
        };
        let paths = picked.unwrap_or_default();
        let mut answer = JsObject::new();
        answer.set("canceled", JsonValue::Bool(canceled));
        answer.set(
            "filePaths",
            JsonValue::Array(
                paths
                    .into_iter()
                    .map(|p| JsonValue::String(path_string(p)))
                    .collect(),
            ),
        );
        JsonValue::Object(answer)
    }

    fn show_save_dialog(
        &mut self,
        parent: Option<&WindowId>,
        options: &JsObject<JsonValue>,
    ) -> JsonValue {
        let picked = self.dialogs.save(parent.copied(), &file_dialog(options));
        let mut answer = JsObject::new();
        answer.set("canceled", JsonValue::Bool(picked.is_none()));
        if let Some(path) = picked {
            answer.set("filePath", JsonValue::String(path_string(path)));
        }
        JsonValue::Object(answer)
    }
}

/// Extract `filePaths[0]` or `filePath` from a dialog result JSON object; `None` if canceled or empty.
pub fn picked_path(result: &JsonValue, key: &str) -> Option<String> {
    if result.get("canceled").is_some_and(|c| c.truthy()) {
        return None;
    }
    let value = result.get(key)?;
    let path = match &*value {
        JsonValue::Array(items) => items.first().and_then(|p| match p {
            JsonValue::String(s) => Some(s.clone()),
            _ => None,
        }),
        JsonValue::String(s) => Some(s.clone()),
        _ => None,
    }?;
    (!path.is_empty()).then_some(path)
}

/// A live parent window handle for `main-core` message boxes.
pub struct Parent(pub WindowId);

impl ParentWindow for Parent {
    fn is_destroyed(&self) -> bool {
        false
    }
}

/// Convert `main-core` [`MessageBoxOptions`] to [`hosts::MessageBox`].
pub fn message_box(options: &MessageBoxOptions) -> hosts::MessageBox {
    hosts::MessageBox {
        kind: Some(options.kind.to_owned()),
        title: options.title.clone(),
        message: options.message.clone(),
        detail: options.detail.clone(),
        buttons: options.buttons.clone(),
        default_id: Some(options.default_id as usize),
        cancel_id: options.cancel_id.map(|c| c as usize),
        checkbox_label: None,
    }
}

/// `dialog.showMessageBox` over [`Dialogs`].
pub struct HostMessageBox<'a>(pub &'a dyn Dialogs);

impl MessageBox<Parent> for HostMessageBox<'_> {
    fn show_message_box_over(&self, parent: &Parent, options: &MessageBoxOptions) -> f64 {
        self.0
            .message(Some(parent.0), &message_box(options))
            .response as f64
    }

    fn show_message_box(&self, options: &MessageBoxOptions) -> f64 {
        self.0.message(None, &message_box(options)).response as f64
    }
}
