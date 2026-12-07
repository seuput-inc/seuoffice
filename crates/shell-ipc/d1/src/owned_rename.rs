//! Unified rename authority and scope shared by Diagram, Mindmap, Sheets, and Slides.

use std::path::{Path, PathBuf};

use shell_contract::editors::Then;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{
    NativeExistingDocumentBinding, NativeRequestOwner, NativeSaveRevisionSnapshot,
    RecoveryAuthoritySnapshot, RecoverySeedReceipt,
};
use shell_contract::runtime::{CancelToken, Services};
use shell_contract::{IpcError, IpcValue};

use crate::value::thrown;

#[derive(Clone)]
pub(crate) enum RenameAuthority {
    Owned(NativeRequestOwner),
    Native(NativeExistingDocumentBinding),
    NativeRevision(NativeSaveRevisionSnapshot, PathBuf),
    Recovery {
        receipt: RecoverySeedReceipt,
        receiver: NativeRequestOwner,
    },
    RecoverySnapshot {
        receipt: RecoverySeedReceipt,
        snapshot: RecoveryAuthoritySnapshot,
        receiver: NativeRequestOwner,
    },
}

impl RenameAuthority {
    pub(crate) fn from_save(authority: &crate::owned_save::SaveAuthority) -> Self {
        match authority {
            crate::owned_save::SaveAuthority::Renderer(origin) => Self::Owned(origin.clone()),
            crate::owned_save::SaveAuthority::Native(binding) => Self::Native(binding.clone()),
        }
    }
}

pub(crate) fn utf8_pair<'a>(old: &'a Path, new: &'a Path) -> Result<(&'a str, &'a str), IpcError> {
    let old = old
        .to_str()
        .ok_or_else(|| thrown("The old path is not valid Unicode"))?;
    let new = new
        .to_str()
        .ok_or_else(|| thrown("The new path is not valid Unicode"))?;
    Ok((old, new))
}

pub(crate) fn require_saved(message: &'static str, then: Then<()>) -> Then<bool> {
    Box::new(move |saved| then(saved.and_then(|ok| if ok { Ok(()) } else { Err(thrown(message)) })))
}

pub(crate) enum EditorRenameKind<'a> {
    Owned(&'a NativeRequestOwner),
    ManyOwned(&'a NativeRequestOwner),
    ExistingDocument(
        &'a shell_contract::ipc::NativeSaveRevisionAuthority,
        &'a Path,
    ),
    Recovery(&'a RecoverySeedReceipt, &'a NativeRequestOwner),
}

impl EditorRenameKind<'_> {
    pub(crate) fn into_authority(
        self,
        snapshot_recovery: bool,
    ) -> Result<RenameAuthority, IpcError> {
        Ok(match self {
            Self::Owned(origin) | Self::ManyOwned(origin) => RenameAuthority::Owned(origin.clone()),
            Self::ExistingDocument(authority, expected_path) => RenameAuthority::NativeRevision(
                authority.snapshot().map_err(thrown)?,
                expected_path.to_path_buf(),
            ),
            Self::Recovery(receipt, receiver) if snapshot_recovery => {
                RenameAuthority::RecoverySnapshot {
                    receipt: receipt.clone(),
                    snapshot: receipt.target().authority_snapshot().map_err(thrown)?,
                    receiver: receiver.clone(),
                }
            }
            Self::Recovery(receipt, receiver) => RenameAuthority::Recovery {
                receipt: receipt.clone(),
                receiver: receiver.clone(),
            },
        })
    }
}

macro_rules! delegate_editor_renames {
    () => {
        fn file_renamed_owned(
            &self,
            view: shell_contract::ViewId,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
            origin: &shell_contract::ipc::NativeRequestOwner,
            destination: &shell_contract::ipc::NativeRequestOwner,
            cancel: &shell_contract::runtime::CancelToken,
            pending: &shell_contract::runtime::CancelToken,
            then: shell_contract::editors::Then<()>,
        ) {
            self.dispatch_rename(
                view,
                old_path,
                new_path,
                crate::owned_rename::EditorRenameKind::Owned(origin),
                destination,
                &[],
                cancel,
                pending,
                &[],
                then,
            );
        }

        fn file_renamed_many_owned_extra(
            &self,
            view: shell_contract::ViewId,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
            origin: &shell_contract::ipc::NativeRequestOwner,
            destination: &shell_contract::ipc::NativeRequestOwner,
            participants: &[shell_contract::ipc::NativeRequestOwner],
            cancel: &shell_contract::runtime::CancelToken,
            pending: &shell_contract::runtime::CancelToken,
            additional: &[shell_contract::runtime::CancelToken],
            then: shell_contract::editors::Then<()>,
        ) {
            self.dispatch_rename(
                view,
                old_path,
                new_path,
                crate::owned_rename::EditorRenameKind::ManyOwned(origin),
                destination,
                participants,
                cancel,
                pending,
                additional,
                then,
            );
        }

        fn file_renamed_existing_document(
            &self,
            view: shell_contract::ViewId,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
            authority: &shell_contract::ipc::NativeSaveRevisionAuthority,
            expected_path: &std::path::Path,
            destination: &shell_contract::ipc::NativeRequestOwner,
            participants: &[shell_contract::ipc::NativeRequestOwner],
            cancel: &shell_contract::runtime::CancelToken,
            pending: &shell_contract::runtime::CancelToken,
            additional: &[shell_contract::runtime::CancelToken],
            then: shell_contract::editors::Then<
                Option<shell_contract::ipc::NativeSaveRevisionReceipt>,
            >,
        ) {
            self.dispatch_rename(
                view,
                old_path,
                new_path,
                crate::owned_rename::EditorRenameKind::ExistingDocument(authority, expected_path),
                destination,
                participants,
                cancel,
                pending,
                additional,
                Box::new(move |result| then(result.map(|()| None))),
            );
        }

        fn file_renamed_recovery(
            &self,
            view: shell_contract::ViewId,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
            receipt: &shell_contract::ipc::RecoverySeedReceipt,
            receiver: &shell_contract::ipc::NativeRequestOwner,
            destination: &shell_contract::ipc::NativeRequestOwner,
            participants: &[shell_contract::ipc::NativeRequestOwner],
            cancel: &shell_contract::runtime::CancelToken,
            pending: &shell_contract::runtime::CancelToken,
            then: shell_contract::editors::Then<()>,
        ) {
            self.dispatch_rename(
                view,
                old_path,
                new_path,
                crate::owned_rename::EditorRenameKind::Recovery(receipt, receiver),
                destination,
                participants,
                cancel,
                pending,
                &[],
                then,
            );
        }
    };
}
pub(crate) use delegate_editor_renames;

#[derive(Clone)]
pub(crate) struct RenameScope {
    pub authority: RenameAuthority,
    /// `destinations[0]` is always the primary destination owner.
    pub destinations: Vec<NativeRequestOwner>,
    pub cancel: CancelToken,
    pub pending: CancelToken,
    pub additional: Vec<CancelToken>,
    pub effects: OwnedEffectsHost,
}

impl RenameScope {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        services: &Services,
        authority: RenameAuthority,
        destination: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
    ) -> Result<Self, IpcError> {
        let effects = services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| thrown("Native save effects are unavailable"))?;
        let mut destinations = Vec::with_capacity(participants.len() + 1);
        destinations.push(destination);
        destinations.extend_from_slice(participants);
        Ok(Self::with_effects(
            effects,
            authority,
            destinations,
            cancel,
            pending,
            additional,
        ))
    }

    pub(crate) fn with_effects(
        effects: OwnedEffectsHost,
        authority: RenameAuthority,
        destinations: Vec<NativeRequestOwner>,
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
    ) -> Self {
        Self {
            authority,
            destinations,
            cancel: cancel.clone(),
            pending: pending.clone(),
            additional: additional.to_vec(),
            effects,
        }
    }

    pub(crate) fn destination(&self) -> &NativeRequestOwner {
        &self.destinations[0]
    }

    pub(crate) fn effect<T>(
        &self,
        action: impl FnOnce() -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let mut action = Some(action);
        let mut output = None;
        let mut failure = None;
        let mut effect = || {
            if let RenameAuthority::NativeRevision(snapshot, expected) = &self.authority
                && snapshot.selection().path() != expected
            {
                return Err("The native save destination changed".into());
            }
            let run = action
                .take()
                .ok_or_else(|| "The rename effect was already consumed".to_owned())?;
            match run() {
                Ok(value) => {
                    output = Some(value);
                    Ok(())
                }
                Err(error) => {
                    let message = error.message.clone();
                    failure = Some(error);
                    Err(message)
                }
            }
        };
        let extra: Vec<_> = self.additional.iter().collect();
        let admitted = match &self.authority {
            RenameAuthority::Owned(origin) => self.effects.with_owned_effect_many_extra(
                origin,
                &self.destinations,
                &self.cancel,
                &self.pending,
                &extra,
                &mut effect,
            ),
            RenameAuthority::Native(binding) => {
                self.effects.with_existing_document_save_effect_extra(
                    binding,
                    &self.destinations,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    &mut effect,
                )
            }
            RenameAuthority::NativeRevision(snapshot, _) => {
                self.effects.with_native_save_revision_snapshot_effect(
                    snapshot,
                    &self.destinations,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    &mut effect,
                )
            }
            RenameAuthority::Recovery { receipt, receiver } => {
                self.effects.with_recovery_open_effect_many(
                    receipt,
                    receiver,
                    &self.destinations,
                    &self.cancel,
                    &self.pending,
                    &mut effect,
                )
            }
            RenameAuthority::RecoverySnapshot {
                receipt,
                snapshot,
                receiver,
            } => self.effects.with_recovery_open_snapshot(
                receipt,
                snapshot,
                receiver,
                &self.destinations,
                &self.cancel,
                &self.pending,
                &mut effect,
            ),
        };
        if let Some(error) = failure {
            return Err(error);
        }
        admitted.map_err(thrown)?;
        output.ok_or_else(|| thrown("The native rename effect did not run"))
    }

    pub(crate) fn check(&self) -> Result<(), IpcError> {
        self.effect(|| Ok(()))
    }

    pub(crate) fn emit(&self, channel: &str, args: Vec<IpcValue>) -> Result<(), IpcError> {
        let extra: Vec<_> = self.additional.iter().collect();
        match &self.authority {
            RenameAuthority::Owned(origin) => self.effects.emit_owned_many_extra(
                origin,
                &self.destinations,
                0,
                &self.cancel,
                &self.pending,
                &extra,
                channel,
                args,
            ),
            RenameAuthority::Native(binding) => {
                self.effects.emit_existing_document_save_many_extra(
                    binding,
                    &self.destinations,
                    0,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    channel,
                    args,
                )
            }
            RenameAuthority::NativeRevision(snapshot, expected)
                if snapshot.selection().path() == expected =>
            {
                self.effects.emit_native_save_revision_snapshot(
                    snapshot,
                    &self.destinations,
                    0,
                    &self.cancel,
                    &self.pending,
                    &extra,
                    channel,
                    args,
                )
            }
            RenameAuthority::NativeRevision(_, _) => {
                Err("The native save destination changed".into())
            }
            RenameAuthority::Recovery { receipt, receiver } => {
                self.effects.emit_recovery_open_many(
                    receipt,
                    receiver,
                    &self.destinations,
                    0,
                    &self.cancel,
                    &self.pending,
                    channel,
                    args,
                )
            }
            RenameAuthority::RecoverySnapshot {
                receipt,
                snapshot,
                receiver,
            } => self.effects.emit_recovery_open_snapshot(
                receipt,
                snapshot,
                receiver,
                &self.destinations,
                0,
                &self.cancel,
                &self.pending,
                channel,
                args,
            ),
        }
        .map_err(thrown)
    }
}
