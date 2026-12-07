//! Shared owned-recovery store helpers, loss subscriptions, and recovery-open
//! settlement primitives used by Diagram, Mindmap, Sheets, and Slides.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, TryLockError};

use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::atomic_write::owned::{Admission, admitted, write_json};
use main_core::packages::electron_utils::recovery_contract::{
    RecoveryOpenDecision, RecoveryOpenDone, RecoveryOpenFileRequest, RecoveryOpenUntitledRequest,
};
use main_core::packages::electron_utils::recovery_store::{
    RecoveryCopyState, RecoveryDeletePlan, RecoveryDeleteReason, RecoveryIdentity, RecoveryStore,
    RecoveryStoreOptions, create_recovery_store, recovery_copy_path,
};
use main_core::shell::renderer_disposal::Failure;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    NativeInvocationSelection, NativeRecoveryCopy, NativeRecoveryDecision, NativeRequestOwner,
    RecoveryAuthoritySnapshot, RecoveryOpenContext, RecoveryOpenTarget, RecoverySeedReceipt,
};
use shell_contract::runtime::{CancelSubscription, CancelToken, RendererGeneration, Services};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use crate::host::RecoveryStateHost;
use crate::value::{Args, string, thrown};

pub(crate) struct DeletedCopy {
    pub path: String,
    pub refused: bool,
}

enum LockAttempt<T> {
    Busy,
    Ready(T),
}

/// Run `f` against the shared recovery store inside `admission`, retrying on `WouldBlock`.
pub(crate) fn with_recovery_store_admitted<T: Send + 'static>(
    shared: &RecoveryStateHost,
    directory: &str,
    admission: &Admission,
    f: impl FnMut(&RecoveryStore<'_>) -> Result<T, NodeError> + Send + 'static,
) -> Result<T, NodeError> {
    let mut f = Some(f);
    loop {
        let shared = shared.clone();
        let directory = directory.to_owned();
        let mut run = f.take().expect("retry closure");
        let attempt = admitted(admission, move || {
            let state = match shared.try_lock() {
                Ok(state) => state,
                Err(TryLockError::WouldBlock) => return Ok((LockAttempt::Busy, Some(run))),
                Err(TryLockError::Poisoned(_)) => {
                    return Err(NodeError {
                        code: None,
                        message: "The recovery state is unavailable".into(),
                    });
                }
            };
            let root = || directory.clone();
            let store = create_recovery_store(
                RecoveryStoreOptions {
                    user_data_dir: &root,
                    now_ms: &now_ms,
                    random_uuid: &jscompat::random_uuid,
                },
                &state,
            );
            let value = run(&store)?;
            Ok::<_, NodeError>((LockAttempt::Ready(value), None))
        })??;
        match attempt {
            (LockAttempt::Ready(value), _) => return Ok(value),
            (LockAttempt::Busy, returned) => {
                f = returned;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

pub(crate) fn delete_copies(
    shared: &RecoveryStateHost,
    directory: &str,
    identities: &[RecoveryIdentity],
    reason: RecoveryDeleteReason,
    admission: &Admission,
) -> Result<Vec<DeletedCopy>, NodeError> {
    let mut outcomes = Vec::with_capacity(identities.len());
    for identity in identities {
        let id = identity.clone();
        let (path, plan): (String, Option<RecoveryDeletePlan>) =
            with_recovery_store_admitted(shared, directory, admission, move |store| {
                let path = store.copy_path(&id)?;
                let plan = store.prepare_delete(&id, reason)?;
                Ok((path, plan))
            })?;
        let refused = plan.is_none();
        if let Some(plan) = plan {
            plan.remove_owned(&mut |effect| admitted(admission, effect))?;
        }
        outcomes.push(DeletedCopy { path, refused });
    }
    Ok(outcomes)
}

pub(crate) fn seed_admission(
    effects: OwnedEffectsHost,
    target: RecoveryOpenTarget,
    snapshot: RecoveryAuthoritySnapshot,
) -> Admission {
    Arc::new(move |effect| {
        let mut effect = Some(effect);
        let mut result = None;
        effects
            .with_recovery_seed_snapshot(&target, &snapshot, &mut || {
                result = Some(effect
                    .take()
                    .ok_or("The recovery effect was already consumed")?(
                ));
                Ok(())
            })
            .map_err(|message| NodeError {
                code: None,
                message,
            })?;
        result.ok_or_else(|| NodeError {
            code: None,
            message: "The recovery effect was not admitted".into(),
        })
    })
}

fn push_owner_losses<'a>(
    losses: &mut Vec<CancelToken>,
    owners: impl IntoIterator<Item = &'a NativeRequestOwner>,
) {
    for owner in owners {
        losses.extend(owner.loss_token());
        losses.extend(owner.context.renderer().map(|r| r.loss_token()));
        losses.extend(owner.context.document_lease().map(|d| d.loss_token()));
    }
}

pub(crate) fn recovery_losses(
    target: &RecoveryOpenTarget,
    snapshot: &RecoveryAuthoritySnapshot,
) -> Vec<CancelToken> {
    let mut losses = vec![
        target.created().loss_token(),
        snapshot.revision_loss_token(),
    ];
    match &snapshot.context {
        RecoveryOpenContext::Renderer {
            source,
            participants,
            cancel,
            pending,
        } => {
            losses.extend([cancel.clone(), pending.clone()]);
            push_owner_losses(&mut losses, std::iter::once(source).chain(participants));
        }
        RecoveryOpenContext::NativeStartup(operation) => {
            losses.extend([
                operation.cancel().clone(),
                operation.shutdown().clone(),
                operation.loss_token(),
            ]);
        }
    }
    if let Some(request) = &snapshot.request {
        losses.extend([request.cancel.clone(), request.pending.clone()]);
        push_owner_losses(
            &mut losses,
            std::iter::once(&request.source).chain(&request.participants),
        );
    }
    if let Some(startup) = &snapshot.startup {
        losses.extend([
            startup.startup.loss_token(),
            startup.startup.cancel().clone(),
            startup.startup.shutdown().clone(),
            startup.cancel.clone(),
            startup.pending.clone(),
        ]);
        push_owner_losses(
            &mut losses,
            std::iter::once(&startup.shell).chain(&startup.participants),
        );
    }
    if let Some(command) = &snapshot.command {
        losses.extend([
            command.command.loss_token(),
            command.command.cancel().clone(),
            command.command.shutdown().clone(),
            command.cancel.clone(),
            command.pending.clone(),
        ]);
        push_owner_losses(&mut losses, &command.participants);
    }
    losses
}

/// Subscribe every recovery loss token to run `on_loss` on the core thread.
pub(crate) fn watch_recovery_losses(
    services: &Services,
    losses: Vec<CancelToken>,
    on_loss: impl Fn() + Send + Sync + 'static,
) -> Vec<CancelSubscription> {
    let on_loss = Arc::new(on_loss);
    losses
        .into_iter()
        .map(|loss| {
            let core = services.core.clone();
            let on_loss = on_loss.clone();
            loss.on_cancel(move || {
                core.post(Box::new(move || on_loss()));
            })
        })
        .collect()
}

pub(crate) fn effects(services: &Services) -> Result<OwnedEffectsHost, String> {
    services
        .hosts
        .get::<OwnedEffectsHost>()
        .cloned()
        .ok_or_else(|| "Native recovery effects are unavailable".to_owned())
}

pub(crate) fn fail_receipt(receipt: &RecoverySeedReceipt, message: &str) {
    if let Ok(notification) = receipt.fail_after_loss(message.to_owned()) {
        notification.notify();
    }
}

pub(crate) fn watch_document_loss(
    document: &RendererGeneration,
    receipt: &RecoverySeedReceipt,
    message: &'static str,
) -> CancelSubscription {
    let receipt = receipt.clone();
    document
        .loss_token()
        .on_cancel(move || fail_receipt(&receipt, message))
}

pub(crate) fn settle_or_fail_receipt(
    effects: &OwnedEffectsHost,
    receipt: &RecoverySeedReceipt,
    snapshot: Option<&RecoveryAuthoritySnapshot>,
    owner: &NativeRequestOwner,
    cancel: &CancelToken,
    message: &str,
) {
    let settled = match snapshot {
        Some(snapshot) => effects.settle_recovery_seed_snapshot(
            receipt,
            snapshot,
            owner,
            cancel,
            Err(message.to_owned()),
        ),
        None => effects.settle_recovery_seed(receipt, owner, cancel, Err(message.to_owned())),
    };
    if settled.is_err() {
        fail_receipt(receipt, message);
    }
}

pub(crate) fn attach_document_lease(
    owner: &mut NativeRequestOwner,
    document: RendererGeneration,
) -> Result<(), IpcError> {
    if owner
        .context
        .document_lease()
        .is_some_and(|captured| !captured.same_generation(&document))
    {
        return Err(thrown(
            "The recovery acknowledgement belongs to another document",
        ));
    }
    owner.context = owner.context.clone().with_document_lease(document);
    Ok(())
}

pub(crate) fn attach_recovery_token(result: &mut IpcValue, token: &str) -> Result<(), IpcError> {
    let IpcValue::Object(fields) = result else {
        return Err(thrown("The recovery result is invalid"));
    };
    fields.push(("recoveryToken".into(), string(token)));
    Ok(())
}

pub(crate) fn set_copy_state_admitted(
    identity: &RecoveryIdentity,
    copy_path: &str,
    state: RecoveryCopyState,
    admission: &Admission,
) -> Result<(), String> {
    if let Some(plan) = RecoveryStore::prepare_copy_state_from_path(identity, copy_path, state) {
        plan.write_via(&mut |path, json| write_json(path, json, admission.clone()).map(|()| true))
            .map_err(|error| error.message)?;
    }
    Ok(())
}

pub(crate) fn mark_loaded(
    shared: &RecoveryStateHost,
    directory: &str,
    identity: &RecoveryIdentity,
    admission: &Admission,
) -> Result<(), NodeError> {
    let copy = recovery_copy_path(directory, identity)?;
    let metadata =
        RecoveryStore::prepare_copy_state_from_path(identity, &copy, RecoveryCopyState::Undecided);
    let id = identity.clone();
    with_recovery_store_admitted(shared, directory, admission, move |store| {
        store.clear_discarded(&id)
    })?;
    if let Some(metadata) = metadata {
        metadata.write_via(&mut |path, json| {
            write_json(path, json, admission.clone()).map(|()| true)
        })?;
    }
    Ok(())
}

pub(crate) fn check_selected_file(
    snapshot: &RecoveryAuthoritySnapshot,
    surface: Surface,
    request: &RecoveryOpenFileRequest,
) -> Result<(), String> {
    if let RecoveryOpenContext::NativeStartup(operation) = &snapshot.context {
        let decision = match request.decision {
            RecoveryOpenDecision::Restore => NativeRecoveryDecision::Restore,
            RecoveryOpenDecision::Original => NativeRecoveryDecision::Original,
        };
        if !matches!(
            operation.selection(),
            NativeInvocationSelection::RecoveryFile {
                surface: selected,
                path,
                decision: selected_decision
            } if *selected == surface
                && path == std::path::Path::new(&request.file_path)
                && *selected_decision == decision
        ) {
            return Err("The recovery file does not match the native startup selection".into());
        }
    }
    Ok(())
}

pub(crate) fn check_selected_copy(
    snapshot: &RecoveryAuthoritySnapshot,
    surface: Surface,
    request: &RecoveryOpenUntitledRequest,
) -> Result<(), String> {
    if let RecoveryOpenContext::NativeStartup(operation) = &snapshot.context {
        let selected = match &request.copy {
            RecoveryIdentity::File(file) => NativeRecoveryCopy::File {
                path: file.file_path.clone().into(),
            },
            RecoveryIdentity::Untitled(copy) => NativeRecoveryCopy::Untitled {
                id: copy.untitled_id.clone(),
                ext: copy.ext.clone(),
            },
        };
        if request.copy.kind()
            != match surface {
                Surface::Slides => "slides",
                Surface::Mindmap => "mindmap",
                Surface::Diagram => "diagram",
                Surface::Sheets => "sheets",
                _ => return Err("The recovery surface is unsupported".into()),
            }
            || !matches!(
                operation.selection(),
                NativeInvocationSelection::RecoveryCopy {
                    surface: actual,
                    copy,
                    title,
                    save_as_default
                } if *actual == surface
                    && *copy == selected
                    && *title == request.title
                    && save_as_default.as_deref()
                        == request.save_as_default_path.as_deref().map(std::path::Path::new)
            )
        {
            return Err("The recovery copy does not match the native startup selection".into());
        }
    }
    Ok(())
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |value| value.as_millis() as f64)
}

#[derive(Clone, Copy)]
pub(crate) struct RecoveryOpenPolicy {
    pub view_mismatch: &'static str,
    pub with_browser_owner: bool,
    pub reject_if_active: Option<&'static str>,
    pub replaced_on_finish: &'static str,
    pub consumed_on_finish: &'static str,
    pub seed_released: &'static str,
    pub target_released: &'static str,
    pub view_closed: &'static str,
    pub watch_seed_losses: bool,
    pub remove_seed_on_finish_err: bool,
}

pub(crate) struct RecoveryPreparing {
    pub ticket: u64,
    pub target: RecoveryOpenTarget,
    pub authority: RecoveryAuthoritySnapshot,
    pub done: RecoveryOpenDone,
    pub subscriptions: Vec<CancelSubscription>,
}

pub(crate) struct RecoverySeedEntry<P> {
    pub target: RecoveryOpenTarget,
    pub receipt: Option<RecoverySeedReceipt>,
    pub prepared: P,
    pub losses: Vec<CancelSubscription>,
}

pub(crate) struct RecoveryApplying<M> {
    pub token: String,
    pub receipt: RecoverySeedReceipt,
    pub document: RendererGeneration,
    pub meta: M,
    pub _losses: Vec<CancelSubscription>,
}

pub(crate) struct RecoveryOpenSlot<P, M> {
    pub preparing: Option<RecoveryPreparing>,
    pub seed: Option<RecoverySeedEntry<P>>,
    pub applying: Option<RecoveryApplying<M>>,
}

impl<P, M> Default for RecoveryOpenSlot<P, M> {
    fn default() -> Self {
        Self {
            preparing: None,
            seed: None,
            applying: None,
        }
    }
}

pub(crate) type DetachedRecovery = (Option<RecoveryPreparing>, Option<RecoverySeedReceipt>);

pub(crate) struct RecoveryOpenBook<P, M>(Rc<RefCell<HashMap<ViewId, RecoveryOpenSlot<P, M>>>>);

impl<P, M> Default for RecoveryOpenBook<P, M> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(HashMap::new())))
    }
}

impl<P, M> Clone for RecoveryOpenBook<P, M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

fn with_optional_browser_owner(
    target: &RecoveryOpenTarget,
    with_browser_owner: bool,
    f: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    if with_browser_owner {
        target
            .closure_reservation()
            .with_owner(target.browser_owner(), |_| f())
    } else {
        f()
    }
}

impl<P, M> RecoveryOpenBook<P, M> {
    pub(crate) fn is_active(&self, view: ViewId) -> bool {
        self.0
            .borrow()
            .get(&view)
            .is_some_and(|s| s.preparing.is_some() || s.seed.is_some() || s.applying.is_some())
    }

    pub(crate) fn is_preparing(&self, view: ViewId) -> bool {
        self.0
            .borrow()
            .get(&view)
            .is_some_and(|s| s.preparing.is_some())
    }

    pub(crate) fn preparing_target(&self, view: ViewId, ticket: u64) -> Option<RecoveryOpenTarget> {
        self.0
            .borrow()
            .get(&view)
            .and_then(|s| s.preparing.as_ref())
            .filter(|p| p.ticket == ticket)
            .map(|p| p.target.clone())
    }

    pub(crate) fn detach_cancel(&self, view: ViewId) -> DetachedRecovery {
        let Some(mut slot) = self.0.borrow_mut().remove(&view) else {
            return (None, None);
        };
        let receipt = slot
            .applying
            .take()
            .map(|a| a.receipt)
            .or_else(|| slot.seed.take().and_then(|s| s.receipt));
        (slot.preparing.take(), receipt)
    }

    pub(crate) fn cancel(&self, view: ViewId, policy: RecoveryOpenPolicy) {
        finish_cancel(self.detach_cancel(view), policy);
    }

    pub(crate) fn receipt(
        &self,
        view: ViewId,
        preparing_err: &str,
        applying_err: Option<&str>,
        uncommitted_err: &str,
    ) -> Result<Option<RecoverySeedReceipt>, IpcError> {
        let map = self.0.borrow();
        let Some(slot) = map.get(&view) else {
            return Ok(None);
        };
        if slot.preparing.is_some() {
            return Err(thrown(preparing_err));
        }
        if let Some(err) = applying_err
            && slot.applying.is_some()
        {
            return Err(thrown(err));
        }
        slot.seed
            .as_ref()
            .map(|s| s.receipt.clone().ok_or_else(|| thrown(uncommitted_err)))
            .transpose()
    }

    pub(crate) fn with_seed<R>(
        &self,
        view: ViewId,
        f: impl FnOnce(&RecoverySeedEntry<P>) -> R,
    ) -> Option<R> {
        let map = self.0.borrow();
        map.get(&view).and_then(|s| s.seed.as_ref()).map(f)
    }

    pub(crate) fn take_seed(&self, view: ViewId) -> Option<RecoverySeedEntry<P>> {
        self.0.borrow_mut().get_mut(&view)?.seed.take()
    }

    pub(crate) fn set_applying(&self, view: ViewId, applying: RecoveryApplying<M>) {
        self.0.borrow_mut().entry(view).or_default().applying = Some(applying);
    }

    pub(crate) fn with_applying<R>(
        &self,
        view: ViewId,
        f: impl FnOnce(&RecoveryApplying<M>) -> R,
    ) -> Option<R> {
        let map = self.0.borrow();
        map.get(&view).and_then(|s| s.applying.as_ref()).map(f)
    }

    pub(crate) fn clear_applying_if(&self, view: ViewId, token: &str) {
        let mut map = self.0.borrow_mut();
        if let Some(slot) = map.get_mut(&view)
            && slot.applying.as_ref().is_some_and(|a| a.token == token)
        {
            slot.applying = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin(
        &self,
        services: &Services,
        view: ViewId,
        target: &RecoveryOpenTarget,
        authority: RecoveryAuthoritySnapshot,
        done: RecoveryOpenDone,
        policy: RecoveryOpenPolicy,
        mut next_ticket: impl FnMut() -> Result<u64, String>,
        on_loss: impl Fn(u64) + Send + Sync + 'static,
    ) -> Option<(u64, Admission)> {
        if view != target.view() {
            done(Err(Failure(policy.view_mismatch.into())));
            return None;
        }
        let effects = match effects(services) {
            Ok(e) => e,
            Err(error) => {
                done(Err(Failure(error)));
                return None;
            }
        };
        let losses = recovery_losses(target, &authority);
        let mut done = Some(done);
        let mut previous = None;
        let mut ticket = None;
        let admitted = effects.with_recovery_seed_snapshot(target, &authority, &mut || {
            with_optional_browser_owner(target, policy.with_browser_owner, &mut || {
                if let Some(msg) = policy.reject_if_active
                    && self.is_active(view)
                {
                    return Err(msg.into());
                }
                let id = next_ticket()?;
                let entry = RecoveryPreparing {
                    ticket: id,
                    target: target.clone(),
                    authority: authority.clone(),
                    done: done.take().ok_or("The recovery completion was consumed")?,
                    subscriptions: Vec::new(),
                };
                let mut map = self.0.borrow_mut();
                let slot = map.entry(view).or_default();
                previous = slot.preparing.replace(entry);
                slot.seed = None;
                ticket = Some(id);
                Ok(())
            })
        });
        if let Some(prev) = previous {
            (prev.done)(Err(Failure("The recovery request was replaced".into())));
        }
        if let Err(error) = admitted {
            if let Some(done) = done {
                done(Err(Failure(error)));
            }
            return None;
        }
        let ticket = ticket?;
        let subs = watch_recovery_losses(services, losses, move || on_loss(ticket));
        let retained = self
            .0
            .borrow_mut()
            .get_mut(&view)
            .and_then(|s| s.preparing.as_mut())
            .filter(|p| p.ticket == ticket)
            .map(|p| p.subscriptions = subs)
            .is_some();
        retained.then(|| (ticket, seed_admission(effects, target.clone(), authority)))
    }

    pub(crate) fn finish(
        &self,
        services: &Services,
        view: ViewId,
        ticket: u64,
        result: Result<P, String>,
        policy: RecoveryOpenPolicy,
        mut on_commit: impl FnMut(&P) -> Result<(), String>,
    ) {
        let captured = self
            .0
            .borrow()
            .get(&view)
            .and_then(|s| s.preparing.as_ref())
            .filter(|p| p.ticket == ticket)
            .map(|p| (p.target.clone(), p.authority.clone()));
        let Some((target, authority)) = captured else {
            return;
        };
        let mut pending = None;
        let result = result.and_then(|prepared| {
            let losses = if policy.watch_seed_losses {
                recovery_losses(&target, &authority)
            } else {
                Vec::new()
            };
            let mut prepared = Some(prepared);
            let receipt = effects(services)?.commit_recovery_seed_snapshot(
                &target,
                &authority,
                &mut || {
                    with_optional_browser_owner(&target, policy.with_browser_owner, &mut || {
                        let prepared = prepared.take().ok_or(policy.consumed_on_finish)?;
                        let matches = self
                            .0
                            .borrow()
                            .get(&view)
                            .and_then(|s| s.preparing.as_ref())
                            .is_some_and(|p| p.ticket == ticket && p.target.same_binding(&target));
                        if !matches {
                            return Err(policy.replaced_on_finish.into());
                        }
                        on_commit(&prepared)?;
                        let mut map = self.0.borrow_mut();
                        let slot = map.get_mut(&view).ok_or(policy.replaced_on_finish)?;
                        pending = slot.preparing.take();
                        slot.seed = Some(RecoverySeedEntry {
                            target: target.clone(),
                            receipt: None,
                            prepared,
                            losses: Vec::new(),
                        });
                        Ok(())
                    })
                },
            )?;
            let subs = losses
                .into_iter()
                .map(|loss| {
                    let receipt = receipt.clone();
                    let released = policy.target_released;
                    loss.on_cancel(move || fail_receipt(&receipt, released))
                })
                .collect();
            let mut map = self.0.borrow_mut();
            let seed = map
                .get_mut(&view)
                .and_then(|s| s.seed.as_mut())
                .filter(|s| s.target.same_binding(&target))
                .ok_or(policy.seed_released)?;
            seed.receipt = Some(receipt);
            seed.losses = subs;
            Ok(())
        });
        if result.is_err() {
            let mut map = self.0.borrow_mut();
            if let Some(slot) = map.get_mut(&view) {
                if pending.is_none() && slot.preparing.as_ref().is_some_and(|p| p.ticket == ticket)
                {
                    pending = slot.preparing.take();
                }
                if policy.remove_seed_on_finish_err
                    && slot
                        .seed
                        .as_ref()
                        .is_some_and(|s| s.target.same_binding(&target))
                {
                    slot.seed = None;
                }
            }
        }
        if let Some(pending) = pending {
            drop(pending.subscriptions);
            (pending.done)(result.map_err(Failure));
        }
    }
}

pub(crate) fn finish_cancel(detached: DetachedRecovery, policy: RecoveryOpenPolicy) {
    let (pending, receipt) = detached;
    if let Some(receipt) = receipt {
        fail_receipt(&receipt, policy.target_released);
    }
    if let Some(pending) = pending {
        (pending.done)(Err(Failure(policy.view_closed.into())));
    }
}

pub(crate) fn validate_open_file(
    target: &RecoveryOpenTarget,
    surface: Surface,
    request: &RecoveryOpenFileRequest,
) -> Result<RecoveryAuthoritySnapshot, String> {
    let snapshot = target.authority_snapshot()?;
    check_selected_file(&snapshot, surface, request)?;
    Ok(snapshot)
}

pub(crate) fn validate_open_copy(
    target: &RecoveryOpenTarget,
    surface: Surface,
    request: &RecoveryOpenUntitledRequest,
) -> Result<RecoveryAuthoritySnapshot, String> {
    let snapshot = target.authority_snapshot()?;
    check_selected_copy(&snapshot, surface, request)?;
    Ok(snapshot)
}

pub(crate) fn parse_initialized_args<'a>(
    args: &'a Args,
    missing_token: &str,
    default_error: &str,
) -> Result<(&'a str, bool, String), IpcError> {
    let token = args.str(0).ok_or_else(|| thrown(missing_token))?;
    let ok = matches!(args.get(1), IpcValue::Bool(true));
    let message = args.str(2).unwrap_or(default_error).to_owned();
    Ok((token, ok, message))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_recovery_initialized(
    services: &Services,
    receipt: &RecoverySeedReceipt,
    snapshot: Option<&RecoveryAuthoritySnapshot>,
    mut owner: NativeRequestOwner,
    document: RendererGeneration,
    cancel: &CancelToken,
    ok: bool,
    message: String,
) -> Result<(), IpcError> {
    attach_document_lease(&mut owner, document)?;
    let outcome = if ok { Ok(()) } else { Err(message) };
    let host = effects(services).map_err(thrown)?;
    match snapshot {
        Some(snapshot) => {
            host.settle_recovery_seed_snapshot(receipt, snapshot, &owner, cancel, outcome)
        }
        None => host.settle_recovery_seed(receipt, &owner, cancel, outcome),
    }
    .map_err(thrown)
}
