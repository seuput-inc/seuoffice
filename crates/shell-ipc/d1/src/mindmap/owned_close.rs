use super::*;
use crate::mindmap::app::{DONT_SAVE_HOLD, TimerJob};
use crate::owned_close::{self, CloseChoice, OwnedCloseEntry};
use shell_contract::WindowId;

pub(in crate::mindmap) type PendingClose = OwnedCloseEntry;

impl MindmapApp {
    pub(in crate::mindmap) fn request_close_owned(
        &self,
        view: ViewId,
        parent: Option<WindowId>,
        origin: NativeRequestOwner,
        cancel: CancelToken,
        done: Then<bool>,
    ) {
        if !self.is_alive(view) {
            return done(Ok(true));
        }
        let request = match self.capture_save(view, origin, cancel) {
            Ok(request) => request,
            Err(error) => return done(Err(error)),
        };
        if !self.may_write(view) || !self.is_dirty(view) {
            return done(request.effect(|| Ok(true)));
        }
        let id = self.new_gen();
        let core = self.0.services.core.clone();
        let losses = owned_close::watch_losses(&request, true, move || {
            core.post(Box::new(move || {
                crate::mindmap::with_app(|app| {
                    app.finish_owned_close(id, Err(thrown("The close owner was released")))
                })
            }));
        });
        self.0
            .state
            .borrow_mut()
            .owned_closes
            .insert(id, OwnedCloseEntry::new(request.clone(), done, losses));
        let options = owned_close::unsaved_dialog(
            self.tm("closeUnsavedMsg"),
            self.tm("closeUnsavedDetail"),
            self.tm("btnSave"),
            self.tm("btnDontSave"),
            self.tm("btnCancel"),
        );
        let core = self.0.services.core.clone();
        owned_close::prompt_dialog(
            &request,
            &self.0.dialogs,
            parent,
            options,
            Box::new(move |choice| {
                core.post(Box::new(move || {
                    crate::mindmap::with_app(|app| match choice {
                        Err(error) => app.finish_owned_close(id, Err(error)),
                        Ok(CloseChoice::Cancel) => app.finish_owned_close(id, Ok(false)),
                        Ok(CloseChoice::DontSave) => app.discard_owned_close(id),
                        Ok(CloseChoice::Save) => app.save_owned_close(id),
                    })
                }))
            }),
        );
    }

    fn save_owned_close(&self, id: u64) {
        let Some(request) = self
            .0
            .state
            .borrow()
            .owned_closes
            .get(&id)
            .map(|close| close.scope.clone())
        else {
            return;
        };
        let app = self.clone();
        let origin = match request.authority.renderer() {
            Ok(origin) => origin.clone(),
            Err(error) => return self.finish_owned_close(id, Err(error)),
        };
        self.request_save_owned(
            request.destination.view,
            SaveMode::Save,
            origin,
            request.cancel,
            None,
            Box::new(move |answer| app.finish_owned_close(id, answer)),
        );
    }

    fn discard_owned_close(&self, id: u64) {
        let Some(request) = self
            .0
            .state
            .borrow()
            .owned_closes
            .get(&id)
            .map(|close| close.scope.clone())
        else {
            return;
        };
        let view = request.destination.view;
        let revision = match MapRevision::capture(self, &request) {
            Ok(revision) => revision,
            Err(error) => return self.finish_owned_close(id, Err(error)),
        };
        let copies = self
            .0
            .state
            .borrow()
            .recovery
            .get(&view)
            .map(|recovery| {
                recovery
                    .owned
                    .iter()
                    .map(|(_, identity)| identity.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let shared = self.0.recovery_state.clone();
        let directory = self.user_data_dir();
        let admission = revision.admission(self, &request);
        self.offload(
            move || {
                crate::owned_recovery::delete_copies(
                    &shared,
                    &directory,
                    &copies,
                    RecoveryDeleteReason::DontSave,
                    &admission,
                )
                .map_err(|error| thrown(error.message))
            },
            move |app, answer| {
                let answer = answer.and_then(|_| {
                    revision.effect(app, &request, || {
                        let hold = app.new_gen();
                        app.0
                            .state
                            .borrow_mut()
                            .recovery
                            .entry(view)
                            .or_default()
                            .dropped = Some(hold);
                        app.0
                            .state
                            .borrow_mut()
                            .owned_holds
                            .insert(hold, request.destination.clone());
                        app.schedule(DONT_SAVE_HOLD, TimerJob::OwnedDropHold(hold));
                        true
                    })
                });
                app.finish_owned_close(id, answer);
            },
        );
    }

    fn finish_owned_close(&self, id: u64, answer: Result<bool, IpcError>) {
        let Some(close) = self.0.state.borrow_mut().owned_closes.remove(&id) else {
            return;
        };
        let answer = answer.and_then(|ok| close.scope.effect(|| Ok(ok)));
        close.scope.pending.cancel();
        (close.done)(answer);
    }

    pub(in crate::mindmap) fn owned_hold_ended(&self, hold: u64) {
        let Some(owner) = self.0.state.borrow_mut().owned_holds.remove(&hold) else {
            return;
        };
        let Some(lease) = owner.context.document_lease() else {
            return;
        };
        let current = self
            .0
            .state
            .borrow()
            .documents
            .get(&owner.view)
            .is_some_and(|document| document.same_generation(lease));
        if !current {
            return;
        }
        let Some(effects) = self.0.services.hosts.get::<OwnedEffectsHost>() else {
            return;
        };
        let Some(lifetime) = owner.loss_token() else {
            return;
        };
        let accepted = effects.with_owned_effect(&owner, &owner, &lifetime, &lifetime, &mut || {
            let mut state = self.0.state.borrow_mut();
            let Some(recovery) = state.recovery.get_mut(&owner.view) else {
                return Err("The recovery hold was released".into());
            };
            if recovery.dropped != Some(hold) {
                return Err("The recovery hold was replaced".into());
            }
            recovery.dropped = None;
            Ok(())
        });
        if accepted.is_ok() {
            let _ = effects.emit_owned(
                &owner,
                &owner,
                &lifetime,
                &lifetime,
                "mindmap:recovery-reset",
                Vec::new(),
            );
        }
    }
}
