use super::generated_cleanup::GeneratedCleanupCoordinator;
use super::*;
use crate::tabs::activation::TabActivationAuthority;
use crate::tabs::host::{
    CapturedSavedShell, EditorSeedRollbackStore, GeneratedPrecloseBarrier,
    GeneratedPrecloseInstaller, NativeBrowserRegistration, PreparedSavedView, RetainedSpareBinding,
    SavedViewLoaded, ShellWindow, ViewCreationCleanup, ViewCreationFailure,
};
use main_core::shell::tab_manager::ViewCreationCleanupState;
use shell_contract::hosts::{
    CommittedGeneratedPath, GeneratedPathOutcome, OwnedEffectsHost, PdfReloadAccepted,
    PdfReloadHost,
};
use shell_contract::ipc::{NativeSavedInput, NativeSavedPath};
use std::rc::Rc;
use std::sync::Arc;

pub(super) type SavedDone = Box<dyn FnOnce(Result<GeneratedPathOutcome, String>)>;
type SavedOpenDone = Box<dyn FnOnce(Result<GeneratedPathOutcome, String>) + Send>;

/// The native close of a saved view runs the coordinator's preclose first, so
/// the manager record and the captured survivors are prepared before the
/// browser is claimed and closed.
fn gated_cleanup(
    barrier: GeneratedPrecloseBarrier,
    cleanup: ViewCreationCleanup,
) -> ViewCreationCleanup {
    Arc::new(
        move |done: Box<
            dyn FnOnce(Result<shell_contract::ipc::NativeBrowserRetirement, String>) + Send,
        >| {
            let cleanup = cleanup.clone();
            barrier(Box::new(move |result| match result {
                Ok(()) => cleanup(done),
                Err(error) => done(Err(error)),
            }));
        },
    )
}

impl TabsState {
    /// The saved file is already open in a non-PDF tab: that tab is the
    /// generated result, so it activates under the saved request's shell owner
    /// and the caller is answered `Opened` for it.
    #[allow(clippy::too_many_arguments)]
    fn show_existing_saved_tab(
        &self,
        id: String,
        owner: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        effects: OwnedEffectsHost,
        epoch: u64,
        finish: SavedOpenDone,
    ) {
        let source = owner.clone();
        let request_cancel = cancel.clone();
        self.activate_owned(
            id,
            owner.clone(),
            cancel,
            epoch,
            None,
            Box::new(move |result| {
                finish(
                    result
                        .and_then(|(_, view, generation)| {
                            let target = effects.capture_owner(view, &generation)?;
                            CommittedGeneratedPath::from_loaded_target(
                                source,
                                target,
                                owner,
                                request_cancel,
                                pending,
                                effects,
                            )
                        })
                        .map(|receipt| GeneratedPathOutcome::Opened(Arc::new(receipt))),
                )
            }),
        );
    }
}

/// What the fresh-editor continuation keeps from the original request.
struct SavedOpen {
    id: u64,
    epoch: u64,
    source: NativeRequestOwner,
    rollback: EditorSeedRollbackStore,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
}

impl TabsState {
    /// Open a committed saved input as an editor. A PDF already open at the
    /// path is reloaded in place; any other tab already open at the path is
    /// activated as the result (`Opened`). An unsupported kind reports
    /// `NotOpened`, so the caller reveals the file instead of granting new
    /// editor authority. A reserved Sheets spare view receives the saved
    /// document instead of a new view.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_saved_input_owned(
        &self,
        input: NativeSavedInput,
        path: NativeSavedPath,
        shell: ShellWindow,
        shell_owner: NativeRequestOwner,
        captured_shell: Rc<dyn CapturedSavedShell>,
        epoch: u64,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
        accepted: PdfReloadAccepted,
        finish: SavedOpenDone,
    ) {
        if epoch != self.manager_epoch.get()
            || cancel.is_cancelled()
            || pending.is_cancelled()
            || self.shell_window() != Some(shell)
            || shell_owner.view != shell.view
        {
            return finish(Err(
                "The captured saved-open operation is no longer active".into()
            ));
        }
        let Some(path_text) = path.path().to_str().map(str::to_owned) else {
            return finish(Ok(GeneratedPathOutcome::NotOpened));
        };
        let request = match document_kind(&path_text) {
            Some(kind) if kind != TabKind::Diagram => {
                editor_request_for_path(kind, &path_text).map(|request| (kind, request))
            }
            _ => None,
        };
        let Some((kind, request)) = request else {
            return finish(Ok(GeneratedPathOutcome::NotOpened));
        };
        let existing = self
            .with_manager(|manager, _| {
                manager
                    .find_tab_of_kind_by_path(kind, Some(&path_text))
                    .map(|id| {
                        let view = manager.web_contents_for_tab(&id);
                        (id, view)
                    })
            })
            .flatten();
        if let Some((id, view)) = existing {
            return match view {
                Some(view) if kind == TabKind::Pdf => self.reload_saved_pdf(
                    id,
                    view,
                    input,
                    path,
                    participants,
                    cancel,
                    pending,
                    additional,
                    effects,
                    accepted,
                    finish,
                ),
                _ => {
                    drop((input, path, accepted, participants, additional));
                    self.show_existing_saved_tab(
                        id,
                        shell_owner,
                        cancel,
                        pending,
                        effects,
                        epoch,
                        finish,
                    )
                }
            };
        }
        // Acceptance exists only for an in-place PDF reload; a fresh editor has none.
        drop(accepted);
        let id = match self.owned_id() {
            Ok(id) => id,
            Err(error) => return finish(Err(error)),
        };
        self.open_saved_fresh(
            request,
            input,
            path,
            captured_shell,
            SavedOpen {
                id,
                epoch,
                source: shell_owner,
                rollback: Rc::default(),
                participants,
                cancel,
                pending,
                additional,
                effects,
            },
            finish,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn reload_saved_pdf(
        &self,
        id: String,
        view: ViewId,
        input: NativeSavedInput,
        path: NativeSavedPath,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
        accepted: PdfReloadAccepted,
        finish: SavedOpenDone,
    ) {
        let Some(reload) = self.services.hosts.get::<PdfReloadHost>().cloned() else {
            return finish(Ok(GeneratedPathOutcome::NotOpened));
        };
        let existing = match self
            .services
            .views
            .renderer_generation(view)
            .ok_or_else(|| "The open PDF renderer is unavailable".to_owned())
            .and_then(|generation| effects.capture_owner(view, &generation))
        {
            Ok(existing) => existing,
            Err(error) => return finish(Err(error)),
        };
        let state = self.this.clone();
        reload.reload_saved_document(
            &self.provided,
            &self.services,
            input,
            path,
            existing,
            participants,
            cancel,
            pending,
            additional,
            accepted,
            Box::new(move |result| {
                let receipt = match result {
                    Ok(receipt) => receipt,
                    Err(error) => return finish(Err(error)),
                };
                let Some(state) = state.upgrade() else {
                    return finish(Err("The tab manager is unavailable".into()));
                };
                let owner = receipt.successor().clone();
                let participants = receipt.participants().to_vec();
                let cancel = receipt.cancel().clone();
                let pending = receipt.pending().clone();
                let authority = TabActivationAuthority::NativeSaveReload {
                    receipt: receipt.clone(),
                    owner: owner.clone(),
                };
                state.activate_loaded_authorized(
                    &id,
                    authority,
                    owner,
                    participants,
                    cancel,
                    pending,
                    Box::new(move |result| {
                        finish(
                            result
                                .and_then(|()| {
                                    CommittedGeneratedPath::from_native_save_reload(
                                        receipt, effects,
                                    )
                                })
                                .map(|receipt| GeneratedPathOutcome::Opened(Arc::new(receipt))),
                        )
                    }),
                    None,
                    None,
                );
            }),
        );
    }

    fn open_saved_fresh(
        &self,
        request: EditorOpen,
        input: NativeSavedInput,
        path: NativeSavedPath,
        captured_shell: Rc<dyn CapturedSavedShell>,
        open: SavedOpen,
        finish: SavedOpenDone,
    ) {
        let id = open.id;
        let mut open = open;
        let Some(plan) = self
            .inner
            .borrow_mut()
            .manager_call(|manager, host| manager.prepare_editor_open(host, request))
        else {
            return finish(Err("The shell window is unavailable".into()));
        };
        let spare = match plan.reserved_view().copied() {
            None => None,
            Some(view) => match plan.reserved_binding().cloned() {
                Some(binding) => match &binding.browser.registration {
                    NativeBrowserRegistration::Registered(owner) if owner.view == view => {
                        open.participants.push(owner.clone());
                        Some(binding)
                    }
                    _ => {
                        self.cancel_owned_step(Step::New(plan));
                        return finish(Err("The reserved spare is not registered".into()));
                    }
                },
                None => {
                    self.cancel_owned_step(Step::New(plan));
                    return finish(Err("The reserved spare binding is unavailable".into()));
                }
            },
        };
        let (cleanup_shell, cleanup_participants) =
            match self.capture_generated_cleanup_context(&open.source, &open.participants) {
                Ok(captured) => captured,
                Err(error) => {
                    self.cancel_owned_step(Step::New(plan));
                    return finish(Err(error));
                }
            };
        if let Err(error) = self.begin_creation(id) {
            self.cancel_owned_step(Step::New(plan));
            return finish(Err(error));
        }
        let prepared = match (plan.creation_spec(), spare.as_ref()) {
            (Some(spec), None) => captured_shell.prepare_fresh(
                &spec,
                input,
                path,
                open.participants.clone(),
                open.cancel.clone(),
                open.pending.clone(),
                open.additional.clone(),
                open.rollback.clone(),
            ),
            (None, Some(binding)) => captured_shell.prepare_spare(
                binding,
                input,
                path,
                open.participants.clone(),
                open.cancel.clone(),
                open.pending.clone(),
                open.additional.clone(),
                open.rollback.clone(),
            ),
            _ => Err(main_core::shell::tab_manager::TabError(
                "The saved editor has no creation request".into(),
            )),
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                return self.abandon_saved_open(plan, open, error.0, finish);
            }
        };
        let PreparedSavedView {
            target,
            binding,
            spare_actor,
            start,
        } = prepared;
        let ready_binding = binding.clone();
        let retained =
            RetainedSpareBinding::new(binding, open.rollback.clone(), spare_actor.clone());
        let adoption =
            match self.prepare_saved_manager_adoption(plan, &target, retained, open.epoch) {
                Ok(adoption) => adoption,
                Err(failure) => {
                    let (plan, error) = *failure;
                    drop(start);
                    return self.abandon_saved_open(plan, open, error, finish);
                }
            };
        let PreparedSavedManagerAdoption {
            adopt,
            register,
            tab_id,
            recover,
            preview,
        } = adoption;
        let view = target.view();
        let created = target.created().clone();
        let authority = GeneratedCleanupAuthority {
            operation: id,
            source: open.source.clone(),
            shell: cleanup_shell.1,
            shell_window: cleanup_shell.0,
            manager_epoch: open.epoch,
            cleanup: self.hooks.cleanup_lifetime(),
            participants: cleanup_participants,
            preview,
            reservation: ready_binding.reservation.clone(),
            browser: ready_binding.owner.clone(),
            retirement: Rc::new(RefCell::new(None)),
            cancel: open.cancel.clone(),
            pending: open.pending.clone(),
            rollback: open.rollback.clone(),
        };
        // The host installs no preclose barrier for a saved view; its close runs
        // through the closure watch and the coordinator's rollback below.
        let barrier_slot: Rc<RefCell<Option<GeneratedPrecloseBarrier>>> = Rc::default();
        let installed = barrier_slot.clone();
        let installer: GeneratedPrecloseInstaller = Box::new(move |barrier, _failure| {
            *installed.borrow_mut() = Some(barrier);
            Ok(Arc::new(|| {}))
        });
        let prepared_cleanup = GeneratedCleanupCoordinator::prepare(
            self.rc(),
            authority,
            id,
            view,
            ready_binding,
            open.participants.clone(),
            spare_actor,
            tab_id.clone(),
            spare.is_some(),
            installer,
        )
        .map_err(|(_, error)| error)
        .and_then(|(coordinator, coordinator_cleanup)| {
            let barrier = barrier_slot
                .borrow_mut()
                .take()
                .ok_or_else(|| "The saved close barrier was not installed".to_owned())?;
            Ok((coordinator, gated_cleanup(barrier, coordinator_cleanup)))
        });
        let (coordinator, cleanup) = match prepared_cleanup {
            Ok(pair) => pair,
            Err(error) => {
                drop((start, adopt, register));
                return match recover() {
                    Some(plan) => self.abandon_saved_open(plan, open, error, finish),
                    None => {
                        self.finish_creation(id);
                        finish(Err(error))
                    }
                };
            }
        };
        self.pending_owned.borrow_mut().insert(
            id,
            PendingOwnedOpen {
                epoch: open.epoch,
                cancel: open.cancel.clone(),
                generation: created,
                step: Step::GeneratedFailed { plan: None, view },
                done: Completion::Saved(finish),
                generated_cleanup: Some(coordinator.clone()),
                diagram: None,
            },
        );
        let state = self.rc();
        start(
            adopt,
            register,
            cleanup.clone(),
            Box::new(move |result| {
                if let Some(plan) = recover() {
                    state.restore_recovered_plan(id, plan);
                }
                match result {
                    Ok(ready) => match state.pending_owned.borrow_mut().remove(&id) {
                        Some(pending) => state.finish_saved_creation(
                            open,
                            pending,
                            ready,
                            coordinator,
                            tab_id,
                            cleanup,
                        ),
                        None => state.retain_orphaned_coordinator_cleanup(
                            id,
                            "saved",
                            cleanup,
                            &coordinator,
                        ),
                    },
                    Err(ViewCreationFailure {
                        error,
                        cleanup: failure_cleanup,
                    }) => {
                        let (cleanup, proof) = match failure_cleanup {
                            ViewCreationCleanupState::Complete => (None, None),
                            ViewCreationCleanupState::Acknowledged(proof) => (None, Some(proof)),
                            ViewCreationCleanupState::Pending(_) => (Some(cleanup), None),
                        };
                        state.settle_coordinator_failure(
                            id,
                            error,
                            cleanup,
                            proof,
                            &coordinator,
                            move |s, err| s.settle_saved_open(id, Err(err)),
                        );
                    }
                }
            }),
        );
    }

    /// Nothing was adopted: hand the plan back and release the creation slot
    /// once the retained rollback has drained.
    fn abandon_saved_open(
        &self,
        plan: PreparedTabOpen<ViewId, RetainedSpareBinding>,
        open: SavedOpen,
        error: String,
        finish: SavedOpenDone,
    ) {
        self.abandon_unadopted_open(open.id, true, Some(plan), open.rollback, error, finish);
    }

    fn settle_saved_open(&self, id: u64, result: Result<GeneratedPathOutcome, String>) {
        let pending = self.pending_owned.borrow_mut().remove(&id);
        self.owned_abort.borrow_mut().remove(&id);
        if let Some(PendingOwnedOpen {
            done: Completion::Saved(done),
            ..
        }) = pending
        {
            done(result);
        }
    }

    /// The editor loaded. As for a generated editor, the caller hears only a
    /// settled activation; a committed-cleanup-pending activation reports its
    /// error at once while the retained retry keeps the tab and its cleanup.
    fn finish_saved_creation(
        &self,
        open: SavedOpen,
        pending: PendingOwnedOpen,
        ready: crate::tabs::host::ViewCreationReady<SavedViewLoaded>,
        coordinator: Rc<GeneratedCleanupCoordinator>,
        tab_id: Rc<RefCell<Option<String>>>,
        cleanup: ViewCreationCleanup,
    ) {
        let SavedOpen {
            id,
            epoch,
            participants,
            cancel,
            pending: request_pending,
            additional,
            effects,
            ..
        } = open;
        let PendingOwnedOpen { step, done, .. } = pending;
        self.cancel_owned_step(step);
        let (done, replied) = match done {
            Completion::Saved(done) => (Some(done), false),
            _ => (None, true),
        };
        let aborted = self
            .owned_abort
            .borrow_mut()
            .remove(&id)
            .or_else(|| replied.then(|| "The saved open already replied".to_owned()));
        let SavedViewLoaded { document, .. } = ready.view;
        let view = document.target().view();
        let generation = document.target().created().clone();
        let tab = tab_id.borrow().clone();
        let Some(tab) = tab.filter(|_| coordinator.matches_binding(&ready.reservation)) else {
            return self.fail_generated_completion_parts(
                id,
                cleanup,
                coordinator,
                None,
                "The saved editor completion no longer matches its adoption".into(),
                done,
            );
        };
        let inactive = aborted.or_else(|| {
            (epoch != self.manager_epoch.get()
                || self.creation_shutdown.get()
                || cancel.is_cancelled()
                || request_pending.is_cancelled())
            .then(|| "The saved-open operation is no longer active".to_owned())
        });
        if let Some(error) = inactive {
            return self.fail_generated_completion_parts(
                id,
                cleanup,
                coordinator,
                None,
                error,
                done,
            );
        }
        let owner = document.owner().clone();
        let authority = TabActivationAuthority::SavedDocument {
            document: document.clone(),
            owner: owner.clone(),
            additional: additional.clone(),
        };
        let activation_participants = participants.clone();
        let activation_cancel = cancel.clone();
        let activation_pending = request_pending.clone();
        self.settle_adopted_activation(
            "saved",
            id,
            epoch,
            &tab,
            view,
            generation,
            authority,
            owner,
            activation_participants,
            activation_cancel,
            activation_pending,
            ready.reservation,
            ready.closure,
            cleanup,
            coordinator,
            done,
            move || {
                CommittedGeneratedPath::from_saved_document(
                    document,
                    participants,
                    cancel,
                    request_pending,
                    additional,
                    effects,
                )
                .map(|receipt| GeneratedPathOutcome::Opened(Arc::new(receipt)))
            },
            |_| true,
        );
    }
}
