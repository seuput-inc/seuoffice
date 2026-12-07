use super::*;
use crate::owned_close::{self, CloseChoice, OwnedCloseEntry};
use shell_contract::WindowId;

pub(in crate::diagram) struct PendingClose(OwnedCloseEntry);

impl PendingClose {
    pub(in crate::diagram) fn cancel_and_finish(self) {
        self.0.cancel_and_finish("The diagram view was closed");
    }
}

impl DiagramViews {
    fn finish_owned_close(&self, view: ViewId, id: &str, result: Result<bool, IpcError>) {
        if let Some(close) =
            self.with_state(|state| state.views.get_mut(&view)?.owned_closes.remove(id))
        {
            let result = close.0.scope.effect(|| result);
            (close.0.done)(result);
            close.0.scope.pending.cancel();
        }
    }

    pub(in crate::diagram) fn request_owned_close(
        &self,
        view: ViewId,
        parent: Option<WindowId>,
        origin: NativeRequestOwner,
        cancel: CancelToken,
        then: Then<bool>,
    ) {
        let prepared = (|| {
            let effects = self
                .0
                .services
                .hosts
                .need::<OwnedEffectsHost>(Batch::D1)
                .map_err(|_| thrown("Native close effects are unavailable"))?;
            let generation = self
                .0
                .services
                .views
                .renderer_generation(view)
                .ok_or_else(|| thrown("The diagram renderer is unavailable"))?;
            let destination = effects.capture_owner(view, &generation).map_err(thrown)?;
            let (document, dirty, writable) = self
                .with_state(|state| {
                    let entry = state.views.get(&view)?;
                    Some((entry.document.clone()?, entry.dirty, entry.may_write()))
                })
                .ok_or_else(|| thrown("The diagram is no longer open"))?;
            let scope = OwnedSave::new(origin, destination, cancel, document, effects)?;
            Ok::<_, IpcError>((scope, dirty && writable))
        })();
        let (scope, dirty) = match prepared {
            Ok(value) => value,
            Err(error) => return then(Err(error)),
        };
        let origin = match scope.authority.renderer() {
            Ok(owner) => owner.clone(),
            Err(error) => return then(Err(error)),
        };
        if !dirty {
            let result = scope.effect(|| Ok(true));
            then(result);
            scope.pending.cancel();
            return;
        }
        let id = self.0.shell.random_uuid();
        if self.with_state(|state| state.view(view).owned_closes.contains_key(&id)) {
            return then(Err(thrown("Duplicate diagram close request")));
        }
        let instance = self.0.id;
        let core = self.0.services.core.clone();
        let req_id = id.clone();
        let subscriptions = owned_close::watch_losses(&scope, true, move || {
            let req = req_id.clone();
            core.post(Box::new(move || {
                if let Some(views) = super::super::lookup(instance) {
                    views.finish_owned_close(
                        view,
                        &req,
                        Err(thrown("The close owner was released")),
                    );
                }
            }));
        });
        self.with_state(|state| {
            state.view(view).owned_closes.insert(
                id.clone(),
                PendingClose(OwnedCloseEntry::new(scope.clone(), then, subscriptions)),
            );
        });
        let options = owned_close::unsaved_dialog(
            self.tm("closeUnsavedMsg"),
            self.tm("closeUnsavedDetail"),
            self.tm("btnSave"),
            self.tm("btnDontSave"),
            self.tm("btnCancel"),
        );
        let core = self.0.services.core.clone();
        let completion_scope = scope.clone();
        owned_close::prompt_via_ui(
            &scope,
            self.0.dialogs.clone(),
            parent,
            options,
            Box::new(move |choice| {
                core.post(Box::new(move || {
                    let Some(views) = super::super::lookup(instance) else {
                        return;
                    };
                    let choice = match choice.and_then(|c| completion_scope.check().map(|()| c)) {
                        Ok(c) => c,
                        Err(error) => return views.finish_owned_close(view, &id, Err(error)),
                    };
                    match choice {
                        CloseChoice::Cancel => views.finish_owned_close(view, &id, Ok(false)),
                        CloseChoice::DontSave => {
                            views.discard_owned_close(view, id, completion_scope)
                        }
                        CloseChoice::Save => {
                            let close_id = id.clone();
                            views.request_owned_save_in(
                                view,
                                SaveMode::Save,
                                None,
                                Some(origin.clone()),
                                completion_scope.cancel.clone(),
                                Some(completion_scope),
                                Box::new(move |result| {
                                    if let Some(views) = super::super::lookup(instance) {
                                        views.finish_owned_close(view, &close_id, result);
                                    }
                                }),
                            );
                        }
                    }
                }));
            }),
        );
    }

    fn discard_owned_close(&self, view: ViewId, id: String, scope: OwnedSave) {
        let owned = self.with_state(|state| {
            state
                .recovery
                .get(&view)
                .map(|entry| entry.owned.values().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        });
        let shared = self.0.recovery_state.clone();
        let dir = self.user_data_dir();
        let core = self.0.services.core.clone();
        let instance = self.0.id;
        self.0.services.workers.spawn(Box::new(move || {
            let result = with_recovery(&shared, &dir, |store| {
                for identity in owned {
                    let _ = store.delete_copy_authorized(
                        &identity,
                        main_core::packages::electron_utils::recovery_store::RecoveryDeleteReason::DontSave,
                        &mut |effect| {
                            scope
                                .effect(|| {
                                    effect();
                                    Ok(())
                                })
                                .map_err(|error| main_core::node_fs::NodeError {
                                    code: None,
                                    message: error.message,
                                })
                        },
                    );
                    scope.check()?;
                }
                scope.check()
            });
            core.post(Box::new(move || {
                let Some(views) = super::super::lookup(instance) else {
                    return;
                };
                let result = result.and_then(|()| {
                    scope.effect(|| {
                        Ok(views.with_state(|state| {
                            let generation = state.next_generation();
                            state.recovery_of(view).dropped = Some(generation);
                            generation
                        }))
                    })
                });
                let generation = match result {
                    Ok(generation) => generation,
                    Err(error) => return views.finish_owned_close(view, &id, Err(error)),
                };
                let mut hold = scope.clone();
                // This is the original recovery hold, not a child save or its parent close.
                hold.pending = CancelToken::default();
                views.after(super::super::recovery::DONT_SAVE_HOLD, move |views| {
                    let held = hold.effect(|| {
                        Ok(views.with_state(|state| match state.recovery.get_mut(&view) {
                            Some(entry) if entry.dropped == Some(generation) => {
                                entry.dropped = None;
                                true
                            }
                            _ => false,
                        }))
                    });
                    if matches!(held, Ok(true)) {
                        let _ = hold.emit(&hold.destination, "diagram:recovery-reset", vec![]);
                    }
                    hold.pending.cancel();
                });
                views.finish_owned_close(view, &id, Ok(true));
            }));
        }));
    }
}
