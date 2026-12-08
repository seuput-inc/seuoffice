//! Shared saved-document actor registration, target lifetime subscriptions,
//! and native origin admission helpers for D1 editors (`diagram` and `slides`).

use std::cell::Cell;
use std::rc::Rc;

use shell_contract::IpcError;
use shell_contract::editors::{PreparedSavedDocument, SavedActorRegistration, Then};
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    CallContext, NativeBrowserSuperseded, NativeBrowserTransition, NativeClosureReceipt,
    NativeRequestOwner, NativeSavedDocument, NativeSavedTarget,
};
use shell_contract::runtime::{CancelSubscription, CancelToken, Services};

use crate::value::thrown;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Prepared,
    Committed,
    Draining,
    Closed,
    Superseded,
    RolledBack,
}

/// Editor-specific hooks for [`PreparedSavedDocument`] and [`SavedActorRegistration`].
pub(crate) trait SavedActor: 'static {
    type Staged;

    fn validate_and_commit(
        &self,
        staged: &mut Option<Self::Staged>,
        target: &NativeSavedTarget,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError>;

    fn on_drop_uncommitted(&self, _staged: Self::Staged) {}

    fn on_retire_closed(
        &self,
        target: &NativeSavedTarget,
        first_close: bool,
        phase: &Cell<Phase>,
        then: Then<()>,
    );

    fn on_retire_superseded(&self, target: &NativeSavedTarget, phase: &Cell<Phase>, then: Then<()>);

    fn on_rollback_closed(
        &self,
        _target: &NativeSavedTarget,
        _phase: &Cell<Phase>,
        then: Then<()>,
    ) {
        then(Ok(()));
    }
}

struct Registration<A: SavedActor> {
    actor: A,
    target: NativeSavedTarget,
    phase: Cell<Phase>,
}

struct Prepared<A: SavedActor> {
    registration: Rc<Registration<A>>,
    staged: Option<A::Staged>,
}

impl<A: SavedActor> Drop for Prepared<A> {
    fn drop(&mut self) {
        if let Some(staged) = self.staged.take() {
            self.registration.actor.on_drop_uncommitted(staged);
        }
    }
}

impl<A: SavedActor> PreparedSavedDocument for Prepared<A> {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let target = &self.registration.target;
        if self.registration.phase.get() != Phase::Prepared || self.staged.is_none() {
            return Err(thrown(
                "The saved document actor was already committed or released",
            ));
        }
        if !transition.matches(target.reservation())
            || !(transition.matches_owner(target.browser())
                || transition.proposes_owner(target.browser()))
        {
            return Err(thrown(
                "The saved document belongs to another browser transition",
            ));
        }
        self.registration
            .actor
            .validate_and_commit(&mut self.staged, target, next)?;
        self.registration.phase.set(Phase::Committed);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Rc<dyn SavedActorRegistration> {
        self.registration.clone()
    }
}

impl<A: SavedActor> SavedActorRegistration for Registration<A> {
    fn retire_closed(&self, proof: NativeClosureReceipt, then: Then<()>) {
        if !matches!(self.phase.get(), Phase::Committed | Phase::Closed)
            || !proof.matches(
                self.target.reservation(),
                self.target.view(),
                self.target.created(),
            )
        {
            return then(Err(thrown("The saved document close proof does not match")));
        }
        let first_close = self.phase.get() != Phase::Closed;
        self.actor
            .on_retire_closed(&self.target, first_close, &self.phase, then);
    }

    fn retire_superseded(&self, proof: NativeBrowserSuperseded, then: Then<()>) {
        if !matches!(self.phase.get(), Phase::Committed | Phase::Superseded)
            || !proof.matches(self.target.reservation(), self.target.browser())
        {
            return then(Err(thrown(
                "The saved document supersession proof does not match",
            )));
        }
        self.actor
            .on_retire_superseded(&self.target, &self.phase, then);
    }

    fn rollback(&self, then: Then<()>) {
        match self.phase.get() {
            Phase::Prepared | Phase::RolledBack | Phase::Superseded => {
                self.phase.set(Phase::RolledBack);
                then(Ok(()));
            }
            Phase::Committed => then(Err(thrown(
                "The saved document actor lacks its exact close proof",
            ))),
            Phase::Draining => then(Err(thrown("The saved document cleanup is already running"))),
            Phase::Closed => self
                .actor
                .on_rollback_closed(&self.target, &self.phase, then),
        }
    }
}

pub(crate) fn prepared<A: SavedActor>(
    actor: A,
    target: NativeSavedTarget,
    staged: A::Staged,
) -> Box<dyn PreparedSavedDocument> {
    Box::new(Prepared {
        registration: Rc::new(Registration {
            actor,
            target,
            phase: Cell::new(Phase::Prepared),
        }),
        staged: Some(staged),
    })
}

/// Collect all cancellation/lifetime tokens governing a [`NativeSavedTarget`].
pub(crate) fn target_controls(
    target: &NativeSavedTarget,
    include_participant_renderers: bool,
) -> Result<Vec<CancelToken>, IpcError> {
    let mut controls = vec![
        target.cancel().clone(),
        target.pending().clone(),
        target.created().loss_token(),
    ];
    controls.extend_from_slice(target.additional());
    for owner in target.participants() {
        controls.push(
            owner
                .loss_token()
                .ok_or_else(|| thrown("A saved document owner is unavailable"))?,
        );
        if include_participant_renderers {
            controls.push(
                owner
                    .context
                    .renderer()
                    .ok_or_else(|| thrown("A saved document renderer is unavailable"))?
                    .loss_token(),
            );
        }
    }
    controls.extend(target.output().loss_tokens().map_err(thrown)?);
    Ok(controls)
}

/// Subscribe each control token to run `on_loss` on the core thread.
pub(crate) fn watch_controls(
    services: &Services,
    controls: &[CancelToken],
    on_loss: impl Fn() + Send + Sync + 'static,
) -> Result<Vec<CancelSubscription>, IpcError> {
    let on_loss = std::sync::Arc::new(on_loss);
    let mut subs = Vec::new();
    subs.try_reserve(controls.len() + 1)
        .map_err(|_| thrown("The saved document lifetime could not be allocated"))?;
    for control in controls {
        let core = services.core.clone();
        let on_loss = on_loss.clone();
        subs.push(control.on_cancel(move || {
            core.post(Box::new(move || on_loss()));
        }));
    }
    Ok(subs)
}

pub(crate) fn effects(services: &Services) -> Result<OwnedEffectsHost, String> {
    services
        .hosts
        .get::<OwnedEffectsHost>()
        .cloned()
        .ok_or_else(|| "The saved document effect host is unavailable".to_owned())
}

pub(crate) fn native_owner(cx: &CallContext) -> Result<NativeRequestOwner, String> {
    Ok(NativeRequestOwner {
        view: cx.sender.view,
        context: cx
            .native
            .clone()
            .ok_or("The saved document request has no native frame")?,
    })
}

pub(crate) fn with_same_origin(
    services: &Services,
    document: &NativeSavedDocument,
    cx: &CallContext,
    extra: &[&CancelToken],
    effect: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let actual = native_owner(cx)?;
    let target = document.target();
    effects(services)?.with_native_saved_document_same_origin(
        document,
        &actual,
        &cx.cancel,
        &[],
        target.cancel(),
        target.pending(),
        extra,
        &mut |_| effect(),
    )
}
