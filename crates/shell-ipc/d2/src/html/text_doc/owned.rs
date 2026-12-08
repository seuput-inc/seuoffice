//! The initiating request and destination renderer are independent lifetimes.
mod close;
mod native_rename;
mod publication;

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::default_save_dir::configured_default_save_dir_owned;
use main_core::packages::electron_utils::dialog_memory::{
    prepare_dialog_options, remember_save_path,
};
use main_core::packages::electron_utils::recovery_store::RecoveryDeleteReason;
use main_core::packages::electron_utils::save_conflict::is_modified_since;
use main_core::packages::electron_utils::save_conflict_labels::save_conflict_labels;
use shell_contract::hosts::{MessageBox, MessageBoxAnswer, OwnedEffectsHost, SavedFile};
use shell_contract::ipc::{
    CallContext, NativeContext, NativeEditorCommand, NativeExistingDocumentBinding,
    NativeInvocationSelection, NativeRequestOwner, NativeSaveDestination, NativeSaveFormat,
    NativeSaveRevisionAuthority, NativeSaveRevisionSnapshot, NativeSaveSelection,
    RecoveryOpenContext, RecoverySeedReceipt, RecoveryWorkTicket,
};
use shell_contract::runtime::{CancelSubscription, CancelToken};

use super::*;
pub(crate) use crate::owned_authority::SaveAuthority;
use crate::owned_authority::{
    PickedDestination, RenameAuthority, RenameScope, lock_unpoisoned, owned_effects,
    subscribe_losses,
};
pub(crate) use native_rename::NativeRenameScope;

#[derive(Clone)]
pub(crate) struct RecoveryRenameScope {
    pub(crate) receipt: RecoverySeedReceipt,
    pub(crate) receiver: NativeRequestOwner,
    pub(crate) destination: NativeRequestOwner,
    pub(crate) participants: Vec<NativeRequestOwner>,
    pub(crate) cancel: CancelToken,
    pub(crate) pending: CancelToken,
    pub(crate) effects: OwnedEffectsHost,
    pub(crate) work: RecoveryWorkTicket,
}

impl RecoveryRenameScope {
    pub(crate) fn as_rename_scope(
        &self,
        participants: &[NativeRequestOwner],
        extra_cancel: Option<&CancelToken>,
    ) -> RenameScope {
        RenameScope {
            authority: RenameAuthority::Recovery {
                receipt: self.receipt.clone(),
                receiver: self.receiver.clone(),
            },
            participants: participants.to_vec(),
            cancel: self.cancel.clone(),
            pending: self.pending.clone(),
            additional: extra_cancel.into_iter().cloned().collect(),
            effects: self.effects.clone(),
        }
    }

    pub(crate) fn effect<T>(
        &self,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        self.as_rename_scope(&self.participants, None)
            .effect("", effect)
    }

    pub(crate) fn admit_file(
        &self,
        effect: &mut dyn FnMut() -> Result<(), NodeError>,
    ) -> Result<(), NodeError> {
        self.as_rename_scope(&self.participants, None)
            .admit_file_result("", effect)
    }

    fn wait_tokens(&self) -> Result<Vec<CancelToken>, String> {
        let mut tokens = vec![
            self.cancel.clone(),
            self.pending.clone(),
            self.receipt.target().created().loss_token(),
        ];
        for owner in std::iter::once(&self.receiver).chain(self.participants.iter()) {
            tokens.push(
                owner
                    .loss_token()
                    .ok_or("a recovery rename owner lifetime is unavailable")?,
            );
        }
        if let RecoveryOpenContext::NativeStartup(operation) = self.receipt.target().context() {
            tokens.extend([
                operation.cancel().clone(),
                operation.shutdown().clone(),
                operation.loss_token(),
            ]);
        }
        Ok(tokens)
    }
}

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static WAITING: RefCell<HashMap<u64, (Weak<TextDocs>, ViewId)>> = RefCell::new(HashMap::new());
}

fn next_save_id() -> u64 {
    NEXT.with(|next| {
        let id = next.get();
        next.set(id.checked_add(1).expect("text save identities exhausted"));
        id
    })
}

fn finish_save_to_path(then: Then<()>) -> Then<bool> {
    Box::new(move |result| {
        then(result.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(kit::error("could not save the document"))
            }
        }))
    })
}

fn catch_worker<T>(
    panic_msg: &'static str,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(panic_msg.into()))
}

#[allow(clippy::type_complexity)]
fn rename_assets_authorized(
    html: bool,
    from: &str,
    to: &str,
    admit: &mut dyn FnMut(&mut dyn FnMut() -> Result<(), NodeError>) -> Result<(), NodeError>,
) -> Result<(), NodeError> {
    if html {
        main_core::html::asset_lifecycle::rename_owned_asset_document_authorized(from, to, admit)
    } else {
        main_core::markdown::asset_lifecycle::rename_owned_asset_document_authorized(
            from, to, admit,
        )
    }
}

#[derive(Clone)]
pub(crate) struct OwnedSave(Arc<Request>);

struct SelectedState {
    snapshot: Mutex<NativeSaveRevisionSnapshot>,
}

impl SelectedState {
    fn new(
        destination: NativeSaveDestination,
        aliases: Vec<NativeRequestOwner>,
    ) -> Result<Self, String> {
        let revision = NativeSaveRevisionAuthority::new(destination, aliases);
        Ok(Self {
            snapshot: Mutex::new(revision.snapshot()?),
        })
    }

    fn snapshot(&self) -> Result<NativeSaveRevisionSnapshot, String> {
        self.snapshot
            .lock()
            .map(|snapshot| snapshot.clone())
            .map_err(|_| "the captured native save snapshot is unavailable".into())
    }
}

struct Request {
    default_dir: OnceLock<String>,
    id: u64,
    authority: SaveAuthority,
    destination: NativeRequestOwner,
    participants: Vec<NativeRequestOwner>,
    effects: OwnedEffectsHost,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    mode: SaveMode,
    closing: bool,
    claimed: AtomicBool,
    callback: OnceLock<(NativeRequestOwner, CancelToken)>,
    selected: OnceLock<SelectedState>,
    target: Option<PathBuf>,
    original_save: Option<String>,
    original_open: Option<String>,
    _subscriptions: Vec<CancelSubscription>,
}

impl OwnedSave {
    pub(crate) fn is_save_as(&self) -> bool {
        self.0.mode == SaveMode::SaveAs
    }
    pub(crate) fn target(&self) -> Option<&Path> {
        self.0.target.as_deref()
    }
    pub(crate) fn default_directory(&self) -> Option<&str> {
        self.0.default_dir.get().map(String::as_str)
    }
    pub(crate) fn cancel(&self) -> CancelToken {
        self.0.cancel.clone()
    }
    pub(crate) fn pending(&self) -> CancelToken {
        self.0.pending.clone()
    }
    pub(crate) fn additional(&self) -> &[CancelToken] {
        &self.0.additional
    }
    pub(crate) fn authority(&self) -> &SaveAuthority {
        &self.0.authority
    }
    pub(crate) fn origin(&self) -> Option<&NativeRequestOwner> {
        self.0.authority.origin()
    }
    pub(crate) fn destination(&self) -> &NativeRequestOwner {
        &self.0.destination
    }
    pub(crate) fn participants(&self) -> &[NativeRequestOwner] {
        if self.0.participants.is_empty() {
            std::slice::from_ref(&self.0.destination)
        } else {
            &self.0.participants
        }
    }
    pub(crate) fn effects(&self) -> &OwnedEffectsHost {
        &self.0.effects
    }

    pub(crate) fn check_document(&self, docs: &TextDocs, view: ViewId) -> Result<(), String> {
        self.effect(docs, || Ok(()))?;
        if docs.save_path(view) != self.0.original_save
            || docs.open_path(view) != self.0.original_open
        {
            return Err("the destination document changed during save".into());
        }
        Ok(())
    }

    pub(crate) fn admit(
        &self,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let participants = self.captured_participants();
        let extra_owned = self.callback_cancels();
        let extra: Vec<_> = extra_owned.iter().collect();
        if matches!(&self.0.authority, SaveAuthority::Native(_))
            && let Some(selected) = self.0.selected.get()
        {
            let snapshot = selected.snapshot()?;
            return self.0.effects.with_native_save_revision_snapshot_effect(
                &snapshot,
                &participants,
                &self.0.cancel,
                &self.0.pending,
                &extra,
                effect,
            );
        }
        self.0.authority.with_effect(
            &self.0.effects,
            &participants,
            &self.0.cancel,
            &self.0.pending,
            &extra,
            effect,
        )
    }

    pub(crate) fn native_destination(&self) -> Result<Option<NativeSaveDestination>, String> {
        self.0
            .selected
            .get()
            .map(|selected| {
                selected
                    .snapshot()
                    .map(|snapshot| snapshot.selection().clone())
            })
            .transpose()
    }

    pub(crate) fn captured_participants(&self) -> Vec<NativeRequestOwner> {
        let mut participants = self.participants().to_vec();
        if let Some((owner, _)) = self.0.callback.get() {
            participants.push(owner.clone());
        }
        participants
    }

    pub(crate) fn callback_cancels(&self) -> Vec<CancelToken> {
        let mut extra = self.0.additional.clone();
        if let Some((_, cancel)) = self.0.callback.get() {
            extra.push(cancel.clone());
        }
        extra
    }

    pub(crate) fn worker_cancel(&self) -> (CancelToken, Vec<CancelSubscription>) {
        let worker = CancelToken::default();
        let mut tokens = vec![self.cancel(), self.pending()];
        tokens.extend(self.callback_cancels());
        tokens.extend(
            self.captured_participants()
                .into_iter()
                .filter_map(|owner| owner.loss_token()),
        );
        tokens.extend(self.authority().loss_tokens());
        let subscriptions = subscribe_losses(tokens, &worker);
        (worker, subscriptions)
    }

    pub(crate) fn select_native_destination(
        &self,
        destination: NativeSaveDestination,
    ) -> Result<(), String> {
        let SaveAuthority::Native(binding) = self.authority() else {
            return Err("the save is not a native operation".into());
        };
        if !destination.matches_binding(binding) {
            return Err("the save destination belongs to another operation".into());
        }
        let mut revision = Some(SelectedState::new(
            destination,
            vec![self.destination().clone()],
        )?);
        self.admit(&mut || {
            self.0
                .selected
                .set(
                    revision
                        .take()
                        .ok_or("the save destination was already consumed")?,
                )
                .map_err(|_| "the save destination was already selected".into())
        })
    }

    /// A native save whose first file the project writer placed at `path`
    /// selects exactly that file; a renderer save has no selection to make.
    pub(crate) fn select_project_destination(&self, path: &Path) -> Result<(), String> {
        let SaveAuthority::Native(binding) = self.authority() else {
            return Ok(());
        };
        self.select_native_destination(NativeSaveDestination::from_project_document(
            binding.clone(),
            path.to_owned(),
        )?)
    }

    pub(crate) fn check_target(&self, path: &Path) -> Result<(), String> {
        if matches!(self.authority(), SaveAuthority::Native(_)) {
            let selected = self
                .native_destination()?
                .ok_or("the native save destination was not selected")?;
            if selected.path() != path {
                return Err("the save target differs from the selected destination".into());
            }
        }
        self.admit(&mut || Ok(()))
    }

    pub(crate) fn effect<T>(
        &self,
        _docs: &TextDocs,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let mut effect = Some(effect);
        let mut result = None;
        self.admit(&mut || {
            let action = effect
                .take()
                .ok_or("save effect was admitted more than once")?;
            result = Some(action()?);
            Ok(())
        })?;
        result.ok_or_else(|| "save effect was not admitted".into())
    }

    pub(crate) fn matches(&self, native: Option<&NativeContext>) -> bool {
        native
            .and_then(NativeContext::renderer)
            .zip(self.0.destination.context.renderer())
            .is_some_and(|(a, b)| a.same_generation(b))
    }
}

impl TextDocs {
    pub(crate) fn capture_document_owner(
        &self,
        view: ViewId,
        mut native: NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        if native.view != view {
            return Err(kit::error("the native owner belongs to another document"));
        }
        let renderer = native
            .context
            .renderer()
            .ok_or_else(|| kit::error("the document owner has no renderer lifetime"))?;
        if !renderer.is_active()
            || !self
                .services
                .views
                .renderer_generation(view)
                .is_some_and(|current| current.same_generation(renderer) && current.is_active())
        {
            return Err(kit::error(
                "the document owner belongs to another renderer lifetime",
            ));
        }
        let lease = self
            .read_view(view, |state| state.tracked.then(|| state.lease.clone()))
            .flatten()
            .ok_or_else(|| kit::error("the document is no longer open"))?;
        if !lease.is_active() {
            return Err(kit::error("the document lifetime has ended"));
        }
        if let Some(previous) = native.context.document_lease() {
            if !previous.same_generation(&lease) || !previous.is_active() {
                return Err(kit::error(
                    "the document owner belongs to another document lifetime",
                ));
            }
        } else {
            native.context = native.context.with_document_lease(lease);
        }
        Ok(native)
    }

    /// The owner a pending owned save captured for its document: the native
    /// identity its renderer's callbacks arrive under.
    #[cfg(test)]
    pub(crate) fn pending_save_destination(&self, view: ViewId) -> Option<NativeRequestOwner> {
        self.owned_saves
            .borrow()
            .get(&view)
            .map(|save| save.destination().clone())
    }

    #[cfg(test)]
    pub(crate) fn take_owned_save(
        &self,
        view: ViewId,
        native: Option<&NativeContext>,
    ) -> Result<Option<OwnedSave>, String> {
        let pending = self.owned_saves.borrow().get(&view).cloned();
        if let Some(pending) = &pending {
            if !pending.matches(native) {
                return Err("save response belongs to another renderer lifetime".into());
            }
            pending.check_document(self, view)?;
            if pending.0.claimed.swap(true, Ordering::SeqCst) {
                return Err("a save response is already being applied".into());
            }
        }
        Ok(pending)
    }

    fn admit_renderer_callback(
        &self,
        cx: &CallContext,
        request: &OwnedSave,
        effect: impl FnOnce(NativeRequestOwner) -> Result<(), String>,
    ) -> Result<(), String> {
        let view = cx.sender.view;
        let native = cx
            .native
            .clone()
            .ok_or("the save response has no authenticated renderer")?;
        let actual = self
            .capture_document_owner(
                view,
                NativeRequestOwner {
                    view,
                    context: native,
                },
            )
            .map_err(|error| error.message)?;
        let mut participants = request.participants().to_vec();
        participants.push(actual.clone());
        if let Some(origin) = request.origin() {
            participants.push(origin.clone());
        }
        let mut effect = Some(effect);
        let mut run = || {
            let f = effect
                .take()
                .ok_or("save callback was admitted more than once")?;
            f(actual.clone())
        };
        match request.authority() {
            SaveAuthority::Renderer(_) => request.effects().with_same_native_origin_effect(
                request.destination(),
                &actual,
                &participants,
                &request.cancel(),
                &request.pending(),
                &[&cx.cancel],
                &mut run,
            ),
            SaveAuthority::Native(binding) => {
                request.effects().with_existing_document_save_effect_extra(
                    binding,
                    &participants,
                    &request.cancel(),
                    &request.pending(),
                    &[&cx.cancel],
                    &mut run,
                )
            }
        }
    }

    pub(crate) fn take_owned_save_from_call(
        &self,
        cx: &CallContext,
    ) -> Result<Option<OwnedSave>, String> {
        let view = cx.sender.view;
        let Some(request) = self.owned_saves.borrow().get(&view).cloned() else {
            return Ok(None);
        };
        if !request.matches(cx.native.as_ref()) {
            return Err("save response belongs to another renderer lifetime".into());
        }
        request.check_document(self, view)?;
        self.admit_renderer_callback(cx, &request, |actual| {
            if request.0.claimed.swap(true, Ordering::SeqCst) {
                return Err("a save response is already being applied".into());
            }
            request
                .0
                .callback
                .set((actual, cx.cancel.clone()))
                .map_err(|_| "save callback was already captured".to_owned())
        })?;
        Ok(Some(request))
    }

    fn watch_pending_save(
        &self,
        id: u64,
        signal: &CancelToken,
        only_unclaimed: bool,
    ) -> CancelSubscription {
        let core = self.services.core.clone();
        signal.on_cancel(move || {
            core.post(Box::new(move || {
                let waiting = WAITING.with(|waiting| waiting.borrow().get(&id).cloned());
                if let Some((docs, view)) = waiting
                    && let Some(docs) = docs.upgrade()
                {
                    let active = docs.owned_saves.borrow().get(&view).is_some_and(|request| {
                        request.0.id == id
                            && (!only_unclaimed || !request.0.claimed.load(Ordering::Acquire))
                    });
                    if active {
                        docs.owned_saves.borrow_mut().remove(&view);
                        if let Some(waiter) = docs.save_waiters.borrow_mut().remove(&view) {
                            waiter(false);
                        }
                    }
                }
            }))
        })
    }

    fn arm_and_emit_save(
        self: &Rc<Self>,
        view: ViewId,
        request: OwnedSave,
        mode: SaveMode,
        closing: bool,
        then: Then<bool>,
    ) {
        if (self.hooks.presenting)(view)
            || (request.target().is_none()
                && mode == SaveMode::Save
                && !self.is_dirty(view)
                && self.save_path(view).is_some())
        {
            return then(Ok(true));
        }
        let id = request.0.id;
        WAITING.with(|waiting| {
            waiting.borrow_mut().insert(id, (Rc::downgrade(self), view));
        });
        self.owned_saves.borrow_mut().insert(view, request.clone());
        let docs = Rc::downgrade(self);
        let finished = request.clone();
        self.arm(
            &self.save_waiters,
            view,
            Box::new(move |result| {
                if let Some(docs) = docs.upgrade() {
                    let same = docs
                        .owned_saves
                        .borrow()
                        .get(&view)
                        .is_some_and(|r| r.0.id == id);
                    if same {
                        docs.owned_saves.borrow_mut().remove(&view);
                    }
                }
                WAITING.with(|waiting| {
                    waiting.borrow_mut().remove(&id);
                });
                match finished.authority() {
                    SaveAuthority::Renderer(_) => {
                        let cancelled =
                            finished.cancel().is_cancelled() || finished.pending().is_cancelled();
                        if !matches!(&result, Ok(true)) {
                            finished.pending().cancel();
                        }
                        if cancelled {
                            then(Err(kit::error("document save request was cancelled")))
                        } else {
                            then(result)
                        }
                    }
                    SaveAuthority::Native(_) => match finished.admit(&mut || Ok(())) {
                        Err(error) => then(Err(kit::error(error))),
                        Ok(()) => then(result),
                    },
                }
            }),
        );
        let mode_str = if mode == SaveMode::SaveAs {
            "saveAs"
        } else {
            "save"
        };
        let (channel, args) = if closing {
            (self.ch.close_save_request, Vec::new())
        } else {
            (self.ch.save_request, vec![mode_str.into_ipc()])
        };
        let emitted = match request.authority() {
            SaveAuthority::Renderer(_) => request.effect(self, || {
                self.services.events.emit(Target::View(view), channel, args);
                Ok(())
            }),
            SaveAuthority::Native(binding) => request.effects().emit_existing_document_save_many(
                binding,
                request.participants(),
                0,
                &request.cancel(),
                &request.pending(),
                channel,
                args,
            ),
        };
        if emitted.is_err() {
            self.owned_saves.borrow_mut().remove(&view);
            if let Some(waiter) = self.save_waiters.borrow_mut().remove(&view) {
                waiter(false);
            }
        }
    }

    fn check_save_slot(&self, view: ViewId) -> Result<(), IpcError> {
        if self.is_destroyed(view) {
            return Err(kit::error("the document is no longer open"));
        }
        if self.save_waiters.borrow().contains_key(&view)
            || self.owned_saves.borrow().contains_key(&view)
        {
            return Err(kit::error("a document save is already pending"));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_owned(
        self: &Rc<Self>,
        view: ViewId,
        mode: SaveMode,
        target: Option<PathBuf>,
        origin: NativeRequestOwner,
        cancel: CancelToken,
        captured: Option<NativeRequestOwner>,
        closing: bool,
        then: Then<bool>,
    ) {
        if let Err(error) = self.check_save_slot(view) {
            return then(Err(error));
        }
        let Some(expected) = self.services.views.renderer_generation(view) else {
            return then(Err(kit::error(
                "the destination renderer lifetime is unavailable",
            )));
        };
        let effects = match owned_effects(&self.services, "owned save effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return then(Err(kit::error(error))),
        };
        let destination = match captured {
            Some(owner) => owner,
            None => match effects.capture_owner(view, &expected) {
                Ok(owner) => owner,
                Err(error) => return then(Err(kit::error(error))),
            },
        };
        let destination = match self.capture_document_owner(view, destination) {
            Ok(owner) => owner,
            Err(error) => return then(Err(error)),
        };
        let Some(origin_loss) = origin.loss_token() else {
            return then(Err(kit::error(
                "the originating request lifetime is unavailable",
            )));
        };
        let Some(destination_loss) = destination.loss_token() else {
            return then(Err(kit::error(
                "the destination native lifetime is unavailable",
            )));
        };
        let combined = CancelToken::default();
        let mut subscriptions =
            subscribe_losses([cancel.clone(), origin_loss, destination_loss], &combined);
        let id = next_save_id();
        subscriptions.push(self.watch_pending_save(id, &combined, false));
        let request = OwnedSave(Arc::new(Request {
            default_dir: OnceLock::new(),
            id,
            authority: SaveAuthority::Renderer(origin),
            destination,
            participants: Vec::new(),
            effects,
            pending: combined,
            cancel,
            additional: Vec::new(),
            mode,
            closing,
            claimed: AtomicBool::new(false),
            callback: OnceLock::new(),
            selected: OnceLock::new(),
            target,
            original_save: self.save_path(view),
            original_open: self.open_path(view),
            _subscriptions: subscriptions,
        }));
        if let Err(error) = request.check_document(self, view) {
            return then(Err(kit::error(error)));
        }
        self.arm_and_emit_save(view, request, mode, closing, then);
    }

    pub(crate) fn request_save_owned(
        self: &Rc<Self>,
        view: ViewId,
        mode: SaveMode,
        origin: NativeRequestOwner,
        cancel: CancelToken,
        then: Then<bool>,
    ) {
        self.begin_owned(view, mode, None, origin, cancel, None, false, then)
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_native(
        self: &Rc<Self>,
        view: ViewId,
        mode: SaveMode,
        target: Option<PathBuf>,
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        if let Err(error) = self.check_save_slot(view) {
            return then(Err(error));
        }
        if binding.owner().view != view {
            return then(Err(kit::error(
                "the native save binding belongs to another document",
            )));
        }
        let surface = if self.ch.app == "html" {
            shell_contract::Surface::Html
        } else {
            shell_contract::Surface::Markdown
        };
        let selection_matches = matches!(
            binding.operation().selection(),
            NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
                surface: actual,
                view: actual_view,
                selection,
            }) if *actual == surface
                && *actual_view == view
                && match (selection, target.as_deref()) {
                    (NativeSaveSelection::Mode(selected), None) => *selected == mode,
                    (NativeSaveSelection::ExactPath(selected), Some(target)) => selected == target,
                    _ => false,
                }
        );
        if !selection_matches {
            return then(Err(kit::error(
                "the native save request differs from its selected operation",
            )));
        }
        let destination = match self.capture_document_owner(view, binding.owner().clone()) {
            Ok(owner) => owner,
            Err(error) => return then(Err(error)),
        };
        let effects = match owned_effects(&self.services, "owned save effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return then(Err(kit::error(error))),
        };
        let Some(loss) = destination.loss_token() else {
            return then(Err(kit::error(
                "the destination native lifetime is unavailable",
            )));
        };
        let id = next_save_id();
        let signal = CancelToken::default();
        let mut subscriptions = subscribe_losses(
            [
                cancel.clone(),
                pending.clone(),
                loss,
                binding.operation().cancel().clone(),
                binding.operation().shutdown().clone(),
                binding.operation().loss_token(),
            ],
            &signal,
        );
        subscriptions.push(self.watch_pending_save(id, &signal, true));
        let request = OwnedSave(Arc::new(Request {
            default_dir: OnceLock::new(),
            id,
            authority: SaveAuthority::Native(binding),
            destination,
            participants: Vec::new(),
            effects,
            cancel,
            pending,
            additional: Vec::new(),
            mode,
            closing: false,
            claimed: AtomicBool::new(false),
            callback: OnceLock::new(),
            selected: OnceLock::new(),
            target,
            original_save: self.save_path(view),
            original_open: self.open_path(view),
            _subscriptions: subscriptions,
        }));
        if let Err(error) = request.check_document(self, view) {
            return then(Err(kit::error(error)));
        }
        let SaveAuthority::Native(binding) = request.authority() else {
            return then(Err(kit::error("the native save binding is unavailable")));
        };
        let selection = request.effect(self, || {
            let selected = if let Some(target) = request.target() {
                let selected = NativeSaveDestination::from_exact_selection(binding.clone())?;
                if selected.path() != target {
                    return Err("the requested path does not match the native selection".into());
                }
                Some(selected)
            } else if mode == SaveMode::Save {
                self.save_path(view)
                    .filter(|path| !path.is_empty())
                    .map(|path| {
                        NativeSaveDestination::from_current_document(
                            binding.clone(),
                            PathBuf::from(path),
                        )
                    })
                    .transpose()?
            } else {
                None
            };
            if let Some(selected) = selected {
                request
                    .0
                    .selected
                    .set(SelectedState::new(
                        selected,
                        vec![request.destination().clone()],
                    )?)
                    .map_err(|_| "the native destination was already selected")?;
            }
            Ok(())
        });
        if let Err(error) = selection {
            return then(Err(kit::error(error)));
        }
        self.arm_and_emit_save(view, request, mode, false, then);
    }

    pub(crate) fn request_save_native(
        self: &Rc<Self>,
        view: ViewId,
        mode: SaveMode,
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        self.begin_native(view, mode, None, binding, cancel, pending, then)
    }

    pub(crate) fn save_to_path_native(
        self: &Rc<Self>,
        view: ViewId,
        path: PathBuf,
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<()>,
    ) {
        self.begin_native(
            view,
            SaveMode::Save,
            Some(path),
            binding,
            cancel,
            pending,
            finish_save_to_path(then),
        );
    }

    pub(crate) fn save_to_path_owned(
        self: &Rc<Self>,
        view: ViewId,
        path: PathBuf,
        origin: NativeRequestOwner,
        cancel: CancelToken,
        then: Then<()>,
    ) {
        self.begin_owned(
            view,
            SaveMode::Save,
            Some(path),
            origin,
            cancel,
            None,
            false,
            finish_save_to_path(then),
        );
    }

    pub(crate) fn save_dialog_owned(
        self: &Rc<Self>,
        view: ViewId,
        options: JsObject<JsonValue>,
        request: OwnedSave,
        then: impl FnOnce(Result<Option<String>, String>) + 'static,
    ) {
        let prepared = prepare_dialog_options(&self.remembered(), &options, None);
        let parent = self.window_of(view);
        let docs = Rc::clone(self);
        let guard = request.clone();
        let html = self.ch.app == "html";
        let save_as = request.is_save_as();
        let done = kit::back_on_core(
            &self.services,
            move |result: Result<Option<PickedDestination>, String>| {
                let picked = match result {
                    Ok(Some(picked)) => picked,
                    Ok(None) => return then(Ok(None)),
                    Err(error) => return then(Err(error)),
                };
                match picked {
                    PickedDestination::Renderer(path) => {
                        if !path.as_os_str().is_empty()
                            && let Err(error) = guard.effect(&docs, || {
                                remember_save_path(&mut docs.remembered(), &path.to_string_lossy());
                                Ok(())
                            })
                        {
                            return then(Err(error));
                        }
                        then(Ok(Some(path.to_string_lossy().into_owned())))
                    }
                    PickedDestination::Native(selected) => {
                        let selected = if !html || save_as {
                            let format = if html {
                                NativeSaveFormat::Html
                            } else {
                                NativeSaveFormat::Markdown
                            };
                            match selected.normalize_dialog_format(format) {
                                Ok(selected) => selected,
                                Err(error) => return then(Err(error)),
                            }
                        } else {
                            selected
                        };
                        let raw = selected.raw_path().to_string_lossy().into_owned();
                        let path = selected.path().to_string_lossy().into_owned();
                        if let Err(error) = guard.select_native_destination(selected) {
                            return then(Err(error));
                        }
                        if let Err(error) = guard.effect(&docs, || {
                            remember_save_path(&mut docs.remembered(), &raw);
                            Ok(())
                        }) {
                            return then(Err(error));
                        }
                        then(Ok(Some(path)))
                    }
                }
            },
        );
        let participants = request.captured_participants();
        let additional = request.callback_cancels();
        request.authority().save_dialog(
            &self.dialogs,
            parent,
            crate::text_recovery::ui::file_dialog(&prepared),
            request.destination(),
            &participants,
            &request.cancel(),
            &request.pending(),
            &additional,
            done,
        );
    }

    fn drive_asset_stage(
        self: &Rc<Self>,
        mut stage: super::super::RecoveryAssetStage,
        wait_panic_msg: &'static str,
        mut try_commit: impl FnMut(&mut dyn FnMut() -> Result<bool, String>) -> Result<bool, String>
        + 'static,
        wait_tokens: impl Fn() -> Result<Vec<CancelToken>, String> + 'static,
        keep_work: Option<RecoveryWorkTicket>,
        then: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let waiter = (stage.subscribe)();
        match try_commit(&mut *stage.commit) {
            Err(error) => then(Err(error)),
            Ok(true) => then(Ok(())),
            Ok(false) => {
                let tokens = match wait_tokens() {
                    Ok(tokens) => tokens,
                    Err(error) => return then(Err(error)),
                };
                let docs = Rc::clone(self);
                let worker_work = keep_work.clone();
                kit::on_worker(
                    &self.services,
                    move || {
                        let _work = worker_work;
                        catch_worker(wait_panic_msg, || waiter(tokens))
                    },
                    move |result| {
                        if let Err(error) = result {
                            return then(Err(error));
                        }
                        docs.drive_asset_stage(
                            stage,
                            wait_panic_msg,
                            try_commit,
                            wait_tokens,
                            keep_work,
                            then,
                        );
                    },
                );
            }
        }
    }

    fn saved_to_owned(
        &self,
        view: ViewId,
        target: &str,
        request: &OwnedSave,
    ) -> Result<(), String> {
        request.check_document(self, view)?;
        request.effect(self, || {
            let mut views = self.views.borrow_mut();
            let state = views
                .get_mut(&view)
                .ok_or("the document is no longer open")?;
            state.save = Some(target.to_owned());
            state.open = Some(target.to_owned());
            state.allowed.insert(target.to_owned());
            state.dirty = false;
            Ok(())
        })?;
        let tracked = self.read_view(view, |state| state.tracked).unwrap_or(false);
        (self.hooks.asset_paths_owned)(request, tracked, Some(target), Some(target))
    }

    fn saved_to_native(
        self: &Rc<Self>,
        view: ViewId,
        target: String,
        request: OwnedSave,
        then: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let destination = match request.authority() {
            SaveAuthority::Native(_) => request.destination().clone(),
            SaveAuthority::Renderer(_) => {
                return then(Err("native save binding is unavailable".into()));
            }
        };
        if let Err(error) = request.check_document(self, view) {
            return then(Err(error));
        }
        let tracked = self.read_view(view, |state| state.tracked).unwrap_or(false);
        let prepare = self.hooks.native_save_asset_paths.clone();
        let worker_target = target.clone();
        let docs = Rc::clone(self);
        kit::on_worker(
            &self.services,
            move || {
                catch_worker("native save asset preparation panicked", || {
                    prepare(
                        &destination,
                        tracked,
                        Some(&worker_target),
                        Some(&worker_target),
                    )
                })
            },
            move |stage| {
                let stage = match stage {
                    Err(error) => return then(Err(error)),
                    Ok(stage) => stage,
                };
                let commit_docs = Rc::clone(&docs);
                let commit_req = request.clone();
                let wait_req = request.clone();
                docs.drive_asset_stage(
                    stage,
                    "native save asset wait panicked",
                    move |commit| {
                        commit_req.effect(&commit_docs, || {
                            let mut views = commit_docs.views.borrow_mut();
                            let state = views
                                .get_mut(&view)
                                .ok_or("the document is no longer open")?;
                            if !state.tracked
                                || state.save != commit_req.0.original_save
                                || state.open != commit_req.0.original_open
                            {
                                return Err(
                                    "the document changed while its save was prepared".into()
                                );
                            }
                            if !commit()? {
                                return Ok(false);
                            }
                            state.save = Some(target.clone());
                            state.open = Some(target.clone());
                            state.allowed.insert(target.clone());
                            state.dirty = false;
                            Ok(true)
                        })
                    },
                    move || {
                        let SaveAuthority::Native(binding) = wait_req.authority() else {
                            return Err("native save binding is unavailable".into());
                        };
                        let loss = wait_req
                            .destination()
                            .loss_token()
                            .ok_or("the native save destination lifetime is unavailable")?;
                        Ok(vec![
                            wait_req.cancel(),
                            wait_req.pending(),
                            loss,
                            binding.operation().cancel().clone(),
                            binding.operation().shutdown().clone(),
                            binding.operation().loss_token(),
                        ])
                    },
                    None,
                    then,
                );
            },
        );
    }

    pub(crate) fn write_owned(
        self: &Rc<Self>,
        input: super::owned_write::Input,
        before: Option<RecoveryIdentity>,
        request: OwnedSave,
        then: impl FnOnce(Result<IpcValue, String>) + 'static,
    ) {
        let view = input.view;
        let current = input.current.clone();
        let target = input.target.clone();
        if let Err(error) = request.check_document(self, view) {
            return then(Err(error));
        }
        let docs = Rc::clone(self);
        let worker = request.clone();
        kit::on_worker(
            &self.services,
            move || super::owned_write::Committed::commit(input, &worker),
            move |committed| {
                let mut committed = match committed {
                    Ok(value) => value,
                    Err(error) => return then(Err(error)),
                };
                let native = matches!(request.authority(), SaveAuthority::Native(_));
                let state_docs = Rc::clone(&docs);
                let state_request = request.clone();
                let state_target = target.clone();
                let continuation: Box<dyn FnOnce(Result<(), String>)> = Box::new(move |saved| {
                    if let Err(error) = saved {
                        return then(Err(error));
                    }
                    let services = docs.services.clone();
                    let recovery = docs.recovery.clone();
                    let cleanup = request.clone();
                    recovery.finish_owned(
                        view,
                        before,
                        RecoveryDeleteReason::Saved,
                        cleanup,
                        move |cleaned| {
                            if let Err(error) = cleaned {
                                return then(Err(error));
                            }
                            let disk = committed.disk.take();
                            if let Err(error) = request.effect(&docs, || {
                                let mut views = docs.views.borrow_mut();
                                let state = views
                                    .get_mut(&view)
                                    .ok_or("the document is no longer open")?;
                                if let Some(disk) = disk {
                                    state.disk.insert(target.clone(), disk);
                                }
                                if let Some(current) = current.filter(|current| current != &target)
                                {
                                    state.disk.remove(&current);
                                }
                                Ok(())
                            }) {
                                return then(Err(error));
                            }
                            kit::on_worker(&services, move || committed.reconcile(&request), then);
                        },
                    );
                });
                if native {
                    state_docs.saved_to_native(view, state_target, state_request, continuation)
                } else {
                    let result = state_docs.saved_to_owned(view, &state_target, &state_request);
                    continuation(result)
                }
            },
        );
    }

    fn require_captured_destination(
        &self,
        view: ViewId,
        destination: &NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        if destination.context.document_lease().is_none() {
            return Err(kit::error(
                "the destination document owner was not captured before its move",
            ));
        }
        self.capture_document_owner(view, destination.clone())
    }

    fn snapshot_rename_before(
        &self,
        view: ViewId,
        old: &str,
    ) -> Result<(bool, Option<String>, Option<String>), String> {
        let views = self.views.borrow();
        let state = views.get(&view).ok_or("the document is no longer open")?;
        if state.save.as_deref() != Some(old) {
            return Err("the saved document changed before its move".into());
        }
        Ok((state.tracked, state.open.clone(), state.save.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_rename_paths(
        &self,
        view: ViewId,
        old: &str,
        new: &str,
        before: &(bool, Option<String>, Option<String>),
        next_open: &Option<String>,
        next_save: &Option<String>,
        changed_msg: &str,
        commit: &mut dyn FnMut() -> Result<bool, String>,
    ) -> Result<bool, String> {
        let mut views = self.views.borrow_mut();
        let state = views
            .get_mut(&view)
            .ok_or("the document is no longer open")?;
        if state.tracked != before.0 || state.open != before.1 || state.save != before.2 {
            return Err(changed_msg.into());
        }
        if !commit()? {
            return Ok(false);
        }
        state.save = next_save.clone();
        state.open = next_open.clone();
        if state.allowed.contains(old) {
            state.allowed.insert(new.to_owned());
        }
        if let Some(recorded) = state.disk.remove(old) {
            state.disk.insert(new.to_owned(), recorded);
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_renamed_recovery(
        self: &Rc<Self>,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        receipt: &RecoverySeedReceipt,
        receiver: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        then: Then<()>,
    ) {
        let destination = match self.require_captured_destination(view, destination) {
            Ok(owner) => owner,
            Err(error) => return then(Err(error)),
        };
        if let Some(active) = self.owned_saves.borrow().get(&view) {
            let origin_captured = active.origin().is_some_and(|origin| {
                std::iter::once(receiver)
                    .chain(participants.iter())
                    .any(|owner| Arc::ptr_eq(&owner.context.as_arc(), &origin.context.as_arc()))
            });
            if !active.cancel().same_token(cancel)
                || !active.pending().same_token(pending)
                || !Arc::ptr_eq(
                    &active.destination().context.as_arc(),
                    &destination.context.as_arc(),
                )
                || !origin_captured
            {
                return then(Err(kit::error(
                    "document rename conflicts with its pending save",
                )));
            }
        }
        let effects = match owned_effects(&self.services, "recovery rename effects are unavailable")
        {
            Ok(effects) => effects,
            Err(error) => return then(Err(kit::error(error))),
        };
        let work = match receipt.begin_work() {
            Ok(work) => work,
            Err(error) => return then(Err(kit::error(error))),
        };
        let participants = std::iter::once(destination.clone())
            .chain(participants.iter().cloned())
            .collect();
        let scope = RecoveryRenameScope {
            receipt: receipt.clone(),
            receiver: receiver.clone(),
            destination,
            participants,
            cancel: cancel.clone(),
            pending: pending.clone(),
            effects,
            work,
        };
        let old = old_path.to_string_lossy().into_owned();
        let new = new_path.to_string_lossy().into_owned();
        let before = match scope.effect(|| self.snapshot_rename_before(view, &old)) {
            Ok(value) => value,
            Err(error) => return then(Err(kit::error(error))),
        };
        let next_open = if before.1.as_deref() == Some(old.as_str()) {
            Some(new.clone())
        } else {
            before.1.clone()
        };
        let next_save = Some(new.clone());
        let tracked = before.0;
        let prepare = self.hooks.rename_recovery_asset_paths.clone();
        let worker_scope = scope.clone();
        let worker_open = next_open.clone();
        let worker_save = next_save.clone();
        let docs = Rc::clone(self);
        kit::on_worker(
            &self.services,
            move || {
                let _work = worker_scope.work.clone();
                catch_worker("the recovery asset preparation worker panicked", || {
                    prepare(
                        &worker_scope,
                        tracked,
                        worker_open.as_deref(),
                        worker_save.as_deref(),
                    )
                })
            },
            move |prepared| {
                let grant = match prepared {
                    Ok(grant) => grant,
                    Err(error) => return then(Err(kit::error(error))),
                };
                let commit_docs = Rc::clone(&docs);
                let commit_scope = scope.clone();
                let wait_scope = scope.clone();
                let commit_old = old.clone();
                let commit_new = new.clone();
                let after_docs = Rc::clone(&docs);
                let work = scope.work.clone();
                docs.drive_asset_stage(
                    grant,
                    "the recovery asset wait worker panicked",
                    move |commit| {
                        commit_scope.effect(|| {
                            commit_docs.apply_rename_paths(
                                view,
                                &commit_old,
                                &commit_new,
                                &before,
                                &next_open,
                                &next_save,
                                "the document changed while its recovery rename was prepared",
                                commit,
                            )
                        })
                    },
                    move || wait_scope.wait_tokens(),
                    Some(work),
                    Box::new(move |staged| {
                        if let Err(error) = staged {
                            return then(Err(kit::error(error)));
                        }
                        let html = after_docs.ch.app == "html";
                        let worker = scope.clone();
                        let (from, to) = (old.clone(), new.clone());
                        let done_docs = Rc::clone(&after_docs);
                        kit::on_worker(
                            &after_docs.services,
                            move || {
                                let _work = worker.work.clone();
                                catch_worker("the recovery asset rename worker panicked", || {
                                    rename_assets_authorized(html, &from, &to, &mut |effect| {
                                        worker.admit_file(effect)
                                    })
                                    .map_err(|error| error.message)
                                })
                            },
                            move |result| {
                                if let Err(error) = result {
                                    return then(Err(kit::error(error)));
                                }
                                let recovery = done_docs.recovery.clone();
                                let recovery_scope = scope.clone();
                                let next = new.clone();
                                recovery.renamed_recovery_async(
                                    view,
                                    &old,
                                    &next,
                                    recovery_scope,
                                    Box::new(move |result| {
                                        if let Err(error) = result {
                                            return then(Err(kit::error(error)));
                                        }
                                        let emitted =
                                            scope.as_rename_scope(&scope.participants, None).emit(
                                                "",
                                                done_docs.ch.file_renamed,
                                                vec![new.into_ipc()],
                                            );
                                        then(emitted.map_err(kit::error));
                                    }),
                                );
                            },
                        );
                    }),
                );
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_renamed_owned(
        self: &Rc<Self>,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        origin: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        cancel: &CancelToken,
        pending: &CancelToken,
        then: Then<()>,
    ) {
        self.file_renamed_many_owned_extra(
            view,
            old_path,
            new_path,
            origin,
            destination,
            &[],
            cancel,
            pending,
            &[],
            then,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_renamed_many_owned_extra(
        self: &Rc<Self>,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        origin: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<()>,
    ) {
        let destination = match self.require_captured_destination(view, destination) {
            Ok(destination) => destination,
            Err(error) => return then(Err(error)),
        };
        if let Some(active) = self.owned_saves.borrow().get(&view)
            && (!active.cancel().same_token(cancel)
                || !active.pending().same_token(pending)
                || !active.origin().is_some_and(|active_origin| {
                    Arc::ptr_eq(&active_origin.context.as_arc(), &origin.context.as_arc())
                })
                || !Arc::ptr_eq(
                    &active.destination().context.as_arc(),
                    &destination.context.as_arc(),
                ))
        {
            return then(Err(kit::error(
                "document rename conflicts with its pending save",
            )));
        }
        let effects = match owned_effects(&self.services, "owned rename effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return then(Err(kit::error(error))),
        };
        let participants = if participants.is_empty() {
            Vec::new()
        } else {
            std::iter::once(destination.clone())
                .chain(participants.iter().cloned())
                .collect()
        };
        let request = OwnedSave(Arc::new(Request {
            default_dir: OnceLock::new(),
            id: 0,
            authority: SaveAuthority::Renderer(origin.clone()),
            destination,
            participants,
            effects,
            cancel: cancel.clone(),
            pending: pending.clone(),
            additional: additional.to_vec(),
            mode: SaveMode::Save,
            closing: false,
            claimed: AtomicBool::new(true),
            callback: OnceLock::new(),
            selected: OnceLock::new(),
            target: None,
            original_save: self.save_path(view),
            original_open: self.open_path(view),
            _subscriptions: Vec::new(),
        }));
        if let Err(error) = request.check_document(self, view) {
            return then(Err(kit::error(error)));
        }
        let old = old_path.to_string_lossy().into_owned();
        let new = new_path.to_string_lossy().into_owned();
        if self.save_path(view).as_deref() != Some(old.as_str()) {
            return then(Err(kit::error(
                "the saved document changed before its move",
            )));
        }
        if let Err(error) = request.effect(self, || {
            let mut views = self.views.borrow_mut();
            let state = views
                .get_mut(&view)
                .ok_or("the document is no longer open")?;
            if state.save.as_deref() == Some(old.as_str()) {
                state.save = Some(new.clone());
            }
            if state.open.as_deref() == Some(old.as_str()) {
                state.open = Some(new.clone());
            }
            if state.allowed.contains(&old) {
                state.allowed.insert(new.clone());
            }
            if let Some(recorded) = state.disk.remove(&old) {
                state.disk.insert(new.clone(), recorded);
            }
            Ok(())
        }) {
            return then(Err(kit::error(error)));
        }
        let (tracked, open, save) = self
            .read_view(view, |state| {
                (state.tracked, state.open.clone(), state.save.clone())
            })
            .unwrap_or_default();
        if let Err(error) =
            (self.hooks.asset_paths_owned)(&request, tracked, open.as_deref(), save.as_deref())
        {
            return then(Err(kit::error(error)));
        }
        let html = self.ch.app == "html";
        let docs = Rc::clone(self);
        let worker = request.clone();
        let (from, to) = (old.clone(), new.clone());
        kit::on_worker(
            &self.services,
            move || {
                rename_assets_authorized(html, &from, &to, &mut |effect| {
                    super::owned_write::admit(&worker, effect)
                })
            },
            move |renamed| {
                if let Err(error) = renamed {
                    return then(Err(kit::error(error.message)));
                }
                let follows = docs.save_path(view).as_deref() == Some(new.as_str());
                let recovery = docs.recovery.clone();
                let scope = request.clone();
                let new_path = new.clone();
                let finished = move |result: Result<(), String>| {
                    if let Err(error) = result {
                        return then(Err(kit::error(error)));
                    }
                    let extra_owned = request.callback_cancels();
                    let extra: Vec<_> = extra_owned.iter().collect();
                    let result = request.authority().emit(
                        request.effects(),
                        request.participants(),
                        0,
                        &request.cancel(),
                        &request.pending(),
                        &extra,
                        docs.ch.file_renamed,
                        vec![new.into_ipc()],
                    );
                    then(result.map_err(kit::error));
                };
                if follows {
                    recovery.renamed_owned_async(view, &old, &new_path, scope, Box::new(finished));
                } else {
                    finished(Ok(()));
                }
            },
        );
    }

    pub(crate) fn conflict_stops_save_owned(
        self: &Rc<Self>,
        view: ViewId,
        path: String,
        auto: bool,
        request: OwnedSave,
        then: impl FnOnce(Result<bool, String>) + 'static,
    ) {
        if let Err(error) = request.check_document(self, view) {
            return then(Err(error));
        }
        if !(self.hooks.open_elsewhere)(&path) {
            return then(Ok(false));
        }
        let recorded = self
            .read_view(view, |state| state.disk.get(&path).cloned())
            .flatten();
        let docs = Rc::clone(self);
        kit::on_worker(
            &self.services,
            move || is_modified_since(recorded.as_ref(), &path),
            move |conflict| {
                if let Err(error) = request.check_document(&docs, view) {
                    return then(Err(error));
                }
                if !conflict {
                    return then(Ok(false));
                }
                if auto {
                    return then(Ok(true));
                }
                let labels = save_conflict_labels(&docs.lang());
                let options = MessageBoxOptions {
                    kind: "warning",
                    title: None,
                    message: labels.message,
                    detail: Some(labels.detail),
                    buttons: vec![labels.overwrite, labels.cancel],
                    default_id: 0,
                    cancel_id: Some(1),
                    no_link: Some(true),
                };
                docs.message_owned(view, message_box(&options), request, move |answer| {
                    then(answer.map(|answer| answer.response != 0))
                });
            },
        );
    }

    pub(crate) fn message_owned(
        self: &Rc<Self>,
        view: ViewId,
        options: MessageBox,
        request: OwnedSave,
        then: impl FnOnce(Result<MessageBoxAnswer, String>) + 'static,
    ) {
        if let Err(error) = request.check_document(self, view) {
            return then(Err(error));
        }
        let checked = request.clone();
        let docs = Rc::clone(self);
        let done = kit::back_on_core(&self.services, move |answer| {
            if let Err(error) = checked.check_document(&docs, view) {
                return then(Err(error));
            }
            then(answer)
        });
        let participants = request.captured_participants();
        let additional = request.callback_cancels();
        request.authority().message(
            &self.dialogs,
            self.window_of(view),
            options,
            request.destination(),
            &participants,
            &request.cancel(),
            &request.pending(),
            &additional,
            done,
        );
    }

    /// Stages the export beside its target on a worker and publishes it on this
    /// core turn under the save's authority; nothing public is truncated.
    pub(crate) fn publish_export_owned(
        self: &Rc<Self>,
        view: ViewId,
        target: String,
        bytes: Vec<u8>,
        request: OwnedSave,
        then: impl FnOnce(Result<crate::staged::Published, String>) + 'static,
    ) {
        if let Err(error) = request.check_document(self, view) {
            return then(Err(error));
        }
        if let Err(error) = request.check_target(Path::new(&target)) {
            return then(Err(error));
        }
        let docs = Rc::clone(self);
        kit::on_worker(
            &self.services,
            move || {
                crate::staged::StagedOutput::prepare(
                    Path::new(&target),
                    bytes,
                    file_commit::PublicationMode::Replace,
                )
                .map(|staged| (target, staged))
            },
            move |staged| {
                then(
                    staged
                        .and_then(|(target, staged)| request.publish_staged(&target, staged))
                        .and_then(|published| {
                            request.check_document(&docs, view).map(|()| published)
                        }),
                )
            },
        );
    }

    pub(crate) fn prepare_default_directory_owned(
        self: &Rc<Self>,
        request: OwnedSave,
        then: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let state = self.save_dir.clone();
        let paths = self.services.paths.clone();
        let now = self.now_ms();
        let admission = request.publication_admission(&self.services);
        let docs = Rc::clone(self);
        let published = state.clone();
        kit::on_worker(
            &self.services,
            move || {
                let before = lock_unpoisoned(&state).clone();
                let mut resolved = before.clone();
                configured_default_save_dir_owned(
                    &AppPathProvider(paths.as_ref()),
                    &mut resolved,
                    now,
                    admission,
                )
                .map(|path| (path, before, resolved))
                .map_err(|error| error.0)
            },
            move |result| {
                then(result.and_then(|(path, before, resolved)| {
                    request.effect(&docs, || {
                        if let Ok(mut state) = published.try_lock() {
                            state.publish_resolution(&before, resolved);
                        }
                        let _ = request.0.default_dir.set(path);
                        Ok(())
                    })
                }))
            },
        );
    }

    pub(crate) fn handle_owned_save_ack(&self, cx: &CallContext, success: bool) -> bool {
        let view = cx.sender.view;
        let Some(request) = self.owned_saves.borrow().get(&view).cloned() else {
            return false;
        };
        if !success
            && request.matches(cx.native.as_ref())
            && !request.0.claimed.load(Ordering::SeqCst)
        {
            let mut accepted = false;
            if self
                .admit_renderer_callback(cx, &request, |_| {
                    accepted = true;
                    Ok(())
                })
                .is_ok()
                && accepted
                && let Some(waiter) = self.save_waiters.borrow_mut().remove(&view)
            {
                waiter(false);
            }
        }
        true
    }

    pub(crate) fn finish_saved_owned(
        &self,
        view: ViewId,
        saved: SavedFile<PathBuf>,
        request: &OwnedSave,
        then: impl FnOnce(Result<PathBuf, String>) + 'static,
    ) {
        let path = saved.path.to_string_lossy();
        let same_document = self
            .read_view(view, |state| {
                state.tracked
                    && request
                        .destination()
                        .context
                        .document_lease()
                        .is_some_and(|lease| lease.same_generation(&state.lease))
                    && state.save.as_deref() == Some(path.as_ref())
                    && state.open.as_deref() == Some(path.as_ref())
            })
            .unwrap_or(false);
        let same_recovery = matches!(
            self.recovery.identity_of(view),
            Some(RecoveryIdentity::File(identity)) if identity.file_path == path.as_ref()
        );
        if request.cancel().is_cancelled() || !same_document || !same_recovery {
            return then(Err(
                "the saved document did not acknowledge its final path".into()
            ));
        }
        let SavedFile { path, session } = saved;
        session.finalize(Box::new(move |published| then(published.map(|()| path))));
    }
}
