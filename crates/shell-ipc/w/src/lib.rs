//! Stage 3 batch W: windows, tabs and the re-created preloads. Registers a
//! handler for every channel whose spec in `shell_contract::CHANNELS` names
//! batch W; nothing else.

mod convert;
/// `doc-picker:*`: the document picker window
pub mod doc_picker;
/// `files:*`, `win:*` (docs-main), `doc:*` attachments, `shell:*` (sheets-main)
pub mod editor_files;
/// home's files and folders: recents, starred, folder roots and tree, search, open, reveal, move, rename, delete
pub mod home_files;
/// home's settings and app facts: `home:get-*`/`home:set-*`, onboarding, MCP status and logs, help links
pub mod home_settings;
/// `projectFolder:*` and `project:*`
pub mod projects;
/// `quick-look:*`
pub mod quick_look;
/// the process's one dialog memory, never locked while a dialog is open
pub mod shared_dialog;
/// `tabs:*`, `app:get-split-role`, `app:view-focused`, `app:open-dropped-files`, `home:new-*`
pub mod tabs;

use shell_contract::ipc::{RegisterBatch, RegisterError, Registry};
use shell_contract::runtime::Services;

/// The process's one dialog memory (`lastUsedDirectoryByDialog`): the last
/// confirmed folder is shared by every editor and the shell. The shell and
/// ipc-probe insert one; every batch takes it with `Hosts::need`.
pub type SharedDialogMemory = std::sync::Arc<
    std::sync::Mutex<main_core::packages::electron_utils::dialog_memory::DialogMemory>,
>;

/// The process's one default-save-folder state (`Symbol.for('seuoffice.defaultSaveDir.state')`)
pub type SharedSaveDirState = std::sync::Arc<
    std::sync::Mutex<main_core::packages::electron_utils::default_save_dir::SaveDirState>,
>;

pub fn register(registry: &mut dyn Registry, services: &Services) -> Result<(), RegisterError> {
    doc_picker::register(registry, services)?;
    editor_files::register(registry, services)?;
    home_files::register(registry, services)?;
    home_settings::register(registry, services)?;
    projects::register(registry, services)?;
    quick_look::register(registry, services)?;
    tabs::register(registry, services)
}

const _: RegisterBatch = register;

/// Inserts the fakes of this batch's hosts, answering from the case's
/// `hosts.w` value (Null when absent; tools/ipc-diff/README.md)
#[cfg(feature = "probe")]
pub fn probe_hosts(hosts: &mut shell_contract::Hosts, case: &serde_json::Value) {
    doc_picker::probe_hosts(hosts, case);
    editor_files::probe_hosts(hosts, case);
    home_files::probe_hosts(hosts, case);
    home_settings::probe_hosts(hosts, case);
    projects::probe_hosts(hosts, case);
    quick_look::probe_hosts(hosts, case);
    tabs::probe_hosts(hosts, case);
}
