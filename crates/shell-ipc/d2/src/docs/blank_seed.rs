use std::cell::Cell;
use std::rc::Rc;

use shell_contract::ViewId;
use shell_contract::ipc::{
    NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition, NativeClosureReceipt,
    NativeClosureReservation,
};
use shell_contract::runtime::{RendererGeneration, Services};
use shell_ipc_common::prepared_slot::{PreparedSlot, QueuedSlotMap, SlotMessages, SlotReceipt};

use super::Docs;

const MESSAGES: SlotMessages = SlotMessages {
    reservation_mismatch: "The close reservation does not match the document view.",
    view_unavailable: "The document view is no longer available.",
    owner_changed: "The blank seed browser owner changed.",
    already_queued: "The blank seed was already committed.",
    pending_changed: "The blank seed changed.",
    not_queued: "The blank seed was not committed.",
    owner_unavailable: "The blank seed browser owner is unavailable.",
    close_mismatch: "The close receipt belongs to another document view.",
    not_closed: "The adopted document was not closed.",
    replaced: "The blank seed was replaced.",
    unavailable: "The blank seed is no longer available.",
    superseded_mismatch: "The blank seed belongs to another browser owner.",
    superseded_not_retired: "The superseded blank seed is not yet retired.",
    removed_without_close: "The blank seed was removed without an exact close receipt.",
    renderer_replaced: "The document renderer was replaced.",
};

pub(super) struct BlankSeeds(QueuedSlotMap<RendererGeneration>);

impl BlankSeeds {
    pub fn new(services: &Services) -> Self {
        Self(QueuedSlotMap::new(services))
    }
    pub fn get(&self, view: ViewId) -> Option<RendererGeneration> {
        self.0.get(view)
    }
    pub fn remove(&self, view: ViewId) -> Option<RendererGeneration> {
        self.0.remove(view)
    }
}

pub struct DocsPreparedBlank(Option<PreparedSlot<RendererGeneration>>);

pub struct DocsBlankReceipt {
    inner: SlotReceipt<RendererGeneration>,
    rolled_back: Cell<bool>,
}

pub struct DocsValidatedBlank<'a> {
    slot: Option<PreparedSlot<RendererGeneration>>,
    back: &'a mut Option<PreparedSlot<RendererGeneration>>,
    transition: &'a NativeBrowserTransition<'a>,
    owner: NativeBrowserOwner,
}

impl Drop for DocsValidatedBlank<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            *self.back = Some(slot);
        }
    }
}

pub(super) fn prepare(
    docs: &Rc<Docs>,
    view: ViewId,
    generation: RendererGeneration,
    reservation: &NativeClosureReservation,
) -> Result<DocsPreparedBlank, String> {
    docs.owned_new_blank
        .0
        .prepare(
            docs.services.views.clone(),
            view,
            generation.clone(),
            generation,
            reservation,
            MESSAGES,
        )
        .map(|slot| DocsPreparedBlank(Some(slot)))
}

impl DocsPreparedBlank {
    pub fn validate_in_transition<'a>(
        &'a mut self,
        transition: &'a NativeBrowserTransition<'a>,
        owner: &NativeBrowserOwner,
    ) -> Result<DocsValidatedBlank<'a>, String> {
        let mut slot = self.0.take().ok_or(MESSAGES.already_queued)?;
        if let Err(error) = slot.validate_in_transition(transition, owner) {
            self.0 = Some(slot);
            return Err(error);
        }
        Ok(DocsValidatedBlank {
            slot: Some(slot),
            back: &mut self.0,
            transition,
            owner: owner.clone(),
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

    pub fn finish(mut self) -> Result<DocsBlankReceipt, String> {
        let slot = self.0.take().ok_or(MESSAGES.not_queued)?;
        Ok(DocsBlankReceipt {
            inner: slot.finish()?,
            rolled_back: Cell::new(false),
        })
    }
}

impl DocsValidatedBlank<'_> {
    pub fn commit(mut self) {
        let mut slot = self.slot.take().expect("validated blank seed");
        slot.commit_admitted(self.transition, &self.owner)
            .expect("validated blank seed");
        *self.back = Some(slot);
    }

    pub fn commit_with_receipt(mut self) -> DocsBlankReceipt {
        let mut slot = self.slot.take().expect("validated blank seed");
        slot.commit_admitted(self.transition, &self.owner)
            .expect("validated blank seed");
        DocsBlankReceipt {
            inner: slot.finish().expect("committed blank seed"),
            rolled_back: Cell::new(false),
        }
    }
}

impl DocsBlankReceipt {
    pub fn retire_closed(&self, receipt: &NativeClosureReceipt) -> Result<(), String> {
        self.inner.retire_closed(receipt)
    }

    pub fn retire_adopted(&self, receipt: &NativeClosureReceipt) -> Result<(), String> {
        self.inner.retire_adopted(receipt)
    }

    pub fn retire_superseded(&self, proof: &NativeBrowserSuperseded) -> Result<(), String> {
        let result = self.inner.retire_superseded(proof);
        if result.is_ok() && self.rolled_back.get() {
            return Err(MESSAGES.superseded_not_retired.into());
        }
        result
    }

    pub fn was_consumed(&self) -> bool {
        !self.rolled_back.get() && self.inner.was_consumed()
    }

    pub fn rollback(&self) -> Result<(), String> {
        if self.rolled_back.get() {
            return Ok(());
        }
        self.inner.discard()?;
        self.rolled_back.set(true);
        Ok(())
    }
}
