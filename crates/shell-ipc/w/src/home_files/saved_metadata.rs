use super::*;
use crate::tabs::owned_saved::SavedAuthority;
use main_core::{
    docs::starred_files::write_starred_items_with,
    packages::electron_utils::atomic_write::{WriteAdmission, write_json_atomic_authorized},
    shell::recent_files::metadata,
};
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    NativeEditorCommand, NativeInvocationOperation, NativeRequestOwner, NativeSaveDestination,
    NativeSavedDocument, RecoverySeedReceipt,
};
use shell_contract::runtime::{CancelToken, Thread};

#[derive(Clone)]
pub(super) enum RecentEdit {
    Record(String),
    Remove(Vec<String>),
    Replace(String, String),
}
#[derive(Clone)]
pub(super) enum StarredEdit {
    Toggle(String),
    Remove(Vec<String>),
    Rename(String, String),
    Assign(Vec<String>, Option<String>),
}

impl RecentEdit {
    fn next(&self, recent: Vec<String>) -> Option<Vec<String>> {
        match self {
            Self::Record(path) => {
                if recent.first() == Some(path) {
                    return None;
                }
                let mut next = Vec::with_capacity((recent.len() + 1).min(RECENT_LIMIT));
                next.push(path.clone());
                next.extend(
                    recent
                        .into_iter()
                        .filter(|item| item != path)
                        .take(RECENT_LIMIT - 1),
                );
                Some(next)
            }
            Self::Remove(paths) => Some(
                recent
                    .into_iter()
                    .filter(|path| !paths.contains(path))
                    .collect(),
            ),
            Self::Replace(old, new) => Some(
                recent
                    .into_iter()
                    .map(|path| if &path == old { new.clone() } else { path })
                    .collect(),
            ),
        }
    }
}

impl StarredEdit {
    fn next(&self, items: &[StarredItem]) -> Option<Vec<StarredItem>> {
        match self {
            Self::Toggle(path) => Some(toggle_starred_item(items, path)),
            Self::Remove(paths) => drop_starred_items(items, paths),
            Self::Rename(old, new) => rename_starred_item(items, old, new),
            Self::Assign(paths, group) => assign_starred_group(items, paths, group.as_deref()),
        }
    }
}

fn recent_io(
    path: &str,
    edit: RecentEdit,
    write: &mut dyn FnMut(&str, &JsonValue) -> Result<(), NodeError>,
) -> Result<bool, NodeError> {
    let Some(next) = edit.next(read_recent(path)) else {
        return Ok(false);
    };
    write(
        path,
        &JsonValue::Array(next.into_iter().map(JsonValue::String).collect()),
    )?;
    Ok(true)
}
fn starred_io(
    path: &str,
    edit: StarredEdit,
    write: &mut dyn FnMut(&str, &JsonValue) -> Result<(), NodeError>,
) -> Result<bool, NodeError> {
    let Some(next) = edit.next(&read_starred_items(path)) else {
        return Ok(false);
    };
    write_starred_items_with(path, &next, write)?;
    Ok(true)
}

pub(super) fn recent_sync(path: &str, edit: RecentEdit) -> Result<bool, NodeError> {
    let io_path = path.to_owned();
    metadata::run_sync(path, move || {
        recent_io(&io_path, edit, &mut write_json_atomic)
    })
}
pub(super) fn starred_sync(path: &str, edit: StarredEdit) -> Result<bool, NodeError> {
    let io_path = path.to_owned();
    metadata::run_sync(path, move || {
        starred_io(&io_path, edit, &mut write_json_atomic)
    })
}

pub(super) enum Edit {
    Recent(RecentEdit),
    Starred(StarredEdit),
}
#[derive(Debug)]
pub enum Failure {
    Authority(String),
    Io(NodeError),
}

#[derive(Clone)]
enum MetadataAuthority {
    Saved(Box<SavedAuthority>),
    SavedDocument {
        document: NativeSavedDocument,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    },
    Native {
        operation: NativeInvocationOperation,
        expected: NativeEditorCommand,
        effects: OwnedEffectsHost,
    },
}

fn admit_once<T>(
    action: impl FnOnce() -> Result<T, String>,
    repeated: &str,
    refused: &str,
    gate: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
) -> Result<T, String> {
    let mut action = Some(action);
    let mut value = None;
    gate(&mut || {
        value = Some(action.take().ok_or(repeated)?()?);
        Ok(())
    })?;
    value.ok_or_else(|| refused.to_owned())
}

impl MetadataAuthority {
    fn with<T>(&self, action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        match self {
            Self::Saved(authority) => authority.with(action),
            Self::SavedDocument {
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => {
                let extra: Vec<_> = additional.iter().collect();
                admit_once(
                    action,
                    "saved metadata admission was repeated",
                    "saved metadata effect was not admitted",
                    |run| {
                        effects.with_native_saved_document_input(
                            document,
                            participants,
                            cancel,
                            pending,
                            &extra,
                            &mut |_| run(),
                        )
                    },
                )
            }
            Self::Native {
                operation,
                expected,
                effects,
            } => admit_once(
                action,
                "native metadata admission was repeated",
                "native metadata effect was not admitted",
                |run| {
                    effects.with_native_command_preparation_effect(
                        operation,
                        expected,
                        &[],
                        operation.cancel(),
                        operation.shutdown(),
                        run,
                    )
                },
            ),
        }
    }
    fn check(&self) -> Result<(), String> {
        self.with(|| Ok(()))
    }
}
impl From<SavedAuthority> for MetadataAuthority {
    fn from(authority: SavedAuthority) -> Self {
        Self::Saved(Box::new(authority))
    }
}

/// Invoked on core. All IO, including native fallback descriptor writes, stays
/// in the same actual-path FIFO used by the legacy callers above.
fn owned(
    path: String,
    edit: Edit,
    authority: MetadataAuthority,
    core: Arc<dyn shell_contract::runtime::Thread>,
    done: impl FnOnce(Result<bool, Failure>) + 'static,
) {
    let done = back_to_core(core, done);
    let io_path = path.clone();
    metadata::submit(
        &path,
        move || {
            let mut refusal = None;
            let mut admit = |effect: &mut dyn FnMut()| {
                authority
                    .with(|| {
                        effect();
                        Ok(())
                    })
                    .map_err(|message| {
                        refusal = Some(message.clone());
                        main_core::node_fs::node_error(
                            &std::io::Error::other(message),
                            "write",
                            &io_path,
                        )
                    })
            };
            let mut write = |path: &str, value: &JsonValue| {
                write_json_atomic_authorized(path, value, &mut admit as &mut WriteAdmission<'_>)
            };
            let result = match edit {
                Edit::Recent(edit) => recent_io(&io_path, edit, &mut write),
                Edit::Starred(edit) => starred_io(&io_path, edit, &mut write),
            };
            Ok(match refusal {
                Some(message) => Err(Failure::Authority(message)),
                None => result.map_err(Failure::Io),
            })
        },
        move |result| done(result.unwrap_or_else(|error| Err(Failure::Io(error)))),
    );
}

pub struct PreparedRecent {
    path: String,
    core: Arc<dyn shell_contract::runtime::Thread>,
    authority: MetadataAuthority,
    refresh: Option<OwnedHomeRefresh>,
}

fn native_recent_matches(expected: &shell_contract::ipc::NativeEditorCommand, path: &str) -> bool {
    matches!(expected,shell_contract::ipc::NativeEditorCommand::OpenFile { path:selected,.. }
        if selected.as_path()==std::path::Path::new(path))
}

impl PreparedRecent {
    pub fn record(self, path: String, done: Box<dyn FnOnce(Result<(), String>)>) {
        let Self {
            path: recent,
            core,
            authority,
            refresh,
        } = self;
        if let MetadataAuthority::Native { expected, .. } = &authority
            && !native_recent_matches(expected, &path)
        {
            return done(Err(
                "The recent file does not match the selected native open command".into(),
            ));
        }
        if let MetadataAuthority::Saved(saved) = &authority
            && let Some(revision) = &saved.existing
        {
            let snapshot = match revision.snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => return done(Err(error)),
            };
            if snapshot.selection().path() != std::path::Path::new(&path) {
                return done(Err(
                    "The recent file does not match the selected save destination".into(),
                ));
            }
        }
        if let MetadataAuthority::SavedDocument { document, .. } = &authority
            && document.target().path().path() != std::path::Path::new(&path)
        {
            return done(Err(
                "The recent file does not match the loaded committed document.".into(),
            ));
        }
        let checked = authority.clone();
        owned(
            recent,
            Edit::Recent(RecentEdit::Record(path)),
            authority,
            core,
            move |result| {
                if let Err(error) = checked.check() {
                    done(Err(error));
                    return;
                }
                match result {
                    Err(Failure::Authority(error)) => done(Err(error)),
                    Ok(false) => done(Ok(())),
                    Ok(true) | Err(Failure::Io(_)) => match refresh {
                        Some(refresh) => refresh(done),
                        None => done(Ok(())),
                    },
                }
            },
        );
    }
}

macro_rules! impl_prepare_saved_variants {
    (
        $build:ident -> $ret:ty;
        owned = $m_owned:ident,
        many = $m_many:ident,
        extra = $m_extra:ident,
        recovery = $m_recovery:ident,
        existing = $m_existing:ident $(,)?
    ) => {
        pub fn $m_owned(
            &self,
            origin: &NativeRequestOwner,
            destination: &NativeRequestOwner,
            cancel: &CancelToken,
            pending: &CancelToken,
            effects: &OwnedEffectsHost,
        ) -> Result<$ret, String> {
            self.$m_extra(origin, destination, &[], cancel, pending, &[], effects)
        }

        pub fn $m_many(
            &self,
            origin: &NativeRequestOwner,
            destination: &NativeRequestOwner,
            participants: &[NativeRequestOwner],
            cancel: &CancelToken,
            pending: &CancelToken,
            effects: &OwnedEffectsHost,
        ) -> Result<$ret, String> {
            self.$m_extra(
                origin,
                destination,
                participants,
                cancel,
                pending,
                &[],
                effects,
            )
        }

        #[allow(clippy::too_many_arguments)]
        pub fn $m_extra(
            &self,
            origin: &NativeRequestOwner,
            destination: &NativeRequestOwner,
            participants: &[NativeRequestOwner],
            cancel: &CancelToken,
            pending: &CancelToken,
            additional: &[CancelToken],
            effects: &OwnedEffectsHost,
        ) -> Result<$ret, String> {
            self.$build(
                SavedAuthority::new_extra(
                    origin.clone(),
                    destination.clone(),
                    participants.to_vec(),
                    cancel.clone(),
                    pending.clone(),
                    additional.to_vec(),
                    effects.clone(),
                ),
                || {
                    self.host.prepare_recents_changed_many_owned_extra(
                        origin,
                        destination,
                        participants,
                        cancel,
                        pending,
                        additional,
                        effects,
                    )
                },
            )
        }

        pub fn $m_recovery(
            &self,
            receipt: &RecoverySeedReceipt,
            receiver: &NativeRequestOwner,
            cancel: &CancelToken,
            pending: &CancelToken,
            effects: &OwnedEffectsHost,
        ) -> Result<$ret, String> {
            self.$build(
                SavedAuthority::recovery(
                    receipt.clone(),
                    receiver.clone(),
                    cancel.clone(),
                    pending.clone(),
                    effects.clone(),
                ),
                || {
                    self.host.prepare_recents_changed_recovery(
                        receipt, receiver, cancel, pending, effects,
                    )
                },
            )
        }

        pub fn $m_existing(
            &self,
            destination: &NativeSaveDestination,
            participants: &[NativeRequestOwner],
            cancel: &CancelToken,
            pending: &CancelToken,
            additional: &[CancelToken],
            effects: &OwnedEffectsHost,
        ) -> Result<$ret, String> {
            self.$build(
                SavedAuthority::existing(
                    destination.clone(),
                    participants.to_vec(),
                    cancel.clone(),
                    pending.clone(),
                    additional.to_vec(),
                    effects.clone(),
                ),
                || {
                    self.host.prepare_recents_changed_existing_document(
                        destination.binding(),
                        participants,
                        cancel,
                        pending,
                        additional,
                        effects,
                    )
                },
            )
        }
    };
}

impl Home {
    fn prepare_recent(
        &self,
        authority: impl Into<MetadataAuthority>,
        refresh: impl FnOnce() -> Result<Option<OwnedHomeRefresh>, String>,
    ) -> Result<PreparedRecent, String> {
        let authority = authority.into();
        authority.check()?;
        Ok(PreparedRecent {
            path: self.recent_path.clone(),
            core: self.core.clone(),
            authority,
            refresh: refresh()?,
        })
    }

    fn prepare_moved(
        &self,
        authority: SavedAuthority,
        refresh: impl FnOnce() -> Result<Option<OwnedHomeRefresh>, String>,
    ) -> Result<PreparedMovedMetadata, String> {
        authority.check()?;
        Ok(PreparedMovedMetadata {
            recent: self.recent_path.clone(),
            starred: self.starred_path.clone(),
            core: self.core.clone(),
            authority,
            refresh: refresh()?,
        })
    }

    impl_prepare_saved_variants! {
        prepare_recent -> PreparedRecent;
        owned = prepare_record_recent_file_owned,
        many = prepare_record_recent_file_many_owned,
        extra = prepare_record_recent_file_many_owned_extra,
        recovery = prepare_record_recent_file_recovery,
        existing = prepare_record_recent_file_existing_document,
    }

    impl_prepare_saved_variants! {
        prepare_moved -> PreparedMovedMetadata;
        owned = prepare_moved_metadata_owned,
        many = prepare_moved_metadata_many_owned,
        extra = prepare_moved_metadata_many_owned_extra,
        recovery = prepare_moved_metadata_recovery,
        existing = prepare_moved_metadata_existing_document,
    }

    /// Bind post-open metadata to the actual loaded target and its Drive lineage.
    pub fn prepare_record_recent_file_saved_document(
        &self,
        document: &NativeSavedDocument,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        effects: &OwnedEffectsHost,
    ) -> Result<PreparedRecent, String> {
        self.prepare_recent(
            MetadataAuthority::SavedDocument {
                document: document.clone(),
                participants: participants.to_vec(),
                cancel: cancel.clone(),
                pending: pending.clone(),
                additional: additional.to_vec(),
                effects: effects.clone(),
            },
            || {
                self.host.prepare_recents_changed_saved_document(
                    document,
                    participants,
                    cancel,
                    pending,
                    additional,
                    effects,
                )
            },
        )
    }

    pub fn prepare_record_recent_file_native(
        &self,
        operation: &NativeInvocationOperation,
        expected: &NativeEditorCommand,
        effects: &OwnedEffectsHost,
    ) -> Result<PreparedRecent, String> {
        if !matches!(expected, NativeEditorCommand::OpenFile { .. }) {
            return Err("The native command does not select a file".into());
        }
        self.prepare_recent(
            MetadataAuthority::Native {
                operation: operation.clone(),
                expected: expected.clone(),
                effects: effects.clone(),
            },
            || {
                self.host
                    .prepare_recents_changed_native(operation, expected, effects)
            },
        )
    }
}

pub struct PreparedMovedMetadata {
    recent: String,
    starred: String,
    core: Arc<dyn Thread>,
    authority: SavedAuthority,
    refresh: Option<OwnedHomeRefresh>,
}

impl PreparedMovedMetadata {
    pub fn replace(self, old: String, new: String, done: Box<dyn FnOnce(Result<(), Failure>)>) {
        let Self {
            recent,
            starred,
            core,
            authority,
            refresh,
        } = self;
        let next_core = core.clone();
        let next_authority = authority.clone();
        let old_starred = old.clone();
        let new_starred = new.clone();
        owned(
            recent,
            Edit::Recent(RecentEdit::Replace(old, new)),
            authority.into(),
            core,
            move |result| {
                if let Err(error) = result {
                    return done(Err(error));
                }
                let checked = next_authority.clone();
                owned(
                    starred,
                    Edit::Starred(StarredEdit::Rename(old_starred, new_starred)),
                    next_authority.into(),
                    next_core,
                    move |result| {
                        if let Err(error) = result {
                            return done(Err(error));
                        }
                        if let Err(error) = checked.check() {
                            return done(Err(Failure::Authority(error)));
                        }
                        match refresh {
                            Some(refresh) => refresh(Box::new(move |result| {
                                done(result.map_err(Failure::Authority))
                            })),
                            None => done(Ok(())),
                        }
                    },
                );
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_record_remove_replace_order_and_limit_are_preserved() {
        assert!(
            RecentEdit::Record("a".into())
                .next(vec!["a".into(), "b".into()])
                .is_none()
        );
        let current = vec!["b".into(), "a".into(), "c".into(), "a".into()];
        assert_eq!(
            RecentEdit::Record("a".into()).next(current).unwrap(),
            ["a", "b", "c"]
        );
        assert_eq!(
            RecentEdit::Replace("a".into(), "b".into())
                .next(vec!["a".into(), "b".into()])
                .unwrap(),
            ["b", "b"]
        );
        assert_eq!(
            RecentEdit::Remove(vec!["a".into()])
                .next(vec!["a".into(), "b".into()])
                .unwrap(),
            ["b"]
        );
        let current = (0..120).map(|n| n.to_string()).collect();
        assert_eq!(
            RecentEdit::Record("fresh".into())
                .next(current)
                .unwrap()
                .len(),
            100
        );
    }

    #[test]
    fn native_recent_file_must_be_the_exact_selected_open_path() {
        use shell_contract::{Surface, ipc::NativeEditorCommand};
        let command = NativeEditorCommand::OpenFile {
            surface: Surface::Docs,
            path: "folder/document.docx".into(),
        };
        assert!(native_recent_matches(&command, "folder/document.docx"));
        assert!(!native_recent_matches(&command, "folder/other.docx"));
        assert!(!native_recent_matches(
            &NativeEditorCommand::OpenHelp { topic: None },
            "folder/document.docx"
        ));
    }
}
