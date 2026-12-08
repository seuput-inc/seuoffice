use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    CallContext, NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition,
    NativeClosureOutcome, NativeClosureReceipt, NativeClosureReservation, NativeRequestOwner,
};
use shell_contract::runtime::{CancelToken, RendererGeneration, Services};
use shell_contract::{IpcError, ViewId};

use crate::value::thrown;

#[derive(Clone)]
pub(crate) struct SeedAuthority {
    pub source: NativeRequestOwner,
    pub cancel: CancelToken,
    pub created: RendererGeneration,
}

impl SeedAuthority {
    pub fn stage<T>(
        &self,
        effects: &OwnedEffectsHost,
        participants: &[NativeRequestOwner],
        pending: &CancelToken,
        commit: impl FnOnce() -> T,
    ) -> Result<T, String> {
        let mut commit = Some(commit);
        let mut value = None;
        effects.with_created_many_effect(
            &self.source,
            participants,
            &self.created,
            &self.cancel,
            pending,
            &mut || {
                let commit = commit
                    .take()
                    .ok_or_else(|| "The seed was already staged".to_owned())?;
                value = Some(commit());
                Ok(())
            },
        )?;
        value.ok_or_else(|| "The seed was not staged".to_owned())
    }

    pub fn consume<T>(
        &self,
        effects: &OwnedEffectsHost,
        cx: &CallContext,
        commit: impl FnOnce() -> T,
    ) -> Result<T, IpcError> {
        let context = cx
            .native
            .clone()
            .ok_or_else(|| thrown("The seed consumer has no native document"))?;
        if !context
            .renderer()
            .is_some_and(|renderer| renderer.same_generation(&self.created))
        {
            return Err(thrown("The seed belongs to another editor document"));
        }
        let target = NativeRequestOwner {
            view: cx.sender.view,
            context,
        };
        let mut commit = Some(commit);
        let mut value = None;
        effects
            .with_owned_effect(&target, &target, &cx.cancel, &cx.cancel, &mut || {
                if cx.cancel.is_cancelled() {
                    return Err("The seed consumer was cancelled".into());
                }
                let commit = commit
                    .take()
                    .ok_or_else(|| "The seed was already consumed".to_owned())?;
                value = Some(commit());
                Ok(())
            })
            .map_err(thrown)?;
        value.ok_or_else(|| thrown("The seed was not consumed"))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SeedMessages {
    pub reservation_mismatch: &'static str,
    pub reserve_failed: Option<&'static str>,
    pub not_committed: &'static str,
    pub close_mismatch: &'static str,
    pub terminal_owner_changed: &'static str,
    pub adopted_mismatch: &'static str,
    pub already_rolled_back: &'static str,
    pub replaced_before_close: &'static str,
    pub no_browser_owner: &'static str,
    pub superseded_mismatch: &'static str,
    pub superseded_still_pending: &'static str,
    pub replaced_before_rollback: &'static str,
    pub lifetime_ended_without_close: &'static str,
    pub cancelled_before_commit: &'static str,
    pub browser_transition_mismatch: &'static str,
    pub state_busy: &'static str,
    pub changed_before_commit: &'static str,
    pub capacity_consumed: &'static str,
    pub changed_during_init: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) struct SeedPolicy {
    pub check_browser_reservation: bool,
    pub check_terminal_owner: bool,
    pub require_close_receipt_when_inactive: bool,
    pub track_view_gone_removal: bool,
    pub messages: SeedMessages,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeedStatus {
    Prepared,
    Queued,
    Consumed,
    Retired,
    RolledBack,
}

pub(crate) struct OwnedSeedEntry<T> {
    authority: SeedAuthority,
    value: T,
    status: Rc<Cell<SeedStatus>>,
    removed_version: Rc<RefCell<Option<Rc<()>>>>,
}

struct OwnedSeedBook<T> {
    entries: HashMap<ViewId, OwnedSeedEntry<T>>,
    versions: HashMap<ViewId, Rc<()>>,
}

impl<T> Default for OwnedSeedBook<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            versions: HashMap::new(),
        }
    }
}

pub(crate) struct OwnedSeedSlot<T>(Rc<RefCell<OwnedSeedBook<T>>>);

impl<T> Default for OwnedSeedSlot<T> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(OwnedSeedBook::default())))
    }
}

impl<T> Clone for OwnedSeedSlot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

fn same_version(a: Option<&Rc<()>>, b: Option<&Rc<()>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
}

pub(crate) struct OwnedSeedReceipt<T> {
    book: Rc<RefCell<OwnedSeedBook<T>>>,
    view: ViewId,
    policy: SeedPolicy,
    created: RendererGeneration,
    reservation: NativeClosureReservation,
    browser: Option<NativeBrowserOwner>,
    status: Rc<Cell<SeedStatus>>,
    closed: Cell<bool>,
    removed_version: Rc<RefCell<Option<Rc<()>>>>,
    displaced: RefCell<Option<OwnedSeedEntry<T>>>,
}

pub(crate) struct PreparedOwnedSeed<T> {
    book: Rc<RefCell<OwnedSeedBook<T>>>,
    view: ViewId,
    policy: SeedPolicy,
    reservation: NativeClosureReservation,
    browser: NativeBrowserOwner,
    expected_version: Option<Rc<()>>,
    expected_status: Option<Rc<Cell<SeedStatus>>>,
    next_version: Rc<()>,
    seed: OwnedSeedEntry<T>,
    receipt: Rc<OwnedSeedReceipt<T>>,
}

impl<T> OwnedSeedSlot<T> {
    pub(crate) fn contains_key(&self, view: &ViewId) -> bool {
        self.0.borrow().entries.contains_key(view)
    }

    pub(crate) fn on_view_gone(&self, view: ViewId) {
        let mut book = self.0.borrow_mut();
        let version = Rc::new(());
        if let Some(entry) = book.entries.remove(&view) {
            *entry.removed_version.borrow_mut() = Some(version.clone());
        }
        book.versions.insert(view, version);
    }

    pub(crate) fn forget_unreferenced(&self, view: ViewId) {
        let mut book = self.0.borrow_mut();
        if book
            .entries
            .get(&view)
            .is_some_and(|entry| Rc::strong_count(&entry.status) == 1)
        {
            book.entries.remove(&view);
        }
    }

    pub(crate) fn detach_unreferenced(&self, view: ViewId) -> Option<OwnedSeedEntry<T>> {
        let mut book = self.0.borrow_mut();
        if !book
            .entries
            .get(&view)
            .is_some_and(|entry| Rc::strong_count(&entry.status) == 1)
        {
            return None;
        }
        let entry = book.entries.remove(&view)?;
        entry.status.set(SeedStatus::Retired);
        Some(entry)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_in_transition(
        &self,
        policy: SeedPolicy,
        view: ViewId,
        value: T,
        source: NativeRequestOwner,
        cancel: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        browser: NativeBrowserOwner,
    ) -> Result<PreparedOwnedSeed<T>, String> {
        let m = policy.messages;
        if !reservation.matches(view, &created)
            || (policy.check_browser_reservation
                && !browser.reservation().same_reservation(&reservation))
        {
            return Err(m.reservation_mismatch.into());
        }
        let mut book = self.0.borrow_mut();
        book.entries.try_reserve(1).map_err(|e| {
            m.reserve_failed
                .map(str::to_owned)
                .unwrap_or_else(|| e.to_string())
        })?;
        if policy.track_view_gone_removal {
            book.versions.try_reserve(1).map_err(|e| {
                m.reserve_failed
                    .map(str::to_owned)
                    .unwrap_or_else(|| e.to_string())
            })?;
        }
        let expected_version = book.versions.get(&view).cloned();
        let expected_status = book.entries.get(&view).map(|entry| entry.status.clone());
        drop(book);
        let status = Rc::new(Cell::new(SeedStatus::Prepared));
        let removed_version = Rc::new(RefCell::new(None));
        let receipt = Rc::new(OwnedSeedReceipt {
            book: self.0.clone(),
            view,
            policy,
            created: created.clone(),
            reservation: reservation.clone(),
            browser: Some(browser.clone()),
            status: status.clone(),
            closed: Cell::new(false),
            removed_version: removed_version.clone(),
            displaced: RefCell::new(None),
        });
        Ok(PreparedOwnedSeed {
            book: self.0.clone(),
            view,
            policy,
            reservation,
            browser,
            expected_version,
            expected_status,
            next_version: Rc::new(()),
            seed: OwnedSeedEntry {
                authority: SeedAuthority {
                    source,
                    cancel,
                    created,
                },
                value,
                status,
                removed_version,
            },
            receipt,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn queue_owned(
        &self,
        services: &Services,
        policy: SeedPolicy,
        view: ViewId,
        value: T,
        source: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: CancelToken,
        pending: CancelToken,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<OwnedSeedReceipt<T>, String> {
        let m = policy.messages;
        if !reservation.matches(view, &created) {
            return Err(m.reservation_mismatch.into());
        }
        let effects = services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| "The native seed effect host is unavailable".to_owned())?;
        let authority = SeedAuthority {
            source,
            cancel,
            created: created.clone(),
        };
        let version = self.0.borrow().versions.get(&view).cloned();
        let status = Rc::new(Cell::new(SeedStatus::Queued));
        let removed_version = Rc::new(RefCell::new(None));
        let entry = OwnedSeedEntry {
            authority: authority.clone(),
            value,
            status: status.clone(),
            removed_version: removed_version.clone(),
        };
        let displaced = authority.stage(&effects, participants, &pending, || {
            if policy.track_view_gone_removal
                && !same_version(self.0.borrow().versions.get(&view), version.as_ref())
            {
                return Err(m.changed_before_commit.into());
            }
            initialize()?;
            let mut book = self.0.borrow_mut();
            if policy.track_view_gone_removal
                && !same_version(book.versions.get(&view), version.as_ref())
            {
                return Err(m.changed_during_init.into());
            }
            let displaced = book.entries.insert(view, entry);
            if policy.track_view_gone_removal {
                book.versions.insert(view, Rc::new(()));
            }
            Ok::<_, String>(displaced)
        })??;
        Ok(OwnedSeedReceipt {
            book: self.0.clone(),
            view,
            policy,
            created,
            reservation,
            browser: None,
            status,
            closed: Cell::new(false),
            removed_version,
            displaced: RefCell::new(displaced),
        })
    }

    pub(crate) fn consume(
        &self,
        services: &Services,
        cx: &CallContext,
    ) -> Result<Option<(SeedAuthority, Option<T>)>, IpcError> {
        let view = cx.sender.view;
        let captured = self
            .0
            .borrow()
            .entries
            .get(&view)
            .map(|entry| (entry.authority.clone(), entry.status.clone()));
        let Some((authority, status)) = captured else {
            return Ok(None);
        };
        let effects = services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| thrown("The native seed effect host is unavailable"))?;
        let value = authority.consume(&effects, cx, || {
            let mut book = self.0.borrow_mut();
            if !book
                .entries
                .get(&view)
                .is_some_and(|entry| Rc::ptr_eq(&entry.status, &status))
            {
                return None;
            }
            let entry = book.entries.remove(&view)?;
            entry.status.set(SeedStatus::Consumed);
            book.versions.insert(view, Rc::new(()));
            Some(entry.value)
        })?;
        Ok(Some((authority, value)))
    }
}

impl<T> PreparedOwnedSeed<T> {
    pub(crate) fn receipt(&self) -> Rc<OwnedSeedReceipt<T>> {
        self.receipt.clone()
    }

    pub(crate) fn commit(
        self,
        transition: &NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Rc<OwnedSeedReceipt<T>>, String> {
        let m = self.policy.messages;
        if self.receipt.status.get() != SeedStatus::Prepared {
            return Err(m.cancelled_before_commit.into());
        }
        if !transition.matches(&self.reservation)
            || !(transition.matches_owner(&self.browser)
                || transition.proposes_owner(&self.browser))
        {
            return Err(m.browser_transition_mismatch.into());
        }
        let mut book = self.book.try_borrow_mut().map_err(|_| m.state_busy)?;
        if self.policy.track_view_gone_removal {
            if !same_version(
                book.versions.get(&self.view),
                self.expected_version.as_ref(),
            ) {
                return Err(m.changed_before_commit.into());
            }
            if book.entries.capacity() == book.entries.len()
                && !book.entries.contains_key(&self.view)
                || book.versions.capacity() == book.versions.len()
                    && !book.versions.contains_key(&self.view)
            {
                return Err(m.capacity_consumed.into());
            }
        } else {
            let current = book.entries.get(&self.view).map(|entry| &entry.status);
            let same = match (current, self.expected_status.as_ref()) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                _ => false,
            };
            if !same {
                return Err(m.changed_before_commit.into());
            }
            if current.is_none() && book.entries.len() == book.entries.capacity() {
                return Err(m.capacity_consumed.into());
            }
        }
        initialize()?;
        let displaced = book.entries.insert(self.view, self.seed);
        if self.policy.track_view_gone_removal {
            book.versions.insert(self.view, self.next_version);
        }
        *self.receipt.displaced.borrow_mut() = displaced;
        self.receipt.status.set(SeedStatus::Queued);
        drop(book);
        Ok(self.receipt)
    }
}

impl<T> OwnedSeedReceipt<T> {
    pub(crate) fn was_consumed(&self) -> bool {
        self.status.get() == SeedStatus::Consumed
    }

    fn with_optional_terminal_owner<R>(
        &self,
        proof: &NativeClosureReceipt,
        f: impl FnOnce() -> Result<R, String>,
    ) -> Result<R, String> {
        if self.policy.check_terminal_owner
            && let Some(browser) = &self.browser
        {
            proof.with_terminal_owner(browser, |transition| {
                if !transition.matches(&self.reservation, browser) {
                    return Err(self.policy.messages.terminal_owner_changed.into());
                }
                f()
            })
        } else {
            f()
        }
    }

    pub(crate) fn retire_closed(&self, proof: &NativeClosureReceipt) -> Result<(), String> {
        let m = self.policy.messages;
        if matches!(
            self.status.get(),
            SeedStatus::Prepared | SeedStatus::RolledBack
        ) {
            return Err(m.not_committed.into());
        }
        if !proof.matches(&self.reservation, self.view, &self.created) {
            return Err(m.close_mismatch.into());
        }
        self.with_optional_terminal_owner(proof, || {
            self.closed.set(true);
            Ok(())
        })
    }

    pub(crate) fn retire_adopted(&self, proof: &NativeClosureReceipt) -> Result<(), String> {
        let m = self.policy.messages;
        if self.policy.track_view_gone_removal && self.status.get() == SeedStatus::Prepared {
            return Err(m.not_committed.into());
        }
        if !proof.matches(&self.reservation, self.view, &self.created)
            || proof.outcome() != NativeClosureOutcome::Closed
        {
            return Err(m.adopted_mismatch.into());
        }
        let removed = self.with_optional_terminal_owner(proof, || {
            match self.status.get() {
                SeedStatus::Prepared => return Err(m.not_committed.into()),
                SeedStatus::RolledBack => {
                    return if self.policy.track_view_gone_removal {
                        Ok(None)
                    } else {
                        Err(m.already_rolled_back.into())
                    };
                }
                SeedStatus::Consumed | SeedStatus::Retired => {
                    self.displaced.borrow_mut().take();
                    return Ok(None);
                }
                SeedStatus::Queued => {}
            }
            let mut book = self.book.borrow_mut();
            let current = book.entries.get(&self.view);
            let mine = current.is_some_and(|entry| Rc::ptr_eq(&entry.status, &self.status));
            let removed_matching = self.policy.track_view_gone_removal
                && current.is_none()
                && same_version(
                    book.versions.get(&self.view),
                    self.removed_version.borrow().as_ref(),
                )
                && self.removed_version.borrow().is_some();
            if !mine && !removed_matching {
                return Err(m.replaced_before_close.into());
            }
            let removed = if mine {
                let removed = book.entries.remove(&self.view);
                if self.policy.track_view_gone_removal {
                    book.versions.insert(self.view, Rc::new(()));
                }
                removed
            } else {
                None
            };
            self.status.set(SeedStatus::Retired);
            self.displaced.borrow_mut().take();
            Ok(removed)
        })?;
        drop(removed);
        Ok(())
    }

    pub(crate) fn retire_superseded(&self, proof: &NativeBrowserSuperseded) -> Result<(), String> {
        let m = self.policy.messages;
        let browser = self.browser.as_ref().ok_or(m.no_browser_owner)?;
        if !proof.matches(&self.reservation, browser) {
            return Err(m.superseded_mismatch.into());
        }
        match self.status.get() {
            SeedStatus::Prepared | SeedStatus::RolledBack => {
                return Err(m.not_committed.into());
            }
            SeedStatus::Retired => return Ok(()),
            SeedStatus::Consumed => {}
            SeedStatus::Queued => {
                let book = self.book.borrow();
                if book
                    .entries
                    .get(&self.view)
                    .is_some_and(|entry| Rc::ptr_eq(&entry.status, &self.status))
                {
                    return Err(m.superseded_still_pending.into());
                }
            }
        }
        self.status.set(SeedStatus::Retired);
        drop(self.displaced.borrow_mut().take());
        Ok(())
    }

    pub(crate) fn rollback(&self) -> Result<(), String> {
        let m = self.policy.messages;
        match self.status.get() {
            SeedStatus::Prepared => {
                self.status.set(SeedStatus::RolledBack);
                return Ok(());
            }
            SeedStatus::Consumed | SeedStatus::Retired | SeedStatus::RolledBack => {
                self.displaced.borrow_mut().take();
                return Ok(());
            }
            SeedStatus::Queued => {}
        }
        let mut book = self.book.borrow_mut();
        let current = book.entries.get(&self.view);
        let mine = current.is_some_and(|entry| Rc::ptr_eq(&entry.status, &self.status));
        let removed_matching = self.policy.track_view_gone_removal
            && current.is_none()
            && self.closed.get()
            && same_version(
                book.versions.get(&self.view),
                self.removed_version.borrow().as_ref(),
            )
            && self.removed_version.borrow().is_some();
        if !mine && !removed_matching {
            return Err(m.replaced_before_rollback.into());
        }
        if self.policy.require_close_receipt_when_inactive
            && !self.created.is_active()
            && !self.closed.get()
        {
            return Err(m.lifetime_ended_without_close.into());
        }
        let removed = if mine {
            book.entries.remove(&self.view)
        } else {
            None
        };
        let mut displaced = self.displaced.borrow_mut().take();
        if displaced
            .as_ref()
            .is_some_and(|entry| entry.status.get() == SeedStatus::Queued)
            && let Some(entry) = displaced.take()
        {
            book.entries.insert(self.view, entry);
        }
        if self.policy.track_view_gone_removal {
            book.versions.insert(self.view, Rc::new(()));
        }
        self.status.set(SeedStatus::RolledBack);
        drop(book);
        drop(removed);
        drop(displaced);
        Ok(())
    }
}
