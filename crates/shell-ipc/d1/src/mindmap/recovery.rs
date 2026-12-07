//! `recovery-main.ts`: the crash-recovery copies of mind maps, per view,
//! delegated to [`crate::view_recovery`].

use std::cell::RefMut;

use main_core::node_fs::NodeError;
#[cfg(any(test, feature = "probe"))]
use main_core::packages::electron_utils::recovery_contract::RecoveryOpenDecision;
use main_core::packages::electron_utils::recovery_store::{
    RecoveryDeleteReason, RecoveryDeleteResult, RecoveryIdentity, RecoveryStore,
    RecoveryStoreOptions, RecoveryWriteResult, create_recovery_store,
};
use shell_contract::{ViewId, WindowId};

use super::app::{DONT_SAVE_HOLD, MAP_EXTENSION, MindmapApp, TimerJob, now_ms};
use crate::view_recovery;

pub(super) type ViewRecovery = view_recovery::ViewRecovery;

const KIND: &str = "mindmap";

pub(super) fn file_identity(path: &str) -> RecoveryIdentity {
    view_recovery::file_identity(KIND, path)
}

impl MindmapApp {
    pub(super) fn recovery_of(&self, view: ViewId) -> RefMut<'_, ViewRecovery> {
        RefMut::map(self.0.state.borrow_mut(), |state| {
            state.recovery.entry(view).or_default()
        })
    }

    fn with_store<R>(&self, f: impl FnOnce(&RecoveryStore<'_>) -> R) -> R {
        let shared = self.recovery_state();
        let user_data = || self.user_data_dir();
        let store = create_recovery_store(
            RecoveryStoreOptions {
                user_data_dir: &user_data,
                now_ms: &now_ms,
                random_uuid: &jscompat::random_uuid,
            },
            &shared,
        );
        f(&store)
    }

    pub(super) fn view_recovery_identity(
        &self,
        view: ViewId,
        save_path: Option<&str>,
    ) -> RecoveryIdentity {
        view_recovery::view_recovery_identity(
            &mut self.0.state.borrow_mut().recovery,
            view,
            KIND,
            MAP_EXTENSION,
            save_path,
        )
    }

    pub(super) fn write_view_copy(
        &self,
        view: ViewId,
        save_path: Option<&str>,
        bytes: &[u8],
        untitled_title: impl FnOnce() -> String,
    ) -> Result<RecoveryWriteResult, NodeError> {
        view_recovery::write_view_copy(
            &mut |f| f(&mut self.0.state.borrow_mut().recovery),
            &mut |f| self.with_store(f),
            &mut |id| self.with_store(|store| store.copy_path(id).ok()),
            view,
            KIND,
            MAP_EXTENSION,
            save_path,
            bytes,
            untitled_title,
        )
    }

    fn delete_owned(&self, view: ViewId, reason: RecoveryDeleteReason, forget: bool) {
        view_recovery::delete_owned(
            &mut |f| f(&mut self.0.state.borrow_mut().recovery),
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

    pub(super) fn view_dropped(&self, view: ViewId) {
        self.delete_owned(view, RecoveryDeleteReason::DontSave, false);
        let gen_id = self.new_gen();
        self.recovery_of(view).dropped = Some(gen_id);
        self.schedule(DONT_SAVE_HOLD, TimerJob::DropHold(view, gen_id));
    }

    pub(super) fn drop_hold_ended(&self, view: ViewId, gen_id: u64) {
        {
            let mut state = self.0.state.borrow_mut();
            match state.recovery.get_mut(&view) {
                Some(recovery) if recovery.dropped == Some(gen_id) => recovery.dropped = None,
                _ => return,
            }
        }
        if self.is_alive(view) {
            self.emit(view, "mindmap:recovery-reset", vec![]);
        }
    }

    pub(super) fn recovery_view_gone(&self, view: ViewId, dirty: bool) {
        let detached = self.0.state.borrow_mut().recovery.remove(&view);
        view_recovery::finish_detached(detached, dirty, |id, reason| {
            let _ = self.with_store(|store| store.delete_copy(id, reason));
        });
    }

    pub(super) fn view_save_as_default(&self, view: ViewId) -> Option<String> {
        self.0
            .state
            .borrow()
            .recovery
            .get(&view)
            .and_then(|recovery| recovery.save_as_default.clone())
    }

    #[cfg(any(test, feature = "probe"))]
    pub(super) fn set_view_open_decision(&self, view: ViewId, decision: RecoveryOpenDecision) {
        self.recovery_of(view).decision = Some(decision);
    }

    pub(super) fn resolve_view_open(
        &self,
        view: ViewId,
        path: &str,
        parent: Option<WindowId>,
    ) -> Option<Vec<u8>> {
        view_recovery::resolve_view_open(
            &mut |f| f(&mut self.0.state.borrow_mut().recovery),
            &mut |f| self.with_store(f),
            &mut |id| self.with_store(|store| store.copy_path(id).ok()),
            &*self.0.dialogs,
            self.lang(),
            view,
            KIND,
            path,
            parent,
        )
    }

    pub(super) fn view_restored_untitled(&self, view: ViewId, path: &str) {
        let identity = file_identity(path);
        let key = self.with_store(|store| store.copy_path(&identity).ok());
        let mut recovery = self.recovery_of(view);
        recovery.untitled_copy = Some(identity.clone());
        if let Some(key) = key {
            recovery.owned.insert(key, identity);
        }
        recovery.save_as_default = Some(path.to_owned());
    }

    pub(super) fn view_file_renamed(&self, view: ViewId, old_path: &str, new_path: &str) {
        view_recovery::view_file_renamed(
            &mut |f| f(&mut self.0.state.borrow_mut().recovery),
            &mut |f| self.with_store(f),
            view,
            KIND,
            old_path,
            new_path,
        );
    }
}
