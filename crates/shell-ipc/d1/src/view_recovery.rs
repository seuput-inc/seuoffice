//! Shared per-view crash-recovery tracking used by Diagram and Mindmap.

use std::collections::HashMap;

use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::recovery_contract::RecoveryOpenDecision;
use main_core::packages::electron_utils::recovery_prompt::{
    RecoveryOpenResult, ResolveRecoveryOnOpenOptions, resolve_recovery_on_open,
};
use main_core::packages::electron_utils::recovery_store::{
    RecoveryCopyState, RecoveryDeleteReason, RecoveryDeleteResult, RecoveryFileIdentity,
    RecoveryIdentity, RecoveryStore, RecoveryUntitledIdentity, RecoveryWriteOptions,
    RecoveryWriteResult, is_untitled_identity, new_untitled_recovery_id,
};
use main_core::packages::i18n::Lang;
use shell_contract::hosts::Dialogs;
use shell_contract::{ViewId, WindowId};
use shell_ipc_common::adapters::{HostMessageBox, Parent};

/// Insertion-ordered map of copy path -> [`RecoveryIdentity`] owned by a view.
#[derive(Clone, Default)]
pub(crate) struct OwnedCopies(pub Vec<(String, RecoveryIdentity)>);

impl OwnedCopies {
    pub(crate) fn insert(&mut self, key: String, identity: RecoveryIdentity) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = identity,
            None => self.0.push((key, identity)),
        }
    }

    pub(crate) fn push(&mut self, entry: (String, RecoveryIdentity)) {
        self.0.push(entry);
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key);
    }

    pub(crate) fn retain(&mut self, f: impl FnMut(&(String, RecoveryIdentity)) -> bool) {
        self.0.retain(f);
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, (String, RecoveryIdentity)> {
        self.0.iter()
    }

    pub(crate) fn iter_mut(&mut self) -> std::slice::IterMut<'_, (String, RecoveryIdentity)> {
        self.0.iter_mut()
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &RecoveryIdentity> {
        self.0.iter().map(|(_, id)| id)
    }
}

impl IntoIterator for OwnedCopies {
    type Item = (String, RecoveryIdentity);
    type IntoIter = std::vec::IntoIter<(String, RecoveryIdentity)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Per-view crash-recovery state shared by Diagram and Mindmap.
#[derive(Default)]
pub(crate) struct ViewRecovery {
    pub untitled_copy: Option<RecoveryIdentity>,
    pub owned: OwnedCopies,
    pub save_as_default: Option<String>,
    pub title: Option<String>,
    pub decision: Option<RecoveryOpenDecision>,
    pub crashed: bool,
    pub dropped: Option<u64>,
    pub blocked: bool,
}

pub(crate) fn file_identity(kind: &str, path: &str) -> RecoveryIdentity {
    RecoveryIdentity::File(RecoveryFileIdentity {
        kind: kind.to_owned(),
        file_path: path.to_owned(),
    })
}

pub(crate) fn view_recovery_identity(
    map: &mut HashMap<ViewId, ViewRecovery>,
    view: ViewId,
    kind: &str,
    untitled_ext: &str,
    save_path: Option<&str>,
) -> RecoveryIdentity {
    if let Some(path) = save_path.filter(|p| !p.is_empty()) {
        return file_identity(kind, path);
    }
    map.entry(view)
        .or_default()
        .untitled_copy
        .get_or_insert_with(|| {
            RecoveryIdentity::Untitled(RecoveryUntitledIdentity {
                kind: kind.to_owned(),
                untitled_id: new_untitled_recovery_id(&jscompat::random_uuid),
                ext: untitled_ext.to_owned(),
            })
        })
        .clone()
}

pub(crate) fn own(
    map: &mut HashMap<ViewId, ViewRecovery>,
    key: String,
    view: ViewId,
    identity: &RecoveryIdentity,
) {
    map.entry(view)
        .or_default()
        .owned
        .insert(key, identity.clone());
}

pub(crate) fn owned_elsewhere(
    map: &HashMap<ViewId, ViewRecovery>,
    view: ViewId,
    key: &str,
) -> bool {
    map.iter()
        .any(|(other, state)| *other != view && !state.crashed && state.owned.contains_key(key))
}

pub(crate) type MapAccess<'a> =
    &'a mut dyn FnMut(&mut dyn FnMut(&mut HashMap<ViewId, ViewRecovery>));
pub(crate) type StoreAccess<'a, R> =
    &'a mut dyn FnMut(&mut dyn FnMut(&RecoveryStore<'_>) -> R) -> R;

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_view_copy(
    with_map: MapAccess<'_>,
    with_store: StoreAccess<'_, Result<RecoveryWriteResult, NodeError>>,
    copy_key: &mut dyn FnMut(&RecoveryIdentity) -> Option<String>,
    view: ViewId,
    kind: &str,
    untitled_ext: &str,
    save_path: Option<&str>,
    bytes: &[u8],
    untitled_title: impl FnOnce() -> String,
) -> Result<RecoveryWriteResult, NodeError> {
    let mut barred = false;
    let mut identity = None;
    let mut existing_title = None;
    with_map(&mut |map| {
        if let Some(entry) = map.get(&view)
            && (entry.dropped.is_some() || entry.blocked)
        {
            barred = true;
            return;
        }
        let id = view_recovery_identity(map, view, kind, untitled_ext, save_path);
        if is_untitled_identity(&id) {
            existing_title = map.entry(view).or_default().title.clone();
        }
        identity = Some(id);
    });
    if barred {
        return Ok(RecoveryWriteResult::Superseded);
    }
    let identity = identity.expect("recovery identity");
    if let Some(key) = copy_key(&identity) {
        with_map(&mut |map| own(map, key.clone(), view, &identity));
    }
    let title =
        is_untitled_identity(&identity).then(|| existing_title.unwrap_or_else(untitled_title));
    with_store(&mut |store| {
        store.write_copy(
            &identity,
            bytes,
            &RecoveryWriteOptions {
                title: title.clone(),
                ..RecoveryWriteOptions::default()
            },
        )
    })
}

pub(crate) fn delete_owned(
    with_map: MapAccess<'_>,
    delete_one: &mut dyn FnMut(&RecoveryIdentity, RecoveryDeleteReason) -> bool,
    view: ViewId,
    reason: RecoveryDeleteReason,
    forget: bool,
) {
    let mut owned = Vec::new();
    with_map(&mut |map| {
        if let Some(entry) = map.get(&view) {
            owned = entry.owned.0.clone();
        }
    });
    let deleted: Vec<String> = owned
        .into_iter()
        .filter_map(|(key, identity)| delete_one(&identity, reason).then_some(key))
        .collect();
    if forget && !deleted.is_empty() {
        with_map(&mut |map| {
            if let Some(entry) = map.get_mut(&view) {
                entry.owned.retain(|(key, _)| !deleted.contains(key));
            }
        });
    }
}

pub(crate) fn finish_detached(
    recovery: Option<ViewRecovery>,
    dirty: bool,
    mut delete_one: impl FnMut(&RecoveryIdentity, RecoveryDeleteReason),
) {
    let Some(recovery) = recovery else { return };
    let reason = if recovery.dropped.is_some() {
        Some(RecoveryDeleteReason::DontSave)
    } else if !recovery.crashed && !dirty {
        Some(RecoveryDeleteReason::ClosedClean)
    } else {
        None
    };
    if let Some(reason) = reason {
        for (_, identity) in recovery.owned {
            delete_one(&identity, reason);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_view_open(
    with_map: MapAccess<'_>,
    with_store: StoreAccess<'_, Result<Option<Vec<u8>>, NodeError>>,
    copy_key: &mut dyn FnMut(&RecoveryIdentity) -> Option<String>,
    dialogs: &dyn Dialogs,
    lang: Lang,
    view: ViewId,
    kind: &str,
    file_path: &str,
    parent: Option<WindowId>,
) -> Option<Vec<u8>> {
    let mut decision = None;
    with_map(&mut |map| {
        let entry = map.entry(view).or_default();
        entry.blocked = false;
        decision = entry.decision.take();
    });
    if decision == Some(RecoveryOpenDecision::Original) {
        return None;
    }
    let identity = file_identity(kind, file_path);
    let key = copy_key(&identity);
    let mut elsewhere = false;
    if let Some(key) = key.as_deref() {
        with_map(&mut |map| {
            elsewhere = owned_elsewhere(map, view, key);
        });
    }
    if elsewhere {
        return None;
    }
    let dialog = HostMessageBox(dialogs);
    let parent = parent.map(Parent);
    let settled = with_store(&mut |store| {
        if decision == Some(RecoveryOpenDecision::Restore) && store.copy_info(&identity)?.is_some()
        {
            store.set_copy_state(&identity, RecoveryCopyState::RestoreChosen)?;
        }
        let result = resolve_recovery_on_open(&ResolveRecoveryOnOpenOptions {
            store,
            identity: &identity,
            dialog: &dialog,
            parent: parent.as_ref(),
            lang: lang.as_str(),
            document_name: None,
        })?;
        Ok(match result {
            RecoveryOpenResult::Restore { bytes, .. } => Some(bytes),
            RecoveryOpenResult::Original => None,
        })
    });
    match settled {
        Ok(Some(bytes)) => {
            if let Some(key) = key {
                with_map(&mut |map| own(map, key.clone(), view, &identity));
            }
            Some(bytes)
        }
        Ok(None) => None,
        Err(_) => {
            with_map(&mut |map| map.entry(view).or_default().blocked = true);
            None
        }
    }
}

pub(crate) fn view_file_renamed(
    with_map: MapAccess<'_>,
    with_store: StoreAccess<'_, ()>,
    view: ViewId,
    kind: &str,
    old_path: &str,
    new_path: &str,
) {
    let from = file_identity(kind, old_path);
    let mut from_key = None;
    with_store(&mut |store| from_key = store.copy_path(&from).ok());
    let Some(from_key) = from_key else { return };
    let mut owns = false;
    with_map(&mut |map| {
        owns = map
            .get(&view)
            .is_some_and(|v| v.owned.contains_key(&from_key));
    });
    if !owns {
        return;
    }
    let to = file_identity(kind, new_path);
    let mut read_bytes = None;
    let mut to_key = None;
    with_store(&mut |store| {
        read_bytes = store.read_copy(&from);
        if read_bytes.is_some() {
            to_key = store.copy_path(&to).ok();
        }
    });
    if let Some(bytes) = read_bytes {
        if let Some(key) = to_key {
            with_map(&mut |map| own(map, key.clone(), view, &to));
        }
        let mut written_ok = false;
        with_store(&mut |store| {
            written_ok = store
                .write_copy(&to, &bytes, &RecoveryWriteOptions::default())
                .is_ok();
        });
        if !written_ok {
            return;
        }
    }
    let mut deleted = false;
    with_store(&mut |store| {
        deleted = matches!(
            store.delete_copy(&from, RecoveryDeleteReason::Discarded),
            Ok(RecoveryDeleteResult::Deleted)
        );
    });
    if deleted {
        with_map(&mut |map| {
            if let Some(entry) = map.get_mut(&view) {
                entry.owned.remove(&from_key);
            }
        });
    }
}
