use std::rc::Rc;

use super::app::{MindmapApp, Seed};
use crate::owned_seed::{OwnedSeedReceipt, PreparedOwnedSeed, SeedMessages, SeedPolicy};
use shell_contract::ipc::{
    CallContext, NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition,
    NativeClosureReceipt, NativeClosureReservation, NativeRequestOwner,
};
use shell_contract::runtime::{CancelToken, RendererGeneration};
use shell_contract::{IpcError, ViewId};

const POLICY: SeedPolicy = SeedPolicy {
    check_browser_reservation: false,
    check_terminal_owner: false,
    require_close_receipt_when_inactive: false,
    track_view_gone_removal: true,
    messages: SeedMessages {
        reservation_mismatch: "The native closure reservation belongs to another mindmap",
        reserve_failed: None,
        not_committed: "The mindmap seed was not committed",
        close_mismatch: "The close receipt belongs to another mindmap",
        terminal_owner_changed: "The mindmap terminal owner changed",
        adopted_mismatch: "The close receipt belongs to another mindmap",
        already_rolled_back: "The mindmap seed was already rolled back",
        replaced_before_close: "The mindmap seed was replaced before close",
        no_browser_owner: "The mindmap seed supersession proof does not match",
        superseded_mismatch: "The mindmap seed supersession proof does not match",
        superseded_still_pending: "The superseded mindmap seed is still pending",
        replaced_before_rollback: "The mindmap seed was replaced before rollback",
        lifetime_ended_without_close: "The mindmap seed lifetime ended without a close receipt",
        cancelled_before_commit: "The mindmap seed was cancelled before publication",
        browser_transition_mismatch: "The mindmap seed browser transition does not match",
        state_busy: "The mindmap seed state is busy",
        changed_before_commit: "The mindmap seed changed before publication",
        capacity_consumed: "The mindmap seed capacity was consumed",
        changed_during_init: "The mindmap seed changed during initialization",
    },
};

pub struct MindmapSeedReceipt(Rc<OwnedSeedReceipt<Seed>>);

impl MindmapSeedReceipt {
    pub fn was_consumed(&self) -> bool {
        self.0.was_consumed()
    }

    pub fn retire_closed(&self, closure: &NativeClosureReceipt) -> Result<(), String> {
        self.0.retire_closed(closure)
    }

    pub fn retire_adopted(&self, closure: &NativeClosureReceipt) -> Result<(), String> {
        self.0.retire_adopted(closure)
    }

    pub fn retire_superseded(&self, proof: &NativeBrowserSuperseded) -> Result<(), String> {
        self.0.retire_superseded(proof)
    }

    pub fn rollback(&self) -> Result<(), String> {
        self.0.rollback()
    }
}

pub struct PreparedMindmapSeed {
    inner: PreparedOwnedSeed<Seed>,
    receipt: Rc<MindmapSeedReceipt>,
}

impl PreparedMindmapSeed {
    fn new(inner: PreparedOwnedSeed<Seed>) -> Self {
        let receipt = Rc::new(MindmapSeedReceipt(inner.receipt()));
        Self { inner, receipt }
    }

    pub fn receipt(&self) -> Rc<MindmapSeedReceipt> {
        Rc::clone(&self.receipt)
    }

    pub fn commit(
        self,
        transition: &NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Rc<MindmapSeedReceipt>, String> {
        self.inner
            .commit(transition, initialize)
            .map(|_| self.receipt)
    }
}

impl MindmapApp {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_seed_in_transition(
        &self,
        view: ViewId,
        seed: Seed,
        source: NativeRequestOwner,
        cancel: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        browser: NativeBrowserOwner,
    ) -> Result<PreparedMindmapSeed, String> {
        let slot = self.0.state.borrow().owned_seeds.clone();
        slot.prepare_in_transition(
            POLICY,
            view,
            seed,
            source,
            cancel,
            created,
            reservation,
            browser,
        )
        .map(PreparedMindmapSeed::new)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn queue_seed_owned(
        &self,
        view: ViewId,
        seed: Seed,
        source: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: CancelToken,
        pending: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Rc<MindmapSeedReceipt>, String> {
        let slot = self.0.state.borrow().owned_seeds.clone();
        slot.queue_owned(
            &self.0.services,
            POLICY,
            view,
            seed,
            source,
            participants,
            cancel,
            pending,
            created,
            reservation,
            initialize,
        )
        .map(|receipt| Rc::new(MindmapSeedReceipt(Rc::new(receipt))))
    }

    pub(super) fn take_seed_for(&self, cx: &CallContext) -> Result<Option<Seed>, IpcError> {
        let slot = self.0.state.borrow().owned_seeds.clone();
        match slot.consume(&self.0.services, cx)? {
            Some((_, seed)) => Ok(seed),
            None => Ok(self.take_seed(cx.sender.view)),
        }
    }
}
