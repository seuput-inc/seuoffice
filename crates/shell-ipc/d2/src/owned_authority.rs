//! Shared native/renderer ownership authority (`SaveAuthority`, `PickedDestination`,
//! loss subscriptions, and effect dispatch) used across D2's owned save, close, and
//! rename modules.

use std::path::{Path, PathBuf};

use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::recovery_store::{
    RecoveryStore, RecoveryStoreOptions, SharedRecoveryState, create_recovery_store,
};
use shell_contract::hosts::{
    Contents, DialogsHost, FileDialog, MessageBox, MessageBoxAnswer, OwnedEffectsHost,
};
use shell_contract::ipc::{
    NativeExistingDocumentBinding, NativeRequestOwner, NativeSaveDestination,
    NativeSaveRevisionSnapshot, RecoverySeedReceipt,
};
use shell_contract::runtime::{CancelSubscription, CancelToken, RendererGeneration, Services};
use shell_contract::{IpcValue, ViewId, WindowId};

/// Either a renderer-owned request or a native existing-document binding.
#[derive(Clone)]
pub(crate) enum SaveAuthority {
    Renderer(NativeRequestOwner),
    Native(NativeExistingDocumentBinding),
}

/// Destination picked by a save dialog: plain path for renderer saves or
/// validated `NativeSaveDestination` for native saves.
pub(crate) enum PickedDestination {
    Renderer(PathBuf),
    Native(NativeSaveDestination),
}

impl PickedDestination {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Renderer(path) => path,
            Self::Native(selection) => selection.path(),
        }
    }
}

/// Whether `owner` has an active renderer generation and uncancelled loss token.
pub(crate) fn owner_is_live(owner: &NativeRequestOwner) -> bool {
    owner
        .context
        .renderer()
        .is_some_and(RendererGeneration::is_active)
        && owner.loss_token().is_some_and(|loss| !loss.is_cancelled())
}

/// Subscribe every token in `tokens` to cancel `target`.
pub(crate) fn subscribe_losses(
    tokens: impl IntoIterator<Item = CancelToken>,
    target: &CancelToken,
) -> Vec<CancelSubscription> {
    tokens
        .into_iter()
        .map(|token| {
            let target = target.clone();
            token.on_cancel(move || target.cancel())
        })
        .collect()
}

pub(crate) fn node_error(message: String) -> NodeError {
    NodeError {
        code: None,
        message,
    }
}

pub(crate) fn lock_unpoisoned<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn owned_effects(services: &Services, msg: &str) -> Result<OwnedEffectsHost, String> {
    services
        .hosts
        .get::<OwnedEffectsHost>()
        .cloned()
        .ok_or_else(|| msg.to_owned())
}

/// Build the standard 3-button unsaved-changes close prompt.
pub(crate) fn close_unsaved_box(
    message: String,
    detail: String,
    save: String,
    dont_save: String,
    cancel: String,
) -> MessageBox {
    MessageBox {
        kind: Some("warning".into()),
        message,
        detail: Some(detail),
        buttons: vec![save, dont_save, cancel],
        default_id: Some(0),
        cancel_id: Some(2),
        ..Default::default()
    }
}

/// Capture the current renderer generation and native owner for `view`.
pub(crate) fn capture_view_owner(
    services: &Services,
    effects: &OwnedEffectsHost,
    view: ViewId,
    unavailable_msg: &str,
) -> Result<NativeRequestOwner, String> {
    let generation = services
        .views
        .renderer_generation(view)
        .ok_or_else(|| unavailable_msg.to_owned())?;
    effects.capture_owner(view, &generation)
}

/// Run `action` with a `RecoveryStore` bound to `(user_data, now, shared)`.
pub(crate) fn with_recovery_store<R>(
    user_data: &str,
    now: f64,
    shared: &SharedRecoveryState,
    action: impl FnOnce(&RecoveryStore<'_>) -> R,
) -> R {
    let dir = || user_data.to_owned();
    let clock = || now;
    let uuid = jscompat::random_uuid;
    let store = create_recovery_store(
        RecoveryStoreOptions {
            user_data_dir: &dir,
            now_ms: &clock,
            random_uuid: &uuid,
        },
        shared,
    );
    action(&store)
}

/// Try locking `shared` without blocking, then run `action` with a `RecoveryStore`.
pub(crate) fn try_with_recovery_store<R>(
    shared: &std::sync::Mutex<SharedRecoveryState>,
    user_data: &str,
    now: f64,
    action: impl FnOnce(&RecoveryStore<'_>) -> R,
) -> Option<R> {
    let guard = match shared.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    Some(with_recovery_store(user_data, now, &guard, action))
}

impl SaveAuthority {
    pub(crate) fn origin(&self) -> Option<&NativeRequestOwner> {
        match self {
            Self::Renderer(origin) => Some(origin),
            Self::Native(_) => None,
        }
    }

    pub(crate) fn native_binding(&self) -> Option<&NativeExistingDocumentBinding> {
        match self {
            Self::Native(binding) => Some(binding),
            Self::Renderer(_) => None,
        }
    }

    pub(crate) fn loss_token(&self) -> Option<CancelToken> {
        match self {
            Self::Renderer(origin) => origin.loss_token(),
            Self::Native(binding) => Some(binding.operation().loss_token()),
        }
    }

    pub(crate) fn loss_tokens(&self) -> Vec<CancelToken> {
        match self {
            Self::Renderer(origin) => origin.loss_token().into_iter().collect(),
            Self::Native(binding) => {
                let op = binding.operation();
                vec![op.loss_token(), op.cancel().clone(), op.shutdown().clone()]
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_effect(
        &self,
        effects: &OwnedEffectsHost,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        extra: &[&CancelToken],
        action: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        match self {
            Self::Renderer(origin) => effects.with_owned_effect_many_extra(
                origin,
                participants,
                cancel,
                pending,
                extra,
                action,
            ),
            Self::Native(binding) => effects.with_existing_document_save_effect_extra(
                binding,
                participants,
                cancel,
                pending,
                extra,
                action,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_same_origin(
        &self,
        effects: &OwnedEffectsHost,
        destination: &NativeRequestOwner,
        actual: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        extra: &[&CancelToken],
        action: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        match self {
            Self::Renderer(_) => effects.with_same_native_origin_effect(
                destination,
                actual,
                participants,
                cancel,
                pending,
                extra,
                action,
            ),
            Self::Native(binding) => effects.with_existing_document_same_origin_effect(
                binding,
                actual,
                participants,
                cancel,
                pending,
                extra,
                action,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit(
        &self,
        effects: &OwnedEffectsHost,
        participants: &[NativeRequestOwner],
        recipient_index: usize,
        cancel: &CancelToken,
        pending: &CancelToken,
        extra: &[&CancelToken],
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        match self {
            Self::Renderer(origin) => effects.emit_owned_many_extra(
                origin,
                participants,
                recipient_index,
                cancel,
                pending,
                extra,
                channel,
                args,
            ),
            Self::Native(binding) => effects.emit_existing_document_save_many_extra(
                binding,
                participants,
                recipient_index,
                cancel,
                pending,
                extra,
                channel,
                args,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn message(
        &self,
        dialogs: &DialogsHost,
        parent: Option<WindowId>,
        options: MessageBox,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        done: Box<dyn FnOnce(Result<MessageBoxAnswer, String>) + Send>,
    ) {
        match self {
            Self::Renderer(origin) => dialogs.message_owned(
                parent,
                options,
                origin.clone(),
                destination.clone(),
                cancel.clone(),
                pending.clone(),
                done,
            ),
            Self::Native(binding) => dialogs.message_existing_document(
                parent,
                options,
                binding.clone(),
                participants.to_vec(),
                cancel.clone(),
                pending.clone(),
                additional.to_vec(),
                done,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_dialog(
        &self,
        dialogs: &DialogsHost,
        parent: Option<WindowId>,
        options: FileDialog,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        done: Box<dyn FnOnce(Result<Option<PickedDestination>, String>) + Send>,
    ) {
        match self {
            Self::Renderer(origin) => dialogs.save_owned(
                parent,
                options,
                origin.clone(),
                destination.clone(),
                cancel.clone(),
                pending.clone(),
                Box::new(move |result| {
                    done(result.map(|path| path.map(PickedDestination::Renderer)))
                }),
            ),
            Self::Native(binding) => dialogs.save_existing_document(
                parent,
                options,
                binding.clone(),
                participants.to_vec(),
                cancel.clone(),
                pending.clone(),
                additional.to_vec(),
                Box::new(move |result| {
                    done(result.map(|dest| dest.map(PickedDestination::Native)))
                }),
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn message_many_extra(
        &self,
        dialogs: &DialogsHost,
        parent: Option<WindowId>,
        options: MessageBox,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        done: Box<dyn FnOnce(Result<MessageBoxAnswer, String>) + Send>,
    ) {
        match self {
            Self::Renderer(origin) => dialogs.message_owned_many_extra(
                parent,
                options,
                origin.clone(),
                participants,
                cancel,
                pending,
                additional,
                done,
            ),
            Self::Native(binding) => dialogs.message_existing_document(
                parent,
                options,
                binding.clone(),
                participants,
                cancel,
                pending,
                additional,
                done,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_dialog_many_extra(
        &self,
        dialogs: &DialogsHost,
        parent: Option<WindowId>,
        options: FileDialog,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        done: Box<dyn FnOnce(Result<Option<PickedDestination>, String>) + Send>,
    ) {
        match self {
            Self::Renderer(origin) => dialogs.save_owned_many_extra(
                parent,
                options,
                origin.clone(),
                participants,
                cancel,
                pending,
                additional,
                Box::new(move |result| done(result.map(|p| p.map(PickedDestination::Renderer)))),
            ),
            Self::Native(binding) => dialogs.save_existing_document(
                parent,
                options,
                binding.clone(),
                participants,
                cancel,
                pending,
                additional,
                Box::new(move |result| done(result.map(|d| d.map(PickedDestination::Native)))),
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn print_to_pdf(
        &self,
        contents: &dyn Contents,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        options: IpcValue,
    ) -> Result<Vec<u8>, String> {
        match self {
            Self::Renderer(origin) => contents.print_to_pdf_owned_many_extra(
                origin,
                destination,
                participants,
                cancel,
                pending,
                additional,
                options,
            ),
            Self::Native(binding) => contents.print_to_pdf_existing_document(
                binding,
                participants,
                cancel,
                pending,
                additional,
                options,
            ),
        }
    }
}

/// Authority for an owned rename across renderer, native-save-revision, and
/// recovery-open flows.
#[derive(Clone)]
pub(crate) enum RenameAuthority {
    Owned(NativeRequestOwner),
    Native(NativeSaveRevisionSnapshot, PathBuf),
    Recovery {
        receipt: RecoverySeedReceipt,
        receiver: NativeRequestOwner,
    },
}

/// Captured rename authority scope with effect admission and event emission.
#[derive(Clone)]
pub(crate) struct RenameScope {
    pub(crate) authority: RenameAuthority,
    pub(crate) participants: Vec<NativeRequestOwner>,
    pub(crate) cancel: CancelToken,
    pub(crate) pending: CancelToken,
    pub(crate) additional: Vec<CancelToken>,
    pub(crate) effects: OwnedEffectsHost,
}

impl RenameScope {
    pub(crate) fn admit(
        &self,
        path_changed_msg: &str,
        action: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut used = false;
        let mut admitted = || {
            if let RenameAuthority::Native(snapshot, expected) = &self.authority
                && snapshot.selection().path() != expected.as_path()
            {
                return Err(path_changed_msg.to_owned());
            }
            if used {
                return Err("The rename effect was already consumed".into());
            }
            used = true;
            action()
        };
        let extra: Vec<_> = self.additional.iter().collect();
        match &self.authority {
            RenameAuthority::Owned(origin) => self.effects.with_owned_effect_many_extra(
                origin,
                &self.participants,
                &self.cancel,
                &self.pending,
                &extra,
                &mut admitted,
            )?,
            RenameAuthority::Native(snapshot, _) => {
                self.effects.with_native_save_revision_snapshot_effect(
                    snapshot,
                    &self.participants,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    &mut admitted,
                )?
            }
            RenameAuthority::Recovery { receipt, receiver } => {
                self.effects.with_recovery_open_effect_many_extra(
                    receipt,
                    receiver,
                    &self.participants,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    &mut admitted,
                )?
            }
        }
        if used {
            Ok(())
        } else {
            Err("The native rename effect did not execute".into())
        }
    }

    pub(crate) fn effect<T>(
        &self,
        path_changed_msg: &str,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let mut action = Some(action);
        let mut output = None;
        self.admit(path_changed_msg, &mut || {
            let run = action
                .take()
                .ok_or("The rename effect was already consumed")?;
            output = Some(run()?);
            Ok(())
        })?;
        output.ok_or_else(|| "The native rename effect did not execute".into())
    }

    pub(crate) fn check(&self, path_changed_msg: &str) -> Result<(), String> {
        self.effect(path_changed_msg, || Ok(()))
    }

    pub(crate) fn emit(
        &self,
        path_changed_msg: &str,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        self.emit_to(0, path_changed_msg, channel, args)
    }

    pub(crate) fn emit_to(
        &self,
        recipient_index: usize,
        path_changed_msg: &str,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        let extra: Vec<_> = self.additional.iter().collect();
        match &self.authority {
            RenameAuthority::Owned(origin) => self.effects.emit_owned_many_extra(
                origin,
                &self.participants,
                recipient_index,
                &self.cancel,
                &self.pending,
                &extra,
                channel,
                args,
            ),
            RenameAuthority::Native(snapshot, expected)
                if snapshot.selection().path() == expected.as_path() =>
            {
                self.effects.emit_native_save_revision_snapshot(
                    snapshot,
                    &self.participants,
                    recipient_index,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    channel,
                    args,
                )
            }
            RenameAuthority::Native(_, _) => Err(path_changed_msg.to_owned()),
            RenameAuthority::Recovery { receipt, receiver } => {
                self.effects.emit_recovery_open_many(
                    receipt,
                    receiver,
                    &self.participants,
                    recipient_index,
                    &self.cancel,
                    &self.pending,
                    channel,
                    args,
                )
            }
        }
    }

    pub(crate) fn post_ui(
        &self,
        action: Box<dyn FnMut() -> Result<(), String> + Send>,
        done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        match &self.authority {
            RenameAuthority::Owned(origin) => self.effects.post_ui_owned_many_extra(
                origin.clone(),
                self.participants.clone(),
                self.cancel.clone(),
                self.pending.clone(),
                self.additional.clone(),
                action,
                done,
            ),
            RenameAuthority::Native(snapshot, _) => {
                self.effects.post_ui_native_save_revision_snapshot(
                    snapshot.clone(),
                    self.participants.clone(),
                    self.cancel.clone(),
                    self.pending.clone(),
                    self.additional.clone(),
                    action,
                    done,
                )
            }
            RenameAuthority::Recovery { receipt, receiver } => {
                self.effects.post_ui_recovery_open_many(
                    receipt.clone(),
                    receiver.clone(),
                    self.participants.clone(),
                    self.cancel.clone(),
                    self.pending.clone(),
                    action,
                    done,
                )
            }
        }
    }

    pub(crate) fn admit_file(
        &self,
        code: Option<&'static str>,
        path_changed_msg: &str,
        action: &mut dyn FnMut(),
    ) -> Result<(), NodeError> {
        self.admit(path_changed_msg, &mut || {
            action();
            Ok(())
        })
        .map_err(|message| NodeError { code, message })
    }

    pub(crate) fn admit_file_result(
        &self,
        path_changed_msg: &str,
        action: &mut dyn FnMut() -> Result<(), NodeError>,
    ) -> Result<(), NodeError> {
        let mut result = None;
        self.admit(path_changed_msg, &mut || {
            result = Some(action());
            Ok(())
        })
        .map_err(node_error)?;
        result.unwrap_or_else(|| Err(node_error("native rename effect was not admitted".into())))
    }
}
