use super::*;
use crate::mindmap::recovery;
use crate::owned_rename::{RenameAuthority, RenameScope};

fn revision_effect<T>(
    scope: &RenameScope,
    document: &RendererGeneration,
    app: &MindmapApp,
    revision: &MapRevision,
    action: impl FnOnce() -> T,
) -> Result<T, IpcError> {
    scope.effect(|| {
        let state = app.0.state.borrow();
        let view = scope.destination().view;
        if !state
            .documents
            .get(&view)
            .is_some_and(|current| current.same_generation(document))
            || state.revisions.get(&view).copied() != Some(revision.revision)
            || state.save_path.get(&view) != revision.path.as_ref()
        {
            return Err(thrown("The map changed while the operation was pending"));
        }
        drop(state);
        Ok(action())
    })
}

fn rename_admission(
    scope: &RenameScope,
    document: RendererGeneration,
    app: &MindmapApp,
    revision: MapRevision,
) -> Admission {
    let core = app.0.services.core.clone();
    let scope = scope.clone();
    Arc::new(move |effect| {
        let (send, receive) = mpsc::sync_channel(1);
        let scope = scope.clone();
        let document = document.clone();
        let revision = revision.clone();
        core.post(Box::new(move || {
            let result = crate::mindmap::handle()
                .ok_or_else(|| thrown("The map application was released"))
                .and_then(|app| revision_effect(&scope, &document, &app, &revision, effect));
            let _ = send.send(result.map_err(|error| NodeError {
                code: None,
                message: error.message,
            }));
        }));
        receive.recv().map_err(|_| NodeError {
            code: None,
            message: "The map operation dispatcher was released".into(),
        })?
    })
}

impl MindmapApp {
    pub(in crate::mindmap) fn capture_save_owner(
        &self,
        view: ViewId,
        mut native: NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        let state = self.0.state.borrow();
        let lease = state
            .documents
            .get(&view)
            .ok_or_else(|| thrown("The map document was released"))?;
        if native.view != view
            || !native
                .context
                .renderer()
                .is_some_and(|renderer| renderer.is_active())
            || native
                .context
                .document_lease()
                .is_some_and(|captured| !captured.same_generation(lease))
        {
            return Err(thrown("The map owner belongs to another document"));
        }
        if native.context.document_lease().is_none() {
            native.context = native.context.with_document_lease(lease.clone());
        }
        Ok(native)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mindmap) fn rename_path(
        &self,
        view: ViewId,
        old: &str,
        new: &str,
        authority: RenameAuthority,
        destination: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<()>,
    ) {
        let document = match destination.context.document_lease().cloned() {
            Some(lease) => lease,
            None => return then(Err(thrown("The map document lease is unavailable"))),
        };
        let request = match RenameScope::new(
            &self.0.services,
            authority,
            destination,
            participants,
            cancel,
            pending,
            additional,
        ) {
            Ok(scope) => scope,
            Err(error) => return then(Err(error)),
        };
        let changed = request.effect(|| {
            let mut state = self.0.state.borrow_mut();
            if !state
                .documents
                .get(&view)
                .is_some_and(|lease| lease.same_generation(&document))
            {
                return Err(thrown("The map document was replaced"));
            }
            if state.save_path.get(&view).is_some_and(|path| path == old) {
                state.save_path.insert(view, new.to_owned());
            }
            if state.open_path.get(&view).is_some_and(|path| path == old) {
                state.open_path.insert(view, new.to_owned());
            }
            if let Some(allowed) = state.allowed.get_mut(&view)
                && allowed.contains(old)
            {
                allowed.insert(new.to_owned());
            }
            if let Some(states) = state.disk_states.get_mut(&view)
                && let Some(recorded) = states.remove(old)
            {
                states.insert(new.to_owned(), recorded);
            }
            for save in state.owned_saves.values_mut().filter(|save| {
                save.request.destination.view == view && save.request.pending.same_token(pending)
            }) {
                if save.baseline.as_deref() == Some(old) {
                    save.baseline = Some(new.to_owned());
                }
                if save.override_path.as_deref() == Some(old) {
                    save.override_path = Some(new.to_owned());
                }
            }
            let revision = state
                .revisions
                .get(&view)
                .copied()
                .ok_or_else(|| thrown("The map revision was released"))?;
            Ok((
                state
                    .recovery
                    .get(&view)
                    .map(|recovery| recovery.owned.clone())
                    .unwrap_or_default(),
                MapRevision {
                    revision,
                    path: state.save_path.get(&view).cloned(),
                },
            ))
        });
        let (owned, revision) = match changed {
            Ok(changed) => changed,
            Err(error) => return then(Err(error)),
        };
        let id = self.new_gen();
        self.0.state.borrow_mut().owned_renames.insert(id, then);
        let previous = old.to_owned();
        let target = new.to_owned();
        let target_for_reply = target.clone();
        let shared_recovery = self.0.recovery_state.clone();
        let directory = self.user_data_dir();
        let admission = rename_admission(&request, document.clone(), self, revision.clone());
        self.offload(
            move || {
                migrate_recovery(
                    &shared_recovery,
                    &directory,
                    &previous,
                    &target,
                    &owned,
                    &admission,
                )
            },
            move |app, outcome| {
                let result = outcome
                    .and_then(|migrated| {
                        revision_effect(&request, &document, app, &revision, || {
                            let mut state = app.0.state.borrow_mut();
                            if let Some((old_key, target, deleted)) = migrated
                                && let Some(recovery) = state.recovery.get_mut(&view)
                            {
                                if let Some((key, identity)) = target {
                                    match recovery
                                        .owned
                                        .iter_mut()
                                        .find(|(candidate, _)| candidate == &key)
                                    {
                                        Some(entry) => entry.1 = identity,
                                        None => recovery.owned.push((key, identity)),
                                    }
                                }
                                if deleted {
                                    recovery.owned.retain(|(key, _)| key != &old_key);
                                }
                            }
                            Ok(())
                        })
                    })
                    .and_then(|result| result)
                    .and_then(|()| {
                        request.emit("mindmap:file-renamed", vec![string(target_for_reply)])
                    });
                let then = app.0.state.borrow_mut().owned_renames.remove(&id);
                if let Some(then) = then {
                    then(result);
                }
            },
        );
    }
}

type Migration = Option<(
    String,
    Option<(
        String,
        main_core::packages::electron_utils::recovery_store::RecoveryIdentity,
    )>,
    bool,
)>;

fn migrate_recovery(
    shared: &crate::host::RecoveryStateHost,
    directory: &str,
    old: &str,
    new: &str,
    owned: &crate::view_recovery::OwnedCopies,
    admission: &Admission,
) -> Result<Migration, IpcError> {
    use main_core::packages::electron_utils::atomic_write::owned::{write_file, write_json};
    let from = recovery::file_identity(old);
    let to = recovery::file_identity(new);
    let owned = owned.clone();
    let prepared = crate::owned_recovery::with_recovery_store_admitted(
        shared,
        directory,
        admission,
        move |store| {
            let from_key = store.copy_path(&from)?;
            if !owned.contains_key(&from_key) {
                return Ok(None);
            }
            let to_key = store.copy_path(&to)?;
            let plan = store
                .prepare_write(&to, &Default::default())?
                .ok_or_else(|| NodeError {
                    code: None,
                    message: "The recovery migration was superseded".into(),
                })?;
            Ok(Some((from_key, to_key, plan)))
        },
    )
    .map_err(|error| thrown(error.message))?;
    let Some((from_key, to_key, plan)) = prepared else {
        return Ok(None);
    };
    let mut migrated = None;
    if let Ok(bytes) = std::fs::read(&from_key) {
        let checked = recovery_ticket_admission(
            admission.clone(),
            shared.clone(),
            directory.to_owned(),
            plan.ticket().clone(),
        );
        plan.write_via(
            &bytes,
            &mut |path, metadata| write_json(path, metadata, checked.clone()),
            &mut |path, bytes| write_file(path, bytes, checked.clone()),
        )
        .map_err(|error| thrown(error.message))?;
        migrated = Some((to_key, recovery::file_identity(new)));
    }
    let deleted = crate::owned_recovery::delete_copies(
        shared,
        directory,
        &[recovery::file_identity(old)],
        RecoveryDeleteReason::Discarded,
        admission,
    )
    .map_err(|error| thrown(error.message))?;
    Ok(Some((
        from_key,
        migrated,
        deleted.first().is_some_and(|copy| !copy.refused),
    )))
}

fn recovery_ticket_admission(
    base: Admission,
    shared: crate::host::RecoveryStateHost,
    directory: String,
    ticket: main_core::packages::electron_utils::recovery_store::RecoveryWriteTicket,
) -> Admission {
    Arc::new(move |effect| {
        let mut effect = Some(effect);
        let ticket = ticket.clone();
        crate::owned_recovery::with_recovery_store_admitted(
            &shared,
            &directory,
            &base,
            move |store| {
                if !store.write_ticket_is_current(&ticket) {
                    return Err(NodeError {
                        code: None,
                        message: "The recovery migration was superseded".into(),
                    });
                }
                Ok(effect.take().expect("ticket effect")())
            },
        )
    })
}
