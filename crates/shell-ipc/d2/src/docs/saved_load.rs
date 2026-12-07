use std::cell::RefMut;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use main_core::docs::byte_handoff::{MediaPermit, MediaViewLease};
use main_core::docs::doc_format::{DocFormat, doc_format_of_path, is_odt_package};
use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::atomic_write::write_json_atomic_authorized;
use main_core::packages::electron_utils::recovery_labels::recovery_prompt_labels;
use main_core::packages::electron_utils::recovery_store::{
    RecoveryCopyInfo, RecoveryCopyState, RecoveryDeleteReason, RecoveryPinnedRead,
    RecoveryPinnedSnapshot, SavedRecoveryOpenResult,
};
use shell_contract::editors::{
    PreparedSavedDocument, SavedActorRegistration, SavedDocumentLoadOutcome, Then,
};
use shell_contract::hosts::{MessageBox, MessageBoxAnswer, OwnedEffectsHost};
use shell_contract::ipc::{
    CallContext, NativeBrowserOwner, NativeBrowserTransition, NativeRequestOwner,
    NativeSavedDocument, NativeSavedTarget, Responder,
};
use shell_contract::runtime::{CancelSubscription, CancelToken};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use super::Docs;
use super::passwords::{OpenKind, docx_open_kind};
use crate::kit;
use crate::owned_authority::{lock_unpoisoned, node_error, owned_effects};

const NO_EFFECTS: &str = "Native saved document effects are unavailable";

fn saved_effects(docs: &Docs) -> Result<OwnedEffectsHost, String> {
    owned_effects(&docs.services, NO_EFFECTS)
}

fn target_path_str(target: &NativeSavedTarget) -> Result<&str, String> {
    target
        .path()
        .path()
        .to_str()
        .ok_or_else(|| "The saved document path is not valid Unicode".into())
}

fn slot_for_mut<'a>(
    loads: &'a mut HashMap<ViewId, SavedLoad>,
    target: &NativeSavedTarget,
) -> Option<&'a mut SavedLoad> {
    loads
        .get_mut(&target.view())
        .filter(|slot| slot.target.same_target(target))
}

fn subscribe_fail(
    docs: &Rc<Docs>,
    target: &NativeSavedTarget,
    staged: Option<Arc<Mutex<Option<MediaPermit>>>>,
    control: CancelToken,
    reason: &'static str,
) -> CancelSubscription {
    let weak = Rc::downgrade(docs);
    let captured = target.clone();
    let notify = kit::back_on_core(&docs.services, move |()| {
        if let Some(docs) = weak.upgrade() {
            fail(&docs, &captured, reason);
        }
    });
    control.on_cancel(move || {
        if let Some(permit) = staged
            .as_ref()
            .and_then(|s| lock_unpoisoned(s).as_ref().cloned())
        {
            permit.revoke();
        }
        notify(());
    })
}

fn admit_same_origin(
    effects: &OwnedEffectsHost,
    document: &NativeSavedDocument,
    actual: &NativeRequestOwner,
    request_cancel: &CancelToken,
    action: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let target = document.target();
    let extra: Vec<_> = target.additional().iter().collect();
    effects.with_native_saved_document_same_origin(
        document,
        actual,
        request_cancel,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| action(),
    )
}

pub(super) struct DecodedSaved {
    pub format: DocFormat,
    pub bytes: Arc<Vec<u8>>,
    pub hash: String,
    pub password: Option<String>,
    pub encrypted: bool,
}

pub(super) fn decode_saved(
    document: &NativeSavedDocument,
    engine: &dyn super::hosts::DocsEngine,
    shell: &dyn super::hosts::DocsShell,
    permit: MediaPermit,
    cancel: CancelToken,
) -> Result<DecodedSaved, String> {
    let target = document.target();
    let path = target_path_str(target)?;
    let format = doc_format_of_path(path).ok_or("The saved document format is unavailable")?;
    let input = target.input();
    let bytes = input.bytes();
    if bytes.len() as u64 > super::MAX_OPEN_BYTES {
        return Err("The saved document exceeds the open size limit".into());
    }
    if cancel.is_cancelled() {
        return Err("The saved document operation was cancelled".into());
    }
    let kind = if format == DocFormat::Docx {
        docx_open_kind(bytes)
    } else {
        OpenKind::Plain
    };
    let (bytes, hash, password, encrypted) = match kind {
        OpenKind::Damaged => return Err("The saved document is damaged".into()),
        OpenKind::Encrypted => {
            let hash = super::sha256_hex(bytes);
            let title = target
                .path()
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("The saved document name is not valid Unicode")?
                .to_owned();
            let (plain, password) = shell
                .unlock_saved_document(document.clone(), title)?
                .ok_or("The saved document password request was cancelled")?;
            (plain, hash, Some(password), true)
        }
        OpenKind::Plain if format == DocFormat::Docx => {
            match engine.open_lazy_saved(path, input.clone(), permit, cancel.clone())? {
                Some(opened) => (opened.bytes, opened.hash, None, false),
                None => (bytes.to_vec(), super::sha256_hex(bytes), None, false),
            }
        }
        OpenKind::Plain => (bytes.to_vec(), super::sha256_hex(bytes), None, false),
    };
    if cancel.is_cancelled() {
        return Err("The saved document operation was cancelled".into());
    }
    Ok(DecodedSaved {
        format,
        bytes: Arc::new(bytes),
        hash,
        password,
        encrypted,
    })
}

pub(super) struct SavedContent {
    pub bytes: Vec<u8>,
    pub recovered: bool,
    pub recovery_failed: bool,
    pub recovery: Option<(Arc<RecoveryPinnedSnapshot>, Box<RecoveryCopyInfo>)>,
}

/// Runs on a worker after the saved-document admission. The recovery snapshot
/// remains alive with the result; lazy media always refers to the original
/// committed archive, including its decrypted bytes for an encrypted file.
pub(super) fn prepare_content(
    document: &NativeSavedDocument,
    decoded: &DecodedSaved,
    recovery: SavedRecoveryOpenResult,
    engine: &dyn super::hosts::DocsEngine,
    permit: MediaPermit,
    cancel: CancelToken,
) -> Result<SavedContent, String> {
    if cancel.is_cancelled() {
        return Err("The saved document operation was cancelled".into());
    }
    let (mut bytes, recovery) = match recovery {
        SavedRecoveryOpenResult::Original => (decoded.bytes.as_ref().clone(), None),
        SavedRecoveryOpenResult::Restore { snapshot, copy } => {
            (snapshot.bytes.clone(), Some((snapshot, copy)))
        }
    };
    let mut recovered = recovery.is_some();
    let mut recovery_failed = false;
    if recovered && decoded.encrypted && docx_open_kind(&bytes) != OpenKind::Plain {
        match decoded
            .password
            .as_deref()
            .and_then(|password| engine.decrypt_docx(&bytes, password).ok())
        {
            Some(plain) => bytes = plain,
            None => {
                recovered = false;
                recovery_failed = true;
                bytes = decoded.bytes.as_ref().clone();
            }
        }
    }
    if recovered && decoded.format == DocFormat::Odt && !is_odt_package(&bytes) {
        recovered = false;
        recovery_failed = true;
        bytes = decoded.bytes.as_ref().clone();
    }
    if recovered && decoded.format == DocFormat::Docx {
        let path = target_path_str(document.target())?;
        if decoded.encrypted {
            engine.adopt_lazy_decrypted(
                &bytes,
                path,
                decoded.bytes.clone(),
                permit,
                cancel.clone(),
            )?;
        } else {
            engine.adopt_lazy_saved(
                &bytes,
                path,
                document.target().input().clone(),
                permit,
                cancel.clone(),
            )?;
        }
    }
    if cancel.is_cancelled() {
        return Err("The saved document operation was cancelled".into());
    }
    Ok(SavedContent {
        bytes,
        recovered,
        recovery_failed,
        recovery,
    })
}

type PreparedSavedLoad = Result<(DecodedSaved, SavedContent, String, Option<(f64, f64)>), String>;

pub(super) struct SavedLoad {
    pub(super) target: NativeSavedTarget,
    pub(super) document: Option<NativeSavedDocument>,
    pub(super) waiter: Option<(CallContext, Responder)>,
    pub(super) done: Option<Then<SavedDocumentLoadOutcome>>,
    pub(super) token: String,
    pub(super) started: bool,
    pub(super) applying: bool,
    pub(super) recovered: bool,
    pub(super) recovery: Option<Arc<RecoveryPinnedSnapshot>>,
    pub(super) staged: Arc<Mutex<Option<MediaPermit>>>,
    pub(super) failure: Option<String>,
    pub(super) owner_loss: Option<CancelSubscription>,
    pub(super) callbacks: HashMap<u64, Arc<dyn SavedWake>>,
    pub(super) _losses: Vec<CancelSubscription>,
}

impl Drop for SavedLoad {
    fn drop(&mut self) {
        for callback in self.callbacks.values() {
            callback.cancel();
        }
    }
}

pub(super) trait SavedWake: Send + Sync {
    fn wake(&self);
    fn cancel(&self);
}

struct SavedCallback<T> {
    value: Mutex<Option<T>>,
    replay: Mutex<Option<kit::CoreReplay>>,
}

impl<T: Send> SavedWake for SavedCallback<T> {
    fn wake(&self) {
        if lock_unpoisoned(&self.value).is_none() {
            return;
        }
        if let Some(replay) = lock_unpoisoned(&self.replay).clone() {
            replay.post(Box::new(|_| {}));
        }
    }
    fn cancel(&self) {
        if let Some(replay) = lock_unpoisoned(&self.replay).as_ref() {
            replay.cancel();
        }
    }
}

pub(super) fn worker_callback<T: Send + 'static>(
    docs: &Rc<Docs>,
    target: &NativeSavedTarget,
    then: impl FnOnce(T) + 'static,
) -> Result<Box<dyn FnOnce(T) + Send>, String> {
    let id = kit::unique();
    let callback = Arc::new(SavedCallback {
        value: Mutex::new(None),
        replay: Mutex::new(None),
    });
    let captured = callback.clone();
    let weak = Rc::downgrade(docs);
    let target_copy = target.clone();
    let replay = kit::replay_on_core(&docs.services, move || {
        let value = lock_unpoisoned(&captured.value).take();
        let Some(docs) = weak.upgrade() else {
            return;
        };
        let active = {
            let mut loads = docs.saved_loads.borrow_mut();
            match slot_for_mut(&mut loads, &target_copy) {
                Some(slot) => {
                    slot.callbacks.remove(&id);
                    slot.failure.is_none()
                }
                None => false,
            }
        };
        if active && let Some(value) = value {
            then(value);
        }
    });
    *lock_unpoisoned(&callback.replay) = Some(replay);
    let inserted = {
        let mut loads = docs.saved_loads.borrow_mut();
        match slot_for_mut(&mut loads, target).filter(|slot| slot.failure.is_none()) {
            Some(slot) => {
                slot.callbacks.insert(id, callback.clone());
                true
            }
            None => false,
        }
    };
    if !inserted {
        callback.cancel();
        return Err("The saved document barrier was released".into());
    }
    Ok(Box::new(move |value| {
        *lock_unpoisoned(&callback.value) = Some(value);
        callback.wake();
    }))
}

pub(super) fn wake_target(docs: &Docs, target: &NativeSavedTarget) {
    let callbacks: Vec<_> = docs
        .saved_loads
        .borrow()
        .get(&target.view())
        .filter(|slot| slot.target.same_target(target))
        .map(|slot| slot.callbacks.values().cloned().collect())
        .unwrap_or_default();
    for callback in callbacks {
        callback.wake();
    }
}

struct Prepared {
    docs: Rc<Docs>,
    slot: Option<SavedLoad>,
    registration: Option<super::prepared_registration::DocsPreparedRegistration>,
    receipt: Rc<dyn SavedActorRegistration>,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if self.slot.is_some() {
            self.docs
                .saved_reservations
                .set(self.docs.saved_reservations.get() - 1);
        }
    }
}

impl PreparedSavedDocument for Prepared {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let slot = self
            .slot
            .take()
            .ok_or_else(|| kit::error("The saved document barrier was already consumed"))?;
        let target = &slot.target;
        if !transition.matches(target.reservation()) || !transition.matches_owner(target.browser())
        {
            self.slot = Some(slot);
            return Err(kit::error("The saved document belongs to another browser"));
        }
        let mut loads = self.docs.saved_loads.borrow_mut();
        if loads.contains_key(&target.view()) || self.docs.saved_reservations.get() == 0 {
            self.slot = Some(slot);
            return Err(kit::error(
                "A saved document is already pending for this view",
            ));
        }
        let Some(registration) = self.registration.as_mut() else {
            self.slot = Some(slot);
            return Err(kit::error("The saved document registration was released"));
        };
        if let Err(error) = registration.with_saved_validated(transition, next) {
            self.slot = Some(slot);
            return Err(error);
        }
        let view = slot.target.view();
        self.docs
            .saved_reservations
            .set(self.docs.saved_reservations.get() - 1);
        loads.insert(view, slot);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Rc<dyn SavedActorRegistration> {
        self.receipt.clone()
    }
}

pub(super) fn prepare(
    docs: &Rc<Docs>,
    target: NativeSavedTarget,
    registration: super::prepared_registration::DocsPreparedRegistration,
) -> Result<Box<dyn PreparedSavedDocument>, IpcError> {
    if target.surface() != Surface::Docs {
        return Err(kit::error("The saved target is not a Word document"));
    }
    target_path_str(&target).map_err(kit::error)?;
    let receipt = registration.saved_receipt().map_err(kit::error)?;
    let mut controls = vec![
        target.cancel().clone(),
        target.pending().clone(),
        target.created().loss_token(),
    ];
    controls.extend(target.output().loss_tokens().map_err(kit::error)?);
    controls.extend(target.additional().iter().cloned());
    for owner in target.participants() {
        controls.push(
            owner
                .loss_token()
                .ok_or_else(|| kit::error("A saved document owner is unavailable"))?,
        );
    }
    let staged: Arc<Mutex<Option<MediaPermit>>> = Default::default();
    let losses = controls
        .into_iter()
        .map(|control| {
            subscribe_fail(
                docs,
                &target,
                Some(staged.clone()),
                control,
                "The saved document operation was released",
            )
        })
        .collect();
    let slot = SavedLoad {
        target,
        document: None,
        waiter: None,
        done: None,
        token: docs.shell.random_uuid(),
        started: false,
        applying: false,
        recovered: false,
        recovery: None,
        staged,
        failure: None,
        owner_loss: None,
        callbacks: HashMap::new(),
        _losses: losses,
    };
    let count = docs
        .saved_reservations
        .get()
        .checked_add(1)
        .ok_or_else(|| kit::error("The saved document barrier capacity is exhausted"))?;
    docs.saved_loads
        .borrow_mut()
        .try_reserve(count)
        .map_err(|_| kit::error("The saved document barrier could not be allocated"))?;
    docs.saved_reservations.set(count);
    Ok(Box::new(Prepared {
        docs: docs.clone(),
        slot: Some(slot),
        registration: Some(registration),
        receipt,
    }))
}

pub(super) struct SavedLoadDisposal(SavedLoad);

impl SavedLoadDisposal {
    pub(super) fn fail(mut self, reason: &str) {
        if let Some((_, waiter)) = self.0.waiter.take() {
            waiter.reply(Err(kit::error(reason)));
        }
        if let Some(done) = self.0.done.take() {
            done(Err(kit::error(reason)));
        }
    }
}

pub(super) struct PreparedSavedDisposal<'a> {
    loads: RefMut<'a, HashMap<ViewId, SavedLoad>>,
    view: ViewId,
}

impl PreparedSavedDisposal<'_> {
    pub(super) fn commit(mut self) -> Option<SavedLoadDisposal> {
        self.loads.remove(&self.view).map(SavedLoadDisposal)
    }
}

pub(super) fn prepare_disposal<'a>(
    docs: &'a Docs,
    view: ViewId,
    owner: &NativeBrowserOwner,
) -> Result<PreparedSavedDisposal<'a>, String> {
    let loads = docs
        .saved_loads
        .try_borrow_mut()
        .map_err(|_| "The saved document barrier is busy")?;
    if loads
        .get(&view)
        .is_some_and(|slot| !slot.target.browser().same_owner(owner))
    {
        return Err("The saved document barrier belongs to another browser".into());
    }
    Ok(PreparedSavedDisposal { loads, view })
}

pub(super) fn queue_document(
    docs: &Rc<Docs>,
    document: NativeSavedDocument,
    done: Then<SavedDocumentLoadOutcome>,
) -> Result<bool, IpcError> {
    let target = document.target().clone();
    let fail_now = |done: Then<SavedDocumentLoadOutcome>, msg: &str| {
        let error = kit::error(msg);
        done(Err(error.clone()));
        Err(error)
    };
    let Ok(effects) = saved_effects(docs) else {
        return fail_now(done, NO_EFFECTS);
    };
    let Some(loss) = document.owner().loss_token() else {
        return fail_now(done, "The saved document owner lifetime is unavailable");
    };
    let Some(staged) = docs
        .saved_loads
        .borrow()
        .get(&target.view())
        .filter(|slot| slot.target.same_target(&target))
        .map(|slot| slot.staged.clone())
    else {
        return fail_now(done, "The saved document barrier was released");
    };
    let mut loss = Some(subscribe_fail(
        docs,
        &target,
        Some(staged),
        loss,
        "The saved document owner was released",
    ));
    let mut done = Some(done);
    let mut ready = false;
    let extra: Vec<_> = target.additional().iter().collect();
    let admitted = effects.with_native_saved_document_input(
        &document,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| {
            let mut loads = docs.saved_loads.borrow_mut();
            let slot = slot_for_mut(&mut loads, &target)
                .ok_or("The saved document barrier was released")?;
            if slot.failure.is_some() || slot.document.is_some() || slot.done.is_some() {
                return Err("The saved document barrier cannot register another load".into());
            }
            let subscription = loss
                .take()
                .ok_or("The saved document owner subscription was consumed")?;
            let completion = done
                .take()
                .ok_or("The saved document completion was consumed")?;
            slot.owner_loss = Some(subscription);
            slot.document = Some(document.clone());
            slot.done = Some(completion);
            ready = slot.waiter.is_some();
            Ok(())
        },
    );
    if let Err(error) = admitted {
        if let Some(done) = done {
            done(Err(kit::error(error.clone())));
        }
        return Err(kit::error(error));
    }
    Ok(ready)
}

pub(super) fn queue_consumer(
    docs: &Rc<Docs>,
    cx: &CallContext,
    responder: Responder,
) -> Result<bool, Responder> {
    let Some((target, staged)) = docs
        .saved_loads
        .borrow()
        .get(&cx.sender.view)
        .map(|slot| (slot.target.clone(), slot.staged.clone()))
    else {
        return Err(responder);
    };
    if cx.sender.surface != Surface::Docs
        || !cx
            .native
            .as_ref()
            .and_then(|native| native.renderer())
            .is_some_and(|renderer| renderer.same_generation(target.created()))
    {
        responder.reply(Err(kit::error(
            "The saved document request belongs to another renderer",
        )));
        return Ok(false);
    }
    let Ok(effects) = saved_effects(docs) else {
        responder.reply(Err(kit::error(NO_EFFECTS)));
        return Ok(false);
    };
    let mut loss = Some(subscribe_fail(
        docs,
        &target,
        Some(staged),
        cx.cancel.clone(),
        "The saved document request was released",
    ));
    let mut reply = Some(responder);
    let mut ready = false;
    let mut extra: Vec<_> = target.additional().iter().collect();
    extra.push(&cx.cancel);
    let admitted = effects.with_native_saved_target_seed(
        &target,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| {
            let mut loads = docs.saved_loads.borrow_mut();
            let slot = slot_for_mut(&mut loads, &target)
                .ok_or("The saved document barrier was released")?;
            if slot.failure.is_some() || slot.waiter.is_some() || slot.applying {
                return Err("The saved document request cannot be consumed".into());
            }
            let subscription = loss
                .take()
                .ok_or("The saved document request subscription was consumed")?;
            let responder = reply
                .take()
                .ok_or("The saved document response was consumed")?;
            slot._losses.push(subscription);
            slot.waiter = Some((cx.clone(), responder));
            ready = slot.document.is_some();
            Ok(())
        },
    );
    if let Err(error) = admitted {
        if let Some(reply) = reply {
            reply.reply(Err(kit::error(error)));
        }
        return Ok(false);
    }
    Ok(ready)
}

struct Loading {
    document: NativeSavedDocument,
    actual: NativeRequestOwner,
    original: NativeRequestOwner,
    request_cancel: CancelToken,
    lease: MediaViewLease,
    old: MediaPermit,
    permit: MediaPermit,
}

impl Loading {
    fn admit(&self, docs: &Docs) -> Result<(), String> {
        let effects = saved_effects(docs)?;
        admit_same_origin(
            &effects,
            &self.document,
            &self.actual,
            &self.request_cancel,
            &mut || Ok(()),
        )
    }

    fn abort(&self, docs: &Docs, error: &str) {
        docs.abort_media_document(self.document.target().view(), &self.permit);
        fail(docs, self.document.target(), error);
    }
}

/// Spawn a worker step that delivers its `Result<T, String>` back through
/// `worker_callback`, re-checking `loading.admit` before running `then`.
fn spawn_admitted_worker<T: Send + 'static>(
    docs: &Rc<Docs>,
    loading: Loading,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    then: impl FnOnce(&Rc<Docs>, Loading, T) + 'static,
) -> Result<(), String> {
    let target = loading.document.target().clone();
    let continued = docs.clone();
    let deliver = worker_callback(docs, &target, move |result: Result<T, String>| {
        let value = match result {
            Ok(value) => value,
            Err(error) => return loading.abort(&continued, &error),
        };
        if let Err(error) = loading.admit(&continued) {
            return loading.abort(&continued, &error);
        }
        then(&continued, loading, value);
    })?;
    docs.services.workers.spawn(Box::new(move || {
        deliver(work());
    }));
    Ok(())
}

/// Admit the exact initial request and stage the successor before worker IO.
fn stage_load(docs: &Rc<Docs>, view: ViewId) -> Result<Loading, String> {
    let (document, cx) = {
        let loads = docs.saved_loads.borrow();
        let slot = loads
            .get(&view)
            .ok_or("The saved document barrier was released")?;
        let document = slot
            .document
            .clone()
            .ok_or("The saved document is unavailable")?;
        let cx = slot
            .waiter
            .as_ref()
            .map(|(cx, _)| cx.clone())
            .ok_or("The saved document request is unavailable")?;
        (document, cx)
    };
    let actual = NativeRequestOwner {
        view,
        context: cx
            .native
            .clone()
            .ok_or("The saved document request has no native owner")?,
    };
    let original = docs
        .checked_document_owner(view, actual.clone())
        .map_err(|error| error.message)?;
    let effects = saved_effects(docs)?;
    let target = document.target();
    admit_same_origin(&effects, &document, &actual, &cx.cancel, &mut || {
        let mut loads = docs.saved_loads.borrow_mut();
        let slot =
            slot_for_mut(&mut loads, target).ok_or("The saved document barrier was released")?;
        if slot.started || slot.failure.is_some() || slot.waiter.is_none() {
            return Err("The saved document load already started".into());
        }
        slot.started = true;
        Ok(())
    })?;
    let lease = docs
        .media_views
        .borrow()
        .get(&view)
        .map(|slot| slot.lease.clone())
        .ok_or("The document media view is not registered")?;
    let old = lease
        .current()
        .ok_or("The document media session is closed")?;
    let candidate = lease.prepare_document()?;
    let prior = lease.pending();
    let stage = super::media_transition::DocsMediaStageAdapter {
        lease: lease.clone(),
        old: old.clone(),
        prior: prior.clone(),
        candidate: candidate.clone(),
    };
    let extra: Vec<_> = target.additional().iter().collect();
    if let Err(error) = effects.stage_saved_docs_media(
        &document,
        &actual,
        &cx.cancel,
        &original,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &stage,
    ) {
        candidate.permit().revoke();
        return Err(error);
    }
    let permit = candidate.permit().clone();
    let stored = admit_same_origin(&effects, &document, &actual, &cx.cancel, &mut || {
        let mut loads = docs.saved_loads.borrow_mut();
        let slot = slot_for_mut(&mut loads, target)
            .filter(|slot| slot.failure.is_none())
            .ok_or("The saved document barrier was released")?;
        *slot
            .staged
            .lock()
            .map_err(|_| "The saved document stage is unavailable")? = Some(permit.clone());
        Ok(())
    });
    if let Err(error) = stored {
        lease.abort_document(&permit);
        permit.revoke();
        return Err(error);
    }
    if let Some(prior) = prior {
        let _ = docs.engine.forget_lazy_media_owner(prior);
    }
    Ok(Loading {
        document,
        actual,
        original,
        request_cancel: cx.cancel,
        lease,
        old,
        permit,
    })
}

/// Publish only the staged permit and the exact retained document. Recovery
/// state changes, if needed, have already completed before this continuation.
fn publish_content(
    docs: &Rc<Docs>,
    loading: Loading,
    decoded: DecodedSaved,
    content: SavedContent,
    data_url: String,
    disk: Option<(f64, f64)>,
) -> Result<(), String> {
    let target = loading.document.target().clone();
    let view = target.view();
    let path = target_path_str(&target)?.to_owned();
    let effects = saved_effects(docs)?;
    let extra: Vec<_> = target.additional().iter().collect();
    let transition = super::media_transition::DocsMediaTransitionAdapter {
        lease: loading.lease.clone(),
        old: loading.old.clone(),
        successor: loading.permit.clone(),
    };
    let candidate = super::disposal::candidate(docs, view)?;
    let mut retain = |owner: &NativeRequestOwner,
                      commit: &mut dyn FnMut() -> Result<(), String>| {
        super::disposal::retain_successor(
            candidate.as_ref(),
            &loading.lease,
            &loading.old,
            &loading.permit,
            owner,
            commit,
        )
    };
    let mut before_notify = |document: &NativeSavedDocument, _actual: &NativeRequestOwner| {
        let loss = document
            .owner()
            .loss_token()
            .ok_or("The successor document owner lifetime is unavailable")?;
        let subscription = subscribe_fail(
            docs,
            &target,
            None,
            loss,
            "The saved document owner was released",
        );
        let mut loads = docs.saved_loads.borrow_mut();
        let slot = slot_for_mut(&mut loads, &target)
            .filter(|slot| slot.failure.is_none())
            .ok_or("The saved document barrier was released")?;
        slot.document = Some(document.clone());
        slot.owner_loss = Some(subscription);
        slot.staged
            .lock()
            .map_err(|_| "The saved document stage is unavailable")?
            .take();
        Ok(())
    };
    let (successor, actual) = effects.transition_saved_docs_media(
        &loading.document,
        &loading.actual,
        &loading.request_cancel,
        &loading.original,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &transition,
        &mut retain,
        &mut before_notify,
    )?;
    #[cfg(any(test, feature = "probe"))]
    docs.retain_synthetic_successor(view, &actual);
    let _ = docs.engine.forget_lazy_media_owner(loading.old);
    let token = docs
        .saved_loads
        .borrow()
        .get(&view)
        .filter(|slot| slot.target.same_target(&target))
        .map(|slot| slot.token.clone())
        .ok_or("The saved document barrier was released")?;
    let response = super::Obj::new()
        .set("path", path.clone())
        .set("name", super::hosts::basename(&path))
        .set("dataUrl", data_url)
        .set("hash", decoded.hash.clone())
        .set("encrypted", decoded.encrypted)
        .set(
            "recovered",
            if content.recovered {
                IpcValue::Bool(true)
            } else {
                IpcValue::Undefined
            },
        )
        .set("recoveryReceipt", token)
        .done();
    let mut waiter = None;
    let mut recovery = content.recovery.map(|(snapshot, _)| snapshot);
    admit_same_origin(
        &effects,
        &successor,
        &actual,
        &loading.request_cancel,
        &mut || {
            let mut loads = docs.saved_loads.borrow_mut();
            let slot = slot_for_mut(&mut loads, &target)
                .filter(|slot| slot.failure.is_none())
                .ok_or("The saved document barrier was released")?;
            if !slot.started || slot.applying || slot.waiter.is_none() {
                return Err("The saved document result cannot be published".into());
            }
            docs.allow_doc_write(view, &path);
            docs.remember_open_doc(view, &path);
            docs.remember_disk(view, &path, decoded.hash.clone(), disk);
            let mut passwords = docs.passwords.borrow_mut();
            passwords.remember(view, &path, decoded.password.as_deref());
            passwords.mark_encrypted(view, &path, decoded.encrypted);
            slot.recovered = content.recovered;
            slot.recovery = if content.recovered {
                recovery.take()
            } else {
                None
            };
            slot.applying = true;
            waiter = slot.waiter.take();
            Ok(())
        },
    )?;
    let (_, responder) = waiter.ok_or("The saved document response was not admitted")?;
    responder.reply(Ok(response));
    Ok(())
}

pub(super) fn settle(
    docs: &Docs,
    cx: &CallContext,
    token: &str,
    result: Result<(), String>,
) -> Result<bool, String> {
    let view = cx.sender.view;
    let document = match docs.saved_loads.borrow().get(&view) {
        None => return Ok(false),
        Some(slot) => {
            if slot.token != token || !slot.applying || slot.failure.is_some() {
                return Err("The saved document receipt is invalid".into());
            }
            slot.document
                .clone()
                .ok_or("The saved document owner is unavailable")?
        }
    };
    if cx.sender.surface != Surface::Docs {
        return Err("The saved document receipt belongs to another surface".into());
    }
    let actual = NativeRequestOwner {
        view,
        context: cx
            .native
            .clone()
            .ok_or("The saved document receipt has no native owner")?,
    };
    let target = document.target();
    let effects = saved_effects(docs)?;
    let mut completed = None;
    admit_same_origin(&effects, &document, &actual, &cx.cancel, &mut || {
        let mut loads = docs.saved_loads.borrow_mut();
        let slot = loads
            .get(&view)
            .ok_or("The saved document barrier was released")?;
        if !slot.target.same_target(target)
            || slot.token != token
            || !slot.applying
            || slot.failure.is_some()
        {
            return Err("The saved document receipt was replaced".into());
        }
        completed = loads.remove(&view);
        Ok(())
    })?;
    let mut slot = completed.ok_or("The saved document receipt was not committed")?;
    if let Some(done) = slot.done.take() {
        done(
            result
                .map(|()| {
                    if slot.recovered {
                        SavedDocumentLoadOutcome::RecoveryApplied
                    } else {
                        SavedDocumentLoadOutcome::Applied
                    }
                })
                .map_err(kit::error),
        );
    }
    Ok(true)
}

fn fail(docs: &Docs, target: &NativeSavedTarget, reason: &str) {
    let (waiter, done, callbacks, staged) = {
        let mut loads = docs.saved_loads.borrow_mut();
        let Some(slot) = slot_for_mut(&mut loads, target) else {
            return;
        };
        if slot.failure.is_some() {
            return;
        }
        slot.failure = Some(reason.to_owned());
        (
            slot.waiter.take(),
            slot.done.take(),
            std::mem::take(&mut slot.callbacks),
            lock_unpoisoned(&slot.staged).take(),
        )
    };
    for callback in callbacks.values() {
        callback.cancel();
    }
    if let Some(permit) = staged {
        docs.abort_media_document(target.view(), &permit);
    }
    if let Some((_, waiter)) = waiter {
        waiter.reply(Err(kit::error(reason)));
    }
    if let Some(done) = done {
        done(Err(kit::error(reason)));
    }
}

/// Runs the load once the retained document and the renderer's request are
/// both in: stage the media successor, decode off the core, then publish.
pub(super) fn start(docs: &Rc<Docs>, view: ViewId) {
    let Some(target) = docs
        .saved_loads
        .borrow()
        .get(&view)
        .map(|slot| slot.target.clone())
    else {
        return;
    };
    let loading = match stage_load(docs, view) {
        Ok(loading) => loading,
        Err(error) => return fail(docs, &target, &error),
    };
    let document = loading.document.clone();
    let engine = docs.engine.clone();
    let shell = docs.shell.clone();
    let permit = loading.permit.clone();
    let cancel = loading.request_cancel.clone();
    if let Err(error) = spawn_admitted_worker(
        docs,
        loading,
        move || decode_saved(&document, engine.as_ref(), shell.as_ref(), permit, cancel),
        resolve_recovery,
    ) {
        fail(docs, &target, &error);
    }
}

pub(super) type Admit = Arc<dyn Fn(&mut dyn FnMut()) -> Result<(), NodeError> + Send + Sync>;
type CopySnapshot = (Arc<RecoveryPinnedSnapshot>, Box<RecoveryCopyInfo>);

/// What the recovery store holds for the saved path, read without mutation.
enum RecoveryPlan {
    Original,
    Restore(CopySnapshot),
    Ask(CopySnapshot),
}

/// Worker-side file effects of this load run under the saved document's own
/// admission, never a free-standing write.
fn saved_admit(docs: &Docs, loading: &Loading) -> Result<Admit, String> {
    let effects = saved_effects(docs)?;
    let document = loading.document.clone();
    let actual = loading.actual.clone();
    let cancel = loading.request_cancel.clone();
    Ok(Arc::new(move |effect| {
        admit_same_origin(&effects, &document, &actual, &cancel, &mut || {
            effect();
            Ok(())
        })
        .map_err(node_error)
    }))
}

fn plan_recovery(root: &str, path: &str) -> RecoveryPlan {
    let identity = super::recovery::file_identity(path);
    let Some(snapshot) = RecoveryPinnedRead::open_saved(root, &identity)
        .ok()
        .and_then(|pinned| pinned.read().ok())
    else {
        return RecoveryPlan::Original;
    };
    let mtime = super::stat(path).ok().map(|(mtime, _)| mtime);
    let Some(copy) = snapshot.copy_info(mtime) else {
        return RecoveryPlan::Original;
    };
    let chosen = copy.state == RecoveryCopyState::RestoreChosen;
    let held = (Arc::new(snapshot), Box::new(copy));
    if chosen {
        RecoveryPlan::Restore(held)
    } else {
        RecoveryPlan::Ask(held)
    }
}

/// The copy's metadata says what became of it: `Undecided` once it is loaded
/// into this document, `Later` when it could not be used (`restoreFailed`),
/// so it waits for the next open instead of judging every quit abnormal.
pub(super) fn write_copy_state(
    snapshot: &RecoveryPinnedSnapshot,
    state: RecoveryCopyState,
    admit: &Admit,
) -> Result<(), String> {
    let Some(plan) = snapshot.prepare_copy_state(state) else {
        return Ok(());
    };
    let mut denied = None;
    plan.write_via(&mut |path, value| {
        let result = write_json_atomic_authorized(path, value, &mut |effect| {
            admit(effect).inspect_err(|error| denied = Some(error.message.clone()))
        });
        if denied.is_some() {
            result.map(|()| true)
        } else {
            Ok(result.is_ok())
        }
    })
    .map_err(|error| error.message)
    .map(|_| ())
}

/// `docsRecovery.resolveOpen` for a committed output: a recovery copy of the
/// path is offered before the content loads, as the TypeScript open did.
fn resolve_recovery(docs: &Rc<Docs>, loading: Loading, decoded: DecodedSaved) {
    let target = loading.document.target().clone();
    let path = match target_path_str(&target) {
        Ok(path) => path.to_owned(),
        Err(error) => return loading.abort(docs, &error),
    };
    if docs.shell.is_headless() {
        return prepare_on_worker(docs, loading, decoded, SavedRecoveryOpenResult::Original);
    }
    let admit = match saved_admit(docs, &loading) {
        Ok(admit) => admit,
        Err(error) => return loading.abort(docs, &error),
    };
    let root = docs.user_data(&[]);
    let worker_admit = admit.clone();
    let shared = docs.recovery_shared.clone();
    let shell = docs.shell.clone();
    let worker_path = path.clone();
    if let Err(error) = spawn_admitted_worker(
        docs,
        loading,
        move || {
            let identity = super::recovery::file_identity(&worker_path);
            let mut cleared = Ok(());
            // the file is being opened: what it shows from now on was not
            // thrown away by an earlier "Don't Save"
            worker_admit(&mut || {
                cleared = super::recovery::with_store(&shared, &root, &shell, |store| {
                    store
                        .clear_discarded(&identity)
                        .map_err(|error| error.message)
                });
            })
            .map_err(|error| error.message)?;
            cleared?;
            let plan = plan_recovery(&root, &worker_path);
            if let RecoveryPlan::Restore((snapshot, _)) = &plan {
                write_copy_state(snapshot, RecoveryCopyState::Undecided, &worker_admit)?;
            }
            Ok(plan)
        },
        move |docs, loading, plan| match plan {
            RecoveryPlan::Original => {
                prepare_on_worker(docs, loading, decoded, SavedRecoveryOpenResult::Original)
            }
            RecoveryPlan::Restore((snapshot, copy)) => prepare_on_worker(
                docs,
                loading,
                decoded,
                SavedRecoveryOpenResult::Restore { snapshot, copy },
            ),
            RecoveryPlan::Ask(held) => ask_recovery(docs, loading, decoded, path, held, admit),
        },
    ) {
        fail(docs, &target, &error);
    }
}

/// The named per-file prompt: Esc or close restores, and a file newer than
/// the copy is said, never silently dropped.
fn ask_recovery(
    docs: &Rc<Docs>,
    loading: Loading,
    decoded: DecodedSaved,
    path: String,
    held: CopySnapshot,
    admit: Admit,
) {
    let target = loading.document.target().clone();
    let labels = recovery_prompt_labels(docs.lang().as_str(), &super::hosts::basename(&path));
    let detail = if held.1.file_changed_after_copy {
        format!("{}\n\n{}", labels.detail, labels.file_changed)
    } else {
        labels.detail
    };
    let options = MessageBox {
        kind: Some("question".into()),
        message: labels.message,
        detail: Some(detail),
        buttons: vec![labels.restore, labels.discard],
        default_id: Some(0),
        cancel_id: Some(0),
        ..Default::default()
    };
    let actual = loading.actual.clone();
    let cancel = loading.request_cancel.clone();
    let pending = target.pending().clone();
    let parent = docs.parent(target.view());
    let continued = docs.clone();
    let answered = kit::back_on_core(
        &docs.services,
        move |answer: Result<MessageBoxAnswer, String>| {
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => return loading.abort(&continued, &error),
            };
            if let Err(error) = loading.admit(&continued) {
                return loading.abort(&continued, &error);
            }
            let discard = answer.response == 1;
            let target = loading.document.target().clone();
            let shared = continued.recovery_shared.clone();
            let root = continued.user_data(&[]);
            let shell = continued.shell.clone();
            let (restored, copy) = held;
            let snapshot = restored.clone();
            let identity = super::recovery::file_identity(&path);
            if let Err(error) = spawn_admitted_worker(
                &continued,
                loading,
                move || {
                    if discard {
                        super::recovery::with_store(&shared, &root, &shell, |store| {
                            store
                                .delete_copy_authorized(
                                    &identity,
                                    RecoveryDeleteReason::Discarded,
                                    &mut |effect| admit(effect),
                                )
                                .map_err(|error| error.message)
                                .map(|_| ())
                        })
                    } else {
                        write_copy_state(&snapshot, RecoveryCopyState::Undecided, &admit)
                    }
                },
                move |docs, loading, ()| {
                    let recovery = if discard {
                        SavedRecoveryOpenResult::Original
                    } else {
                        SavedRecoveryOpenResult::Restore {
                            snapshot: restored,
                            copy,
                        }
                    };
                    prepare_on_worker(docs, loading, decoded, recovery);
                },
            ) {
                fail(&continued, &target, &error);
            }
        },
    );
    docs.dialogs.message_owned(
        parent,
        options,
        actual.clone(),
        actual,
        cancel,
        pending,
        Box::new(answered),
    );
}

/// The load continues with the content the renderer will apply. Disk state
/// is that of the file a later save would overwrite, as `rememberDiskState`.
fn prepare_on_worker(
    docs: &Rc<Docs>,
    loading: Loading,
    decoded: DecodedSaved,
    recovery: SavedRecoveryOpenResult,
) {
    let document = loading.document.clone();
    let target = document.target().clone();
    let engine = docs.engine.clone();
    let permit = loading.permit.clone();
    let cancel = loading.request_cancel.clone();
    let admit = match saved_admit(docs, &loading) {
        Ok(admit) => admit,
        Err(error) => return loading.abort(docs, &error),
    };
    if let Err(error) = spawn_admitted_worker(
        docs,
        loading,
        move || -> PreparedSavedLoad {
            let content = prepare_content(
                &document,
                &decoded,
                recovery,
                engine.as_ref(),
                permit.clone(),
                cancel,
            )?;
            if content.recovery_failed
                && let Some((snapshot, _)) = &content.recovery
            {
                write_copy_state(snapshot, RecoveryCopyState::Later, &admit)?;
            }
            let data_url = engine.hand_off_bytes(content.bytes.clone(), permit)?;
            let disk = document
                .target()
                .path()
                .path()
                .to_str()
                .and_then(|path| super::stat(path).ok());
            Ok((decoded, content, data_url, disk))
        },
        move |docs, loading, (decoded, content, data_url, disk)| {
            let target = loading.document.target().clone();
            if let Err(error) = publish_content(docs, loading, decoded, content, data_url, disk) {
                fail(docs, &target, &error);
            }
        },
    ) {
        fail(docs, &target, &error);
    }
}
