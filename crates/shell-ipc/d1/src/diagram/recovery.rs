//! `recovery-main.ts`: crash-recovery copies of diagrams, delegated to [`crate::view_recovery`].

use std::time::Duration;

use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::recovery_store::{
    RecoveryDeleteReason, RecoveryDeleteResult, RecoveryIdentity, RecoveryStoreOptions,
    RecoveryWriteResult, create_recovery_store, is_recovery_editor_kind,
};
use shell_contract::{ViewId, WindowId};

pub(super) use shell_ipc_common::adapters::{HostMessageBox as BoxDialog, Parent};

use super::DiagramViews;
use super::state::Decision;
use crate::view_recovery;

const KIND: &str = "diagram";
const UNTITLED_EXTENSION: &str = ".drawio";

/// After "Don't Save" the tab normally closes at once. After this long the
/// renderer is asked for a copy again (`DONT_SAVE_HOLD_MS`).
pub const DONT_SAVE_HOLD: Duration = Duration::from_millis(5_000);

pub(super) fn file_identity(path: &str) -> RecoveryIdentity {
    view_recovery::file_identity(KIND, path)
}

#[derive(Clone)]
pub struct DiagramRecoveryLookup {
    shared: crate::host::RecoveryStateHost,
    directory: String,
}

impl DiagramRecoveryLookup {
    /// Runs on a worker. Mirrors `diagramHasRecoveryCopy`, including store errors.
    pub fn has_copy(&self, path: &str) -> bool {
        if !is_recovery_editor_kind(KIND) {
            return false;
        }
        let shared = self
            .shared
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let user_data_dir = || self.directory.clone();
        let now_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |duration| duration.as_millis() as f64)
        };
        let store = create_recovery_store(
            RecoveryStoreOptions {
                user_data_dir: &user_data_dir,
                now_ms: &now_ms,
                random_uuid: &jscompat::random_uuid,
            },
            &shared,
        );
        store
            .copy_info(&file_identity(path))
            .ok()
            .flatten()
            .is_some()
    }
}

impl DiagramViews {
    pub fn recovery_lookup(&self) -> DiagramRecoveryLookup {
        DiagramRecoveryLookup {
            shared: self.0.recovery_state.clone(),
            directory: self.user_data_dir(),
        }
    }

    fn recovery_available(&self) -> bool {
        is_recovery_editor_kind(KIND)
    }

    pub(super) fn view_recovery_identity(
        &self,
        view: ViewId,
        save_path: Option<&str>,
    ) -> RecoveryIdentity {
        self.with_state(|state| {
            view_recovery::view_recovery_identity(
                &mut state.recovery,
                view,
                KIND,
                UNTITLED_EXTENSION,
                save_path,
            )
        })
    }

    pub(super) fn write_view_copy(
        &self,
        view: ViewId,
        save_path: Option<&str>,
        bytes: &[u8],
        untitled_title: impl FnOnce() -> String,
    ) -> Result<RecoveryWriteResult, NodeError> {
        if self.0.shell.is_headless() || !self.recovery_available() {
            return Ok(RecoveryWriteResult::Superseded);
        }
        view_recovery::write_view_copy(
            &mut |f| self.with_state(|state| f(&mut state.recovery)),
            &mut |f| self.with_store(f),
            &mut |id| Some(self.with_store(|store| store.copy_path(id).unwrap_or_default())),
            view,
            KIND,
            UNTITLED_EXTENSION,
            save_path,
            bytes,
            untitled_title,
        )
    }

    fn delete_owned(&self, view: ViewId, reason: RecoveryDeleteReason, forget: bool) {
        view_recovery::delete_owned(
            &mut |f| self.with_state(|state| f(&mut state.recovery)),
            &mut |id, reason| {
                matches!(
                    self.with_store(|store| store.delete_copy(id, reason)),
                    Ok(RecoveryDeleteResult::Deleted)
                )
            },
            view,
            reason,
            forget,
        );
    }

    pub(super) fn view_saved(&self, view: ViewId) {
        self.delete_owned(view, RecoveryDeleteReason::Saved, true);
        self.with_state(|state| {
            if let Some(v) = state.recovery.get_mut(&view) {
                v.untitled_copy = None;
                v.save_as_default = None;
                v.title = None;
            }
        });
    }

    pub(super) fn view_dropped(&self, view: ViewId) {
        self.delete_owned(view, RecoveryDeleteReason::DontSave, false);
        let generation = self.with_state(|state| {
            let generation = state.next_generation();
            state.recovery_of(view).dropped = Some(generation);
            generation
        });
        self.after(DONT_SAVE_HOLD, move |views| {
            let held = views.with_state(|state| match state.recovery.get_mut(&view) {
                Some(v) if v.dropped == Some(generation) => {
                    v.dropped = None;
                    true
                }
                _ => false,
            });
            if held && views.alive(view) {
                views.emit(view, "diagram:recovery-reset", vec![]);
            }
        });
    }

    pub fn view_crashed(&self, view: ViewId) {
        let pending = self.with_state(|state| {
            state.recovery_of(view).crashed = true;
            state
                .views
                .get_mut(&view)
                .and_then(|entry| entry.copy_now.take())
        });
        if let Some(pending) = pending {
            (pending.finish)(Err(main_core::shell::renderer_disposal::Failure(
                "The diagram renderer crashed".into(),
            )));
        }
    }

    pub(super) fn finish_detached_recovery(
        &self,
        recovery: Option<super::state::RecoveryView>,
        dirty: bool,
    ) {
        view_recovery::finish_detached(recovery, dirty, |id, reason| {
            let _ = self.with_store(|store| store.delete_copy(id, reason));
        });
    }

    pub(super) fn recovery_view_gone(&self, view: ViewId, dirty: bool) {
        let detached = self.with_state(|state| state.recovery.remove(&view));
        self.finish_detached_recovery(detached, dirty);
    }

    pub(super) fn view_save_as_default(&self, view: ViewId) -> Option<String> {
        self.with_state(|state| {
            state
                .recovery
                .get(&view)
                .and_then(|v| v.save_as_default.clone())
        })
    }

    pub(super) fn set_view_open_decision(&self, view: ViewId, decision: Decision) {
        self.with_state(|state| state.recovery_of(view).decision = Some(decision));
    }

    pub(super) fn resolve_view_open(
        &self,
        view: ViewId,
        file_path: &str,
        parent: Option<WindowId>,
    ) -> Option<Vec<u8>> {
        if self.0.shell.is_headless() || !self.recovery_available() {
            self.with_state(|state| {
                let v = state.recovery_of(view);
                v.blocked = false;
                v.decision.take();
            });
            return None;
        }
        view_recovery::resolve_view_open(
            &mut |f| self.with_state(|state| f(&mut state.recovery)),
            &mut |f| self.with_store(f),
            &mut |id| Some(self.with_store(|store| store.copy_path(id).unwrap_or_default())),
            &*self.0.dialogs,
            self.lang(),
            view,
            KIND,
            file_path,
            parent,
        )
    }

    pub(super) fn view_restored_untitled(&self, view: ViewId, file_path: &str) {
        let identity = file_identity(file_path);
        let key = self.with_store(|store| store.copy_path(&identity).unwrap_or_default());
        self.with_state(|state| {
            let entry = state.recovery_of(view);
            entry.untitled_copy = Some(identity.clone());
            entry.owned.insert(key, identity);
            entry.save_as_default = Some(file_path.to_owned());
        });
    }

    pub(super) fn recovery_view_file_renamed(&self, view: ViewId, old_path: &str, new_path: &str) {
        if !self.recovery_available() {
            return;
        }
        view_recovery::view_file_renamed(
            &mut |f| self.with_state(|state| f(&mut state.recovery)),
            &mut |f| self.with_store(f),
            view,
            KIND,
            old_path,
            new_path,
        );
    }
}
