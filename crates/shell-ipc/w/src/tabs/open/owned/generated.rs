use super::generated_cleanup::GeneratedCleanupCoordinator;
use super::*;
use crate::tabs::host::{
    GeneratedManagerAdoption, GeneratedManagerRegistration, PreparedGeneratedView,
};
use main_core::packages::electron_utils::generate_handoff::{
    GenerateConvertTarget, GenerateHandoffTarget,
};
use main_core::shell::projects::new_documents::{NewDocumentOpener, NewDocumentPlacement};
use shell_contract::ipc::NativeBrowserTransition;
use std::sync::atomic::{AtomicU64, Ordering};

pub enum GeneratedEditorOpen {
    Generate {
        target: GenerateHandoffTarget,
        handoff: serde_json::Value,
        opener: Option<NewDocumentOpener>,
    },
    Conversion {
        target: GenerateConvertTarget,
        document: serde_json::Value,
        opener: Option<NewDocumentOpener>,
    },
}

pub struct CommittedGeneratedTab {
    tab_id: String,
    target: NativeRequestOwner,
    created: RendererGeneration,
    effects: OwnedEffectsHost,
}

impl CommittedGeneratedTab {
    pub fn tab_id(&self) -> &str {
        &self.tab_id
    }
    pub fn view(&self) -> ViewId {
        self.target.view
    }
    pub fn created(&self) -> &RendererGeneration {
        &self.created
    }
    pub fn validate_target(&self) -> Result<(), String> {
        if self.created.is_active()
            && self
                .target
                .context
                .renderer()
                .is_some_and(|renderer| renderer.same_generation(&self.created))
            && self
                .target
                .loss_token()
                .is_some_and(|loss| !loss.is_cancelled())
        {
            Ok(())
        } else {
            Err("The generated document was replaced or closed".into())
        }
    }
    pub fn with_terminal_commit(
        &self,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let loss = self
            .target
            .loss_token()
            .ok_or("The generated target has no native lifetime")?;
        self.effects
            .with_owned_effect(&self.target, &self.target, &loss, &loss, effect)
    }
    pub fn with_terminal_commit_owned(
        &self,
        origin: &NativeRequestOwner,
        cancel: &CancelToken,
        pending: &CancelToken,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.effects
            .with_owned_effect(origin, &self.target, cancel, pending, effect)
    }
}

pub(super) type GeneratedDone = Box<dyn FnOnce(Result<CommittedGeneratedTab, String>)>;
type PlacementDone = Box<dyn FnOnce(Result<Option<NewDocumentPlacement>, String>)>;
thread_local! { static PLACEMENTS: RefCell<HashMap<u64, PlacementDone>> = RefCell::new(HashMap::new()); }
static NEXT_PLACEMENT: AtomicU64 = AtomicU64::new(1);

impl TabsState {
    pub fn open_generated_editor_owned(
        &self,
        request: GeneratedEditorOpen,
        source: NativeRequestOwner,
        cancel: CancelToken,
        done: GeneratedDone,
    ) {
        let (request, opener) = match request {
            GeneratedEditorOpen::Generate {
                target,
                handoff,
                opener,
            } => (EditorOpen::Generate { target, handoff }, opener),
            GeneratedEditorOpen::Conversion {
                target,
                document,
                opener,
            } => (EditorOpen::Conversion { target, document }, opener),
        };
        self.begin_initialized_open(
            request,
            source,
            Vec::new(),
            cancel.clone(),
            cancel,
            opener,
            done,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_initialized_editor_owned(
        &self,
        request: EditorOpen,
        source: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        opener: Option<NewDocumentOpener>,
        done: GeneratedDone,
    ) {
        if matches!(
            request,
            EditorOpen::Generate { .. } | EditorOpen::Conversion { .. }
        ) {
            return done(Err(
                "Generate requests require the dedicated transfer API".into()
            ));
        }
        self.begin_initialized_open(request, source, participants, cancel, pending, opener, done);
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_initialized_open(
        &self,
        request: EditorOpen,
        source: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        opener: Option<NewDocumentOpener>,
        done: GeneratedDone,
    ) {
        if cancel.is_cancelled() || pending.is_cancelled() {
            return done(Err(
                "The initialized tab operation is no longer active".into()
            ));
        }
        let epoch = self.manager_epoch.get();
        let has_opener = opener.is_some();
        let state = self.this.clone();
        self.generated_placement(
            opener,
            Box::new(move |placement| {
                let Some(state) = state.upgrade() else {
                    return done(Err("The tab manager is unavailable".into()));
                };
                match placement {
                    Ok(placement) => state.start_generated_open(
                        request,
                        has_opener.then_some(placement),
                        source,
                        participants,
                        cancel,
                        pending,
                        epoch,
                        done,
                    ),
                    Err(error) => done(Err(error)),
                }
            }),
        );
    }

    fn generated_placement(&self, opener: Option<NewDocumentOpener>, done: PlacementDone) {
        let view = match opener {
            None => return done(Ok(None)),
            Some(NewDocumentOpener::Home) => self.shell_window().map(|shell| shell.view),
            Some(NewDocumentOpener::Window { web_contents_id }) => {
                u32::try_from(web_contents_id).ok().map(ViewId)
            }
        };
        let Some(view) = view else {
            return done(Ok(None));
        };
        let Some(projects) = self
            .provided
            .all::<crate::projects::Projects>()
            .into_iter()
            .next()
        else {
            return done(Err("Project services are unavailable".into()));
        };
        let (seed, lookup, io) = projects.capture_new_document(view);
        let queue = main_core::shell::app_settings::queue::for_path(io.settings_path());
        let token = NEXT_PLACEMENT.fetch_add(1, Ordering::Relaxed);
        PLACEMENTS.with(|pending| {
            pending.borrow_mut().insert(token, done);
        });
        let core = self.services.core.clone();
        queue.submit(move |completion| {
            let placement = io
                .resolve(lookup)
                .map(|authority| {
                    authority.map(|authority| {
                        seed.resolve_placement(
                            authority.project_id().to_owned(),
                            authority.root().to_owned(),
                        )
                    })
                })
                .map_err(|error| error.message());
            core.post(Box::new(move || {
                let done = PLACEMENTS.with(|pending| pending.borrow_mut().remove(&token));
                drop(completion);
                if let Some(done) = done {
                    done(placement);
                }
            }));
        });
    }

    #[allow(clippy::type_complexity)]
    fn prepare_generated_manager_adoption(
        &self,
        operation_id: u64,
        plan: PreparedTabOpen<ViewId, RetainedSpareBinding>,
        view: ViewId,
        created: &RendererGeneration,
        retained: RetainedSpareBinding,
        epoch: u64,
    ) -> Result<
        (
            GeneratedManagerAdoption,
            GeneratedManagerRegistration,
            GeneratedRemovalPreview<ViewId, RetainedSpareBinding>,
            Rc<RefCell<Option<String>>>,
            Box<dyn FnOnce() -> Option<PreparedTabOpen<ViewId, RetainedSpareBinding>>>,
        ),
        Box<(PreparedTabOpen<ViewId, RetainedSpareBinding>, String)>,
    > {
        if !retained.browser.reservation.matches(view, created)
            || !retained
                .browser
                .owner
                .reservation()
                .same_reservation(&retained.browser.reservation)
            || plan.reserved_binding().is_some_and(|original| {
                !original
                    .browser
                    .reservation
                    .same_reservation(&retained.browser.reservation)
                    || original.browser.owner.same_owner(&retained.browser.owner)
            })
        {
            return Err(Box::new((
                plan,
                "The generated browser binding does not match its reservation".into(),
            )));
        }
        let original = plan.reserved_binding().map(|b| b.browser.owner.clone());
        let core = self.prepare_manager_adoption_core(plan, view, &retained)?;
        let mut loaded_id = Some(core.commit.tab_id().to_owned());
        let adoption_prepared = core.prepared;
        let mut commit = Some(core.commit);
        let binding = retained.browser.clone();
        let old_binding = retained.clone();
        let mut registered_binding = retained.clone();
        let mut retained = Some(retained);
        let registration_binding = binding.clone();
        let (admitted_id, registered_id) = (core.tab_id.clone(), core.tab_id.clone());
        let (registration_state, state) = (self.rc(), self.rc());
        let adopt = Box::new(
            move |transition: &NativeBrowserTransition<'_>,
                  owner: &NativeBrowserOwner,
                  actor: &mut dyn FnMut(
                &mut dyn FnMut() -> Result<(), String>,
            ) -> Result<(), String>| {
                let matching_owner = match &original {
                    Some(original) => {
                        transition.matches_owner(original) && transition.proposes_owner(owner)
                    }
                    None => transition.matches_owner(owner),
                };
                if state.manager_epoch.get() != epoch
                    || state.creation_shutdown.get()
                    || !transition.matches(&binding.reservation)
                    || !owner.same_owner(&binding.owner)
                    || !matching_owner
                {
                    return Err(
                        "The generated editor adoption no longer matches its reservation".into(),
                    );
                }
                let mut pending = state.pending_owned.borrow_mut();
                let entry = pending
                    .get_mut(&operation_id)
                    .ok_or("The generated tab operation was cancelled")?;
                if entry.epoch != epoch
                    || !matches!(&entry.step, Step::GeneratedFailed { plan: None, view: pv } if *pv == view)
                {
                    return Err("The generated tab operation changed before adoption".into());
                }
                state.commit_prepared_adoption(
                    "generated",
                    &adoption_prepared,
                    &mut commit,
                    &mut retained,
                    &admitted_id,
                    actor,
                    &mut || {
                        let id = loaded_id
                            .take()
                            .ok_or("The generated tab identity was already consumed")?;
                        entry.step = Step::GeneratedLoaded { id, view };
                        Ok(())
                    },
                )
            },
        );
        let register = Box::new(
            move |owner: &NativeRequestOwner,
                  transition: &NativeBrowserTransition<'_>,
                  register: &mut dyn FnMut() -> Result<(), String>| {
                if registration_state.manager_epoch.get() != epoch
                    || registration_state.creation_shutdown.get()
                    || owner.view != view
                    || !transition.matches(&registration_binding.reservation)
                    || !transition.matches_owner(&registration_binding.owner)
                    || !owner
                        .context
                        .renderer()
                        .is_some_and(|c| registration_binding.reservation.matches(view, c))
                {
                    return Err(
                        "The generated editor registration no longer matches its reservation"
                            .into(),
                    );
                }
                registered_binding.browser.registration =
                    NativeBrowserRegistration::Registered(owner.clone());
                registration_state.replace_adopted_binding(
                    "generated",
                    &registered_id,
                    &view,
                    &old_binding,
                    registered_binding,
                    register,
                )
            },
        );
        Ok((adopt, register, core.preview, core.tab_id, core.recover))
    }

    /// The shell and participants a generated-style cleanup must
    /// capture before the new editor exists.
    #[allow(clippy::type_complexity)]
    pub(super) fn capture_generated_cleanup_context(
        &self,
        source: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
    ) -> Result<((ShellWindow, NativeRequestOwner), Vec<NativeRequestOwner>), String> {
        let effects = self.owned_effects("Owned cleanup is unavailable")?;
        let capture = |view: ViewId, missing: &str| -> Result<NativeRequestOwner, String> {
            let generation = self
                .services
                .views
                .renderer_generation(view)
                .ok_or(missing)?;
            effects.capture_owner(view, &generation)
        };
        let shell = self
            .shell_window()
            .ok_or("The shell window is unavailable")?;
        let cleanup_shell = (
            shell,
            capture(shell.view, "The shell renderer is unavailable")?,
        );
        let views: Vec<ViewId> = {
            let inner = self.inner.borrow();
            let manager = inner
                .manager
                .as_ref()
                .ok_or("The shell window is unavailable")?;
            manager
                .list()
                .into_iter()
                .filter_map(|tab| manager.web_contents_for_tab(&tab.id))
                .collect()
        };
        let mut captured = participants.to_vec();
        for view in views {
            let owner = capture(view, "A surviving tab renderer is unavailable")?;
            if owner.view != source.view && !captured.iter().any(|e| e.view == owner.view) {
                captured.push(owner);
            }
        }
        let (_, detached) = self.session_snapshot()?;
        for row in detached {
            let Some(view) = row
                .get("id")
                .and_then(serde_json::Value::as_str)
                .and_then(|id| self.tab_contents(id))
            else {
                continue;
            };
            if view != source.view && !captured.iter().any(|e| e.view == view) {
                captured.push(capture(view, "A detached tab renderer is unavailable")?);
            }
        }
        Ok((cleanup_shell, captured))
    }

    #[allow(clippy::too_many_arguments)]
    fn start_generated_open(
        &self,
        request: EditorOpen,
        placement: Option<Option<NewDocumentPlacement>>,
        source: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        epoch: u64,
        done: GeneratedDone,
    ) {
        if epoch != self.manager_epoch.get() || cancel.is_cancelled() || pending.is_cancelled() {
            return done(Err(
                "The initialized tab operation is no longer active".into()
            ));
        }
        let id = match self.owned_id() {
            Ok(id) => id,
            Err(error) => return done(Err(error)),
        };
        let Some(mut plan) = self
            .inner
            .borrow_mut()
            .manager_call(|manager, host| manager.prepare_editor_open(host, request))
        else {
            return done(Err("The shell window is unavailable".into()));
        };
        let seed = plan.take_seed();
        let spare = if let Some(view) = plan.reserved_view().copied() {
            let captured = (|| {
                let binding = plan
                    .reserved_binding()
                    .cloned()
                    .ok_or("The reserved spare binding is unavailable")?;
                let owner = match &binding.browser.registration {
                    super::super::super::host::NativeBrowserRegistration::Registered(owner)
                        if owner.view == view =>
                    {
                        owner.clone()
                    }
                    _ => return Err("The reserved spare is not registered".to_owned()),
                };
                let generation = owner
                    .context
                    .renderer()
                    .cloned()
                    .ok_or("The reserved renderer is unavailable")?;
                Ok::<_, String>((view, generation, owner, binding))
            })();
            match captured {
                Ok((view, generation, owner, binding)) => {
                    participants.push(owner);
                    Some((view, generation, binding))
                }
                Err(error) => {
                    self.cancel_owned_step(Step::New(plan));
                    return done(Err(error));
                }
            }
        } else {
            None
        };
        let reserved_spare = spare.is_some();
        let (cleanup_shell, cleanup_participants) =
            match self.capture_generated_cleanup_context(&source, &participants) {
                Ok(captured) => captured,
                Err(error) => {
                    self.cancel_owned_step(Step::New(plan));
                    return done(Err(error));
                }
            };
        let rollback: EditorSeedRollbackStore = Rc::default();
        if let Err(error) = self.begin_creation(id) {
            return self.abandon_unadopted_open(id, false, Some(plan), rollback, error, done);
        }
        let prepared = match plan.creation_spec() {
            Some(spec) => self.hooks.prepare_generated_view_owned(
                &spec,
                source.clone(),
                participants.clone(),
                cancel.clone(),
                pending.clone(),
                seed,
                placement,
                rollback.clone(),
            ),
            None => match spare {
                Some((view, generation, binding)) => self.hooks.prepare_initialized_spare_owned(
                    view,
                    &generation,
                    binding,
                    source.clone(),
                    participants.clone(),
                    cancel.clone(),
                    pending.clone(),
                    seed,
                    placement,
                    rollback.clone(),
                ),
                None => Err(TabError(
                    "The reserved initialized renderer is unavailable".into(),
                )),
            },
        };
        let PreparedGeneratedView {
            view,
            created,
            binding,
            spare_actor,
            installer,
            start,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                return self.abandon_unadopted_open(id, true, Some(plan), rollback, error.0, done);
            }
        };
        let retained =
            RetainedSpareBinding::new(binding.clone(), rollback.clone(), spare_actor.clone());
        let (adopt, register, preview, tab_id, recover) = match self
            .prepare_generated_manager_adoption(id, plan, view, &created, retained, epoch)
        {
            Ok(prepared) => prepared,
            Err(failure) => {
                let (plan, error) = *failure;
                drop(start);
                drop(installer);
                return self.abandon_unadopted_open(id, true, Some(plan), rollback, error, done);
            }
        };
        let generated_cleanup = GeneratedCleanupAuthority {
            operation: id,
            source: source.clone(),
            shell: cleanup_shell.1,
            shell_window: cleanup_shell.0,
            manager_epoch: epoch,
            cleanup: self.hooks.cleanup_lifetime(),
            participants: cleanup_participants,
            preview,
            reservation: binding.reservation.clone(),
            browser: binding.owner.clone(),
            retirement: Rc::new(RefCell::new(None)),
            cancel: cancel.clone(),
            pending: pending.clone(),
            rollback: rollback.clone(),
        };
        let (coordinator, cleanup) = match GeneratedCleanupCoordinator::prepare(
            self.rc(),
            generated_cleanup,
            id,
            view,
            binding,
            participants,
            spare_actor,
            tab_id,
            reserved_spare,
            installer,
        ) {
            Ok(prepared) => prepared,
            Err((_, error)) => {
                drop(start);
                drop(adopt);
                drop(register);
                return self.abandon_unadopted_open(id, true, recover(), rollback, error, done);
            }
        };
        self.pending_owned.borrow_mut().insert(
            id,
            PendingOwnedOpen {
                epoch,
                cancel: cancel.clone(),
                generation: created,
                step: Step::GeneratedFailed { plan: None, view },
                done: Completion::Generated(done),
                generated_cleanup: Some(coordinator.clone()),
                diagram: None,
            },
        );
        let state = self.rc();
        start(
            adopt,
            register,
            cleanup,
            Box::new(move |result| {
                if let Some(plan) = recover() {
                    state.restore_recovered_plan(id, plan);
                }
                match result {
                    Ok(ready) => {
                        if !state.pending_owned.borrow().contains_key(&id) {
                            return state.retain_orphaned_coordinator_cleanup(
                                id,
                                "generated",
                                ready.cleanup,
                                &coordinator,
                            );
                        }
                        state.finish_owned_open(id, Ok(NativeOpened::Generated(ready)));
                    }
                    Err(ViewCreationFailure { error, cleanup }) => {
                        let (cleanup, proof) = match cleanup {
                            ViewCreationCleanupState::Complete => (None, None),
                            ViewCreationCleanupState::Acknowledged(proof) => (None, Some(proof)),
                            ViewCreationCleanupState::Pending(cleanup) => (Some(cleanup), None),
                        };
                        state.settle_coordinator_failure(
                            id,
                            error,
                            cleanup,
                            proof,
                            &coordinator,
                            move |s, err| s.finish_owned_open(id, Err(err)),
                        );
                    }
                }
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_generated_open(
        &self,
        operation: u64,
        epoch: u64,
        generation: RendererGeneration,
        step: Step,
        result: Result<NativeOpened, String>,
        coordinator: Option<Rc<GeneratedCleanupCoordinator>>,
        aborted: Option<String>,
        done: GeneratedDone,
    ) {
        let Some(coordinator) = coordinator else {
            self.close_owned_result(result);
            return done(Err("The generated completion has no cleanup owner".into()));
        };
        let ready = match result {
            Ok(NativeOpened::Generated(ready)) => ready,
            Err(error) => {
                self.finish_creation(operation);
                return done(Err(error));
            }
            Ok(other) => {
                self.close_owned_result(Ok(other));
                self.finish_creation(operation);
                return done(Err(
                    "The generated editor returned a mismatched completion".into()
                ));
            }
        };
        let validated = (|| -> Result<_, String> {
            let tab_id = match step {
                Step::GeneratedLoaded { id, view }
                    if view == ready.view.view()
                        && ready.view.created().same_generation(&generation)
                        && coordinator.matches_binding(&ready.reservation) =>
                {
                    id
                }
                _ => {
                    return Err(
                        "The generated editor completion no longer matches its adoption".into(),
                    );
                }
            };
            if let Some(error) = aborted.or_else(|| {
                (epoch != self.manager_epoch.get())
                    .then(|| "The shell window changed while opening the generated document".into())
            }) {
                return Err(error);
            }
            let effects = self.owned_effects("Owned target completion effects are unavailable")?;
            let (authority, participants, cancel, pending) = coordinator.activation_inputs()?;
            let NativeBrowserRegistration::Registered(target) = &ready.reservation.registration
            else {
                return Err("The generated editor has no registered native owner".into());
            };
            Ok((
                tab_id,
                effects,
                authority,
                participants,
                cancel,
                pending,
                target.clone(),
            ))
        })();
        let (tab_id, effects, authority, participants, cancel, pending, target) = match validated {
            Ok(ready_inputs) => ready_inputs,
            Err(error) => {
                return self.fail_generated_completion_parts(
                    operation,
                    ready.cleanup,
                    coordinator,
                    None,
                    error,
                    Some(done),
                );
            }
        };
        let view = target.view;
        let settled_id = tab_id.clone();
        let receipt_generation = generation.clone();
        self.settle_adopted_activation(
            "generated",
            operation,
            epoch,
            &tab_id,
            view,
            generation,
            authority,
            target,
            participants,
            cancel,
            pending,
            ready.reservation,
            ready.closure,
            ready.cleanup,
            coordinator,
            Some(done),
            move || {
                let receipt = CommittedGeneratedTab {
                    tab_id: settled_id,
                    target: ready.view.into_target(),
                    created: receipt_generation,
                    effects,
                };
                receipt.validate_target()?;
                Ok(receipt)
            },
            |receipt| receipt.validate_target().is_ok(),
        );
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn fail_generated_completion_parts<T: 'static>(
        &self,
        operation: u64,
        cleanup: ViewCreationCleanup,
        coordinator: Rc<GeneratedCleanupCoordinator>,
        lifetime: Option<AdoptedLifetimeFailure>,
        error: String,
        done: Option<Box<dyn FnOnce(Result<T, String>)>>,
    ) {
        let rollback = coordinator.failed_lifetime_rollback(lifetime);
        let reply = Rc::new(RefCell::new(done));
        let failed = reply.clone();
        let message = error.clone();
        let state = self.rc();
        self.retain_creation_cleanup_with_rollback(
            Some(cleanup),
            None,
            Some(rollback),
            Box::new(move |failure| {
                if let Some(done) = failed.borrow_mut().take() {
                    done(Err(cleanup_failed_msg(&message, failure)));
                }
            }),
            Box::new(move || {
                state.finish_creation(operation);
                if let Some(done) = reply.borrow_mut().take() {
                    done(Err(error));
                }
            }),
        );
    }
}
