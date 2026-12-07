use std::rc::Rc;

use main_core::slides::seed_queue::{SeedEntry, SlidesSeedOptions};
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    CallContext, NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition,
    NativeClosureReceipt, NativeClosureReservation, NativeRequestOwner,
};
use shell_contract::runtime::{CancelToken, RendererGeneration};
use shell_contract::{IpcError, IpcValue, ViewId};

use super::state::{App, DeckHandle, SlideSession, StagedBinding};
use crate::owned_seed::{OwnedSeedReceipt, PreparedOwnedSeed, SeedMessages, SeedPolicy};
use crate::value::{obj, thrown};

const POLICY: SeedPolicy = SeedPolicy {
    check_browser_reservation: true,
    check_terminal_owner: true,
    require_close_receipt_when_inactive: true,
    track_view_gone_removal: false,
    messages: SeedMessages {
        reservation_mismatch: "The presentation seed reservation does not match its target",
        reserve_failed: Some("The presentation seed could not be reserved"),
        not_committed: "The presentation seed was not committed",
        close_mismatch: "The native close receipt does not match the presentation seed",
        terminal_owner_changed: "The presentation terminal owner changed",
        adopted_mismatch: "The adopted presentation close receipt does not match",
        already_rolled_back: "The presentation seed was already rolled back",
        replaced_before_close: "The presentation seed was replaced before adopted close",
        no_browser_owner: "The presentation seed has no captured browser owner",
        superseded_mismatch: "The supersession belongs to another presentation browser",
        superseded_still_pending: "The superseded presentation seed is still current",
        replaced_before_rollback: "The presentation seed was replaced before rollback",
        lifetime_ended_without_close: "The presentation seed lifetime ended without a close receipt",
        cancelled_before_commit: "The presentation seed preparation was cancelled",
        browser_transition_mismatch: "The presentation seed browser changed",
        state_busy: "The presentation seed state is busy",
        changed_before_commit: "The presentation seed changed before admission",
        capacity_consumed: "The presentation seed reservation was consumed",
        changed_during_init: "The presentation seed changed during initialization",
    },
};

pub struct SlidesSeedRollback(Rc<OwnedSeedReceipt<SeedEntry>>);

pub struct PreparedSlidesSeed {
    inner: PreparedOwnedSeed<SeedEntry>,
    receipt: Rc<SlidesSeedRollback>,
}

impl PreparedSlidesSeed {
    fn new(inner: PreparedOwnedSeed<SeedEntry>) -> Self {
        let receipt = Rc::new(SlidesSeedRollback(inner.receipt()));
        Self { inner, receipt }
    }

    pub fn receipt(&self) -> Rc<SlidesSeedRollback> {
        Rc::clone(&self.receipt)
    }

    pub fn commit(
        self,
        transition: &NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Rc<SlidesSeedRollback>, String> {
        self.inner
            .commit(transition, initialize)
            .map(|_| self.receipt)
    }
}

impl SlidesSeedRollback {
    pub fn was_consumed(&self) -> bool {
        self.0.was_consumed()
    }

    pub fn retire_closed(&self, proof: &NativeClosureReceipt) -> Result<(), String> {
        self.0.retire_closed(proof)
    }

    pub fn retire_adopted(&self, proof: &NativeClosureReceipt) -> Result<(), String> {
        self.0.retire_adopted(proof)
    }

    pub fn retire_superseded(&self, proof: &NativeBrowserSuperseded) -> Result<(), String> {
        self.0.retire_superseded(proof)
    }

    pub fn rollback(&self) -> Result<(), String> {
        self.0.rollback()
    }
}

fn seed_entry(bytes: Vec<u8>, suggested_name: String) -> SeedEntry {
    SeedEntry {
        deck: bytes,
        options: SlidesSeedOptions {
            ask_path_on_first_save: Some(true),
            suggested_name: Some(suggested_name),
            ..Default::default()
        },
    }
}

impl super::SlidesViews {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_seed_in_transition(
        &self,
        view: ViewId,
        bytes: Vec<u8>,
        suggested_name: String,
        source: NativeRequestOwner,
        cancel: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        browser: NativeBrowserOwner,
    ) -> Result<PreparedSlidesSeed, String> {
        let slot = self.0.state.borrow().owned_seeds.clone();
        slot.prepare_in_transition(
            POLICY,
            view,
            seed_entry(bytes, suggested_name),
            source,
            cancel,
            created,
            reservation,
            browser,
        )
        .map(PreparedSlidesSeed::new)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn queue_seed_owned(
        &self,
        view: ViewId,
        bytes: Vec<u8>,
        suggested_name: String,
        source: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: CancelToken,
        pending: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<SlidesSeedRollback, String> {
        let slot = self.0.state.borrow().owned_seeds.clone();
        slot.queue_owned(
            &self.0.services,
            POLICY,
            view,
            seed_entry(bytes, suggested_name),
            source,
            participants,
            cancel,
            pending,
            created,
            reservation,
            initialize,
        )
        .map(|receipt| SlidesSeedRollback(Rc::new(receipt)))
    }
}

impl App {
    pub(super) fn open_owned_seed(
        &self,
        cx: &CallContext,
        fit: f64,
    ) -> Result<Option<IpcValue>, IpcError> {
        let view = cx.sender.view;
        let slot = self.state.borrow().owned_seeds.clone();
        let Some((authority, entry)) = slot.consume(&self.services, cx)? else {
            return Ok(None);
        };
        let entry = entry.ok_or_else(|| thrown("The seed was already consumed"))?;
        let effects = self
            .services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| thrown("The native seed effect host is unavailable"))?;
        let owner = super::session::render_owner(cx)?;
        if self.state.borrow().has_session(view) {
            return Err(thrown(
                "The seed destination already contains a presentation",
            ));
        }
        let deck = self
            .engine
            .open(&entry.deck)
            .map_err(|error| thrown(error.0))?;
        let mut session = SlideSession::new("", DeckHandle::new(deck, self.engine.clone()), fit);
        let staged = StagedBinding::new(self.engine.clone(), deck, &owner)
            .map_err(|error| thrown(error.0))?;
        session.ask_path_on_first_save = entry.options.ask_path_on_first_save == Some(true);
        session.first_save_name = entry.options.suggested_name;
        session.core.mark_meta_dirty();
        session.core.schedule_history_notify();
        let slides = self.render_all(&session, &owner)?;
        let payload = obj([
            ("slides", slides.clone()),
            (
                "size",
                self.size_value(self.engine.size(deck).map_err(|error| thrown(error.0))?),
            ),
        ]);
        let result = self.open_result(&session, slides)?;
        staged.commit(None).map_err(|error| thrown(error.0))?;
        authority.consume(&effects, cx, || {
            let mut state = self.state.borrow_mut();
            if state.has_session(view) {
                return Err(thrown("The seed destination changed while it was opening"));
            }
            state
                .set_initial_session(owner.clone(), session)
                .map_err(thrown)?;
            Ok(())
        })??;
        effects
            .emit_owned(
                &owner,
                &owner,
                &cx.cancel,
                &cx.cancel,
                "slides:deck-changed",
                vec![payload],
            )
            .map_err(thrown)?;
        Ok(Some(authority.consume(&effects, cx, || result)?))
    }
}
