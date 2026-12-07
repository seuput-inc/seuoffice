//! Native shell effects for the PDF tools window.

use std::sync::Arc;

use main_core::shell::app_settings::read_app_settings;
use shell_contract::{ViewId, WindowId};
use shell_ipc_d2::pdf::tools::{HwpImportReady, PdfTab, PdfToolsShell, PdfToolsShellHost, TabKind};
use shell_ipc_w::editor_files::UiLanguage;
use tauri::Manager;

use super::{tabs, windows};
use crate::host::{HostContext, w_files::ShellLanguage};
use crate::paths::ShellPaths;

pub(super) fn host(cx: &HostContext) -> PdfToolsShellHost {
    Arc::new(Shell { cx: cx.clone() })
}

struct Shell {
    cx: HostContext,
}

macro_rules! fwd_tools_shell {
    ($(plain $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? => $f:path;)*) => {
        $(fn $name(&self, $($a: $t),*) $(-> $r)? { $f($($a),*) })*
    };
    ($self:ident; $($name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? => $f:path;)*) => {
        $(fn $name(&$self, $($a: $t),*) $(-> $r)? { $f(&$self.cx, $($a),*) })*
    };
}

impl PdfToolsShell for Shell {
    fwd_tools_shell! {
        plain random_uuid() -> String => jscompat::random_uuid;
        plain open_for_editing(path: &str) => tabs::open_for_editing;
        plain file_has_unsaved_changes(path: &str, then: Box<dyn FnOnce(bool)>) => tabs::file_has_unsaved_changes;
        plain open_document_path(path: &str, then: Box<dyn FnOnce(bool) + Send>) => tabs::open_document_path;
        plain active_pdf_tab() -> Option<PdfTab> => tabs::active_pdf_tab;
        plain flush_pdf_save(view: ViewId, then: Box<dyn FnOnce(bool)>) => tabs::flush_pdf_save;
        plain find_tab(kind: TabKind, path: &str) -> Option<String> => tabs::find_tab;
        plain close_tab(tab: &str, then: Box<dyn FnOnce(Result<(), String>)>) => tabs::close_tab;
        plain activate_tab(tab: &str) => tabs::activate_tab;
        plain activate_view(view: ViewId) => tabs::activate_view;
        plain has_tab_manager() -> bool => tabs::has_tab_manager;
        plain open_hwp_copy(copy: &str, title: &str, then: Box<dyn FnOnce(Result<Option<HwpImportReady>, String>)>) => tabs::open_hwp_copy;
    }
    fwd_tools_shell! { self;
        open_tools_window(parent: Option<WindowId>, title: &str) -> Option<ViewId> => windows::open_tools_window;
        show_window(view: ViewId) => windows::show_window;
        open_password_window(parent: Option<WindowId>, title: &str) -> Option<ViewId> => crate::host::document_password::open_password_window;
        open_password_window_owned(parent: Option<WindowId>, title: String, source: shell_contract::ipc::NativeRequestOwner, destination: shell_contract::ipc::NativeRequestOwner, cancel: shell_contract::runtime::CancelToken, pending: shell_contract::runtime::CancelToken, done: Box<dyn FnOnce(Result<(ViewId, shell_contract::ipc::NativeRequestOwner), String>) + Send>) -> shell_ipc_d2::pdf::tools::OwnedPasswordWindowActions => crate::host::document_password::open_password_window_owned;
        open_password_window_prepared(parent: Option<WindowId>, title: String, target: shell_contract::ipc::RecoveryOpenTarget, snapshot: shell_contract::ipc::RecoveryAuthoritySnapshot, cancel: shell_contract::runtime::CancelToken, pending: shell_contract::runtime::CancelToken, done: Box<dyn FnOnce(Result<(ViewId, shell_contract::ipc::NativeRequestOwner), String>) + Send>) -> shell_ipc_d2::pdf::tools::OwnedPasswordWindowActions => crate::host::document_password::open_password_window_prepared;
    }
    fn lang(&self) -> String {
        ShellLanguage(self.cx.ui.clone()).lang().as_str().to_owned()
    }
    fn theme(&self) -> String {
        let settings = read_app_settings(&ShellPaths::new().settings_file().to_string_lossy());
        match settings.get("theme") {
            Some(jscompat::JsonValue::String(value)) if value == "light" || value == "dark" => {
                value.clone()
            }
            _ => "system".to_owned(),
        }
    }
    fn text(&self, key: &str, params: &[(&str, String)]) -> String {
        let lang = ShellLanguage(self.cx.ui.clone()).lang();
        params.iter().fold(
            shell_ipc_m::menu_label(shell_ipc_m::MenuDict::Shell, lang, key),
            |text, (name, value)| text.replace(&format!("{{{name}}}"), value),
        )
    }
    fn open_result(&self, path: &str) -> bool {
        tabs::open_result(path, true)
    }
    fn set_progress_bar(&self, window: WindowId, progress: f64) {
        use tauri::window::{ProgressBarState, ProgressBarStatus};
        let Some(label) = self.cx.views.label_of_window(window) else {
            return;
        };
        let app = self.cx.app.clone();
        crate::host::on_ui(&self.cx.ui, move || {
            if let Some(window) = app.get_window(&label) {
                let (status, progress) = if progress < 0.0 {
                    (ProgressBarStatus::None, None)
                } else if progress > 1.0 {
                    (ProgressBarStatus::Indeterminate, None)
                } else {
                    (
                        ProgressBarStatus::Normal,
                        Some((progress * 100.0).round() as u64),
                    )
                };
                let _ = window.set_progress_bar(ProgressBarState {
                    status: Some(status),
                    progress,
                });
            }
        });
    }
}
