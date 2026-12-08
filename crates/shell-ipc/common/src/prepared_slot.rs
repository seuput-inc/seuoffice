//! Generic browser-transition-validated queued slot (`QueuedSlotMap<T>`,
//! `PreparedSlot<T>`, `ValidatedSlot<T>`, `SlotReceipt<T>`) shared by editors
//! that queue per-view pending opens or blank seeds before navigation.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use shell_contract::ViewId;
use shell_contract::ipc::{
    NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition, NativeClosureOutcome,
    NativeClosureReceipt, NativeClosureReservation,
};
use shell_contract::runtime::{RendererGeneration, Services, Views};

use crate::core::ViewMap;

/// Static error text customization so each domain preserves its exact messages.
#[derive(Clone, Copy)]
pub struct SlotMessages {
    pub reservation_mismatch: &'static str,
    pub view_unavailable: &'static str,
    pub owner_changed: &'static str,
    pub already_queued: &'static str,
    pub pending_changed: &'static str,
    pub not_queued: &'static str,
    pub owner_unavailable: &'static str,
    pub close_mismatch: &'static str,
    pub not_closed: &'static str,
    pub replaced: &'static str,
    pub unavailable: &'static str,
    pub superseded_mismatch: &'static str,
    pub superseded_not_retired: &'static str,
    pub removed_without_close: &'static str,
    pub renderer_replaced: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Pending,
    Consumed,
    Removed,
    Replaced,
}

struct QueuedEntry<T> {
    value: Option<T>,
    identity: Rc<Cell<EntryState>>,
}

impl<T> Drop for QueuedEntry<T> {
    fn drop(&mut self) {
        if self.identity.get() == EntryState::Pending {
            self.identity.set(EntryState::Removed);
        }
    }
}

/// Per-view map of queued entries whose lifecycle is tracked under browser transitions.
pub struct QueuedSlotMap<T> {
    map: ViewMap<QueuedEntry<T>>,
}

impl<T> Clone for QueuedSlotMap<T> {
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}

impl<T: 'static> QueuedSlotMap<T> {
    pub fn new(services: &Services) -> Self {
        Self {
            map: ViewMap::new(services),
        }
    }

    pub fn get(&self, view: ViewId) -> Option<T>
    where
        T: Clone,
    {
        self.map
            .with(view, |entry| entry.and_then(|e| e.value.clone()))
    }

    pub fn contains(&self, view: ViewId) -> bool {
        self.map.contains(view)
    }

    pub fn insert(&self, view: ViewId, value: T) -> Option<T> {
        self.map
            .insert(
                view,
                QueuedEntry {
                    value: Some(value),
                    identity: Rc::new(Cell::new(EntryState::Pending)),
                },
            )
            .and_then(|mut entry| {
                entry.identity.set(EntryState::Replaced);
                entry.value.take()
            })
    }

    pub fn remove(&self, view: ViewId) -> Option<T> {
        self.map.remove(view).and_then(|mut entry| {
            entry.identity.set(EntryState::Consumed);
            entry.value.take()
        })
    }

    pub fn prepare(
        &self,
        views: Arc<dyn Views>,
        view: ViewId,
        value: T,
        created: RendererGeneration,
        reservation: &NativeClosureReservation,
        messages: SlotMessages,
    ) -> Result<PreparedSlot<T>, String> {
        if !reservation.matches(view, &created) {
            return Err(messages.reservation_mismatch.into());
        }
        if !views
            .renderer_generation(view)
            .is_some_and(|actual| actual.same_generation(&created) && actual.is_active())
        {
            return Err(messages.view_unavailable.into());
        }
        self.map.reserve(1);
        let expected = self
            .map
            .with(view, |entry| entry.map(|entry| Rc::clone(&entry.identity)));
        let identity = Rc::new(Cell::new(EntryState::Pending));
        Ok(PreparedSlot {
            slots: self.clone(),
            views,
            messages,
            view,
            created,
            reservation: reservation.clone(),
            owner: None,
            expected,
            entry: Some(QueuedEntry {
                value: Some(value),
                identity: Rc::clone(&identity),
            }),
            displaced: None,
            identity,
            committed: false,
        })
    }
}

pub struct PreparedSlot<T: 'static> {
    slots: QueuedSlotMap<T>,
    views: Arc<dyn Views>,
    messages: SlotMessages,
    view: ViewId,
    created: RendererGeneration,
    reservation: NativeClosureReservation,
    owner: Option<NativeBrowserOwner>,
    expected: Option<Rc<Cell<EntryState>>>,
    entry: Option<QueuedEntry<T>>,
    displaced: Option<QueuedEntry<T>>,
    identity: Rc<Cell<EntryState>>,
    committed: bool,
}

pub struct ValidatedSlot<'a, T: 'static> {
    prepared: &'a mut PreparedSlot<T>,
    owner: NativeBrowserOwner,
    _transition: PhantomData<&'a NativeBrowserTransition<'a>>,
}

pub struct SlotReceipt<T: 'static> {
    slots: QueuedSlotMap<T>,
    views: Arc<dyn Views>,
    messages: SlotMessages,
    view: ViewId,
    created: RendererGeneration,
    identity: Rc<Cell<EntryState>>,
    reservation: NativeClosureReservation,
    owner: NativeBrowserOwner,
    displaced: RefCell<Option<QueuedEntry<T>>>,
    closed: Cell<bool>,
}

impl<T: 'static> PreparedSlot<T> {
    pub fn validate_in_transition<'a>(
        &'a mut self,
        transition: &'a NativeBrowserTransition<'a>,
        owner: &NativeBrowserOwner,
    ) -> Result<ValidatedSlot<'a, T>, String> {
        if !transition.matches(&self.reservation)
            || !(transition.matches_owner(owner) || transition.proposes_owner(owner))
        {
            return Err(self.messages.owner_changed.into());
        }
        if self.committed || self.entry.is_none() {
            return Err(self.messages.already_queued.into());
        }
        let current = self
            .slots
            .map
            .with(self.view, |entry| entry.map(|e| Rc::clone(&e.identity)));
        let same = match (&current, &self.expected) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        };
        if !same {
            return Err(self.messages.pending_changed.into());
        }
        Ok(ValidatedSlot {
            prepared: self,
            owner: owner.clone(),
            _transition: PhantomData,
        })
    }

    pub fn commit_admitted(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        owner: &NativeBrowserOwner,
    ) -> Result<(), String> {
        self.validate_in_transition(transition, owner)?.commit();
        Ok(())
    }

    pub fn finish(mut self) -> Result<SlotReceipt<T>, String> {
        if !self.committed {
            return Err(self.messages.not_queued.into());
        }
        Ok(SlotReceipt {
            slots: self.slots.clone(),
            views: Arc::clone(&self.views),
            messages: self.messages,
            view: self.view,
            created: self.created.clone(),
            reservation: self.reservation.clone(),
            owner: self.owner.take().ok_or(self.messages.owner_unavailable)?,
            identity: Rc::clone(&self.identity),
            displaced: RefCell::new(self.displaced.take()),
            closed: Cell::new(false),
        })
    }
}

impl<T: 'static> ValidatedSlot<'_, T> {
    pub fn commit(self) {
        let prepared = self.prepared;
        prepared.displaced = prepared.slots.map.insert(
            prepared.view,
            prepared.entry.take().expect("validated queued entry"),
        );
        if let Some(previous) = &prepared.displaced {
            previous.identity.set(EntryState::Replaced);
        }
        prepared.owner = Some(self.owner);
        prepared.committed = true;
    }
}

impl<T: 'static> SlotReceipt<T> {
    pub fn was_consumed(&self) -> bool {
        self.identity.get() == EntryState::Consumed
    }

    pub fn retire_closed(&self, receipt: &NativeClosureReceipt) -> Result<(), String> {
        if !receipt.matches(&self.reservation, self.view, &self.created) {
            return Err(self.messages.close_mismatch.into());
        }
        self.closed.set(true);
        Ok(())
    }

    pub fn retire_adopted(&self, receipt: &NativeClosureReceipt) -> Result<(), String> {
        self.retire_closed(receipt)?;
        if receipt.outcome() != NativeClosureOutcome::Closed {
            return Err(self.messages.not_closed.into());
        }
        match self.identity.get() {
            EntryState::Consumed | EntryState::Removed => return Ok(()),
            EntryState::Replaced => return Err(self.messages.replaced.into()),
            EntryState::Pending => {}
        }
        let same = self.slots.map.with(self.view, |entry| {
            entry.is_some_and(|entry| Rc::ptr_eq(&entry.identity, &self.identity))
        });
        if !same {
            return Err(self.messages.unavailable.into());
        }
        self.slots.remove(self.view);
        Ok(())
    }

    pub fn retire_superseded(&self, proof: &NativeBrowserSuperseded) -> Result<(), String> {
        if !proof.matches(&self.reservation, &self.owner) {
            return Err(self.messages.superseded_mismatch.into());
        }
        match self.identity.get() {
            EntryState::Consumed | EntryState::Replaced => Ok(()),
            _ => Err(self.messages.superseded_not_retired.into()),
        }
    }

    pub fn discard(&self) -> Result<(), String> {
        if self.identity.get() == EntryState::Consumed {
            return Ok(());
        }
        if self.identity.get() == EntryState::Removed {
            if !self.closed.get() {
                return Err(self.messages.removed_without_close.into());
            }
            if self
                .views
                .renderer_generation(self.view)
                .is_some_and(|actual| !actual.same_generation(&self.created))
            {
                return Err(self.messages.renderer_replaced.into());
            }
            if self.slots.map.contains(self.view) {
                return Err(self.messages.replaced.into());
            }
            if let Some(previous) = self.displaced.borrow_mut().take() {
                previous.identity.set(EntryState::Pending);
                self.slots.map.insert(self.view, previous);
            }
            self.identity.set(EntryState::Consumed);
            return Ok(());
        }
        if self.identity.get() == EntryState::Replaced {
            return Err(self.messages.replaced.into());
        }
        if self
            .views
            .renderer_generation(self.view)
            .is_some_and(|actual| !actual.same_generation(&self.created))
        {
            return Err(self.messages.renderer_replaced.into());
        }
        let matches = self.slots.map.with(self.view, |entry| {
            entry.is_some_and(|entry| Rc::ptr_eq(&entry.identity, &self.identity))
        });
        if !matches {
            return Err(self.messages.unavailable.into());
        }
        if let Some(previous) = self.displaced.borrow_mut().take() {
            previous.identity.set(EntryState::Pending);
            self.slots.map.insert(self.view, previous);
            self.identity.set(EntryState::Consumed);
        } else {
            self.slots.remove(self.view);
        }
        Ok(())
    }
}
