use std::rc::Rc;

use shell_contract::ViewId;
use shell_contract::ipc::NativeClosureReservation;
use shell_contract::runtime::{RendererGeneration, Services};
use shell_ipc_common::prepared_slot::{
    PreparedSlot, QueuedSlotMap, SlotMessages, SlotReceipt, ValidatedSlot,
};

use super::Docs;

const MESSAGES: SlotMessages = SlotMessages {
    reservation_mismatch: "The close reservation does not match the document view.",
    view_unavailable: "The document view is no longer available.",
    owner_changed: "The document open browser owner changed.",
    already_queued: "The document open was already queued.",
    pending_changed: "The pending document open changed.",
    not_queued: "The document open was not queued.",
    owner_unavailable: "The document open browser owner is unavailable.",
    close_mismatch: "The close receipt belongs to another document view.",
    not_closed: "The adopted document was not closed.",
    replaced: "The pending document open was replaced.",
    unavailable: "The pending document open is no longer available.",
    superseded_mismatch: "The pending open belongs to another browser owner.",
    superseded_not_retired: "The superseded pending open is not yet retired.",
    removed_without_close: "The pending document open was removed without an exact close receipt.",
    renderer_replaced: "The document renderer was replaced.",
};

pub(super) struct OpenQueue(QueuedSlotMap<String>);

impl OpenQueue {
    pub fn new(services: &Services) -> Self {
        Self(QueuedSlotMap::new(services))
    }
    pub fn get(&self, view: ViewId) -> Option<String> {
        self.0.get(view)
    }
    pub fn insert(&self, view: ViewId, path: String) -> Option<String> {
        self.0.insert(view, path)
    }
    pub fn remove(&self, view: ViewId) -> Option<String> {
        self.0.remove(view)
    }
}

pub type DocsPreparedOpen = PreparedSlot<String>;
pub type DocsOpenReceipt = SlotReceipt<String>;
pub type DocsValidatedOpen<'a> = ValidatedSlot<'a, String>;

pub(super) fn prepare(
    docs: &Rc<Docs>,
    view: ViewId,
    path: String,
    created: RendererGeneration,
    reservation: &NativeClosureReservation,
) -> Result<DocsPreparedOpen, String> {
    docs.window_opens.0.prepare(
        docs.services.views.clone(),
        view,
        path,
        created,
        reservation,
        MESSAGES,
    )
}
