use std::path::Path;
use std::sync::Arc;

use shell_contract::editors::SaveMode;
use shell_contract::ipc::{
    CallContext, NativeEditorCommand, NativeExistingDocumentBinding, NativeInvocationSelection,
    NativeRequestOwner, NativeSaveDestination, NativeSaveSelection, NativeSavedInput,
    SavedPublication,
};
use shell_contract::runtime::{CancelSubscription, CancelToken, RendererGeneration, Services};
use shell_contract::{IpcError, Surface, ViewId};

use crate::staged::StagedOutput;
use crate::value::thrown;

/// A committed publication and the exact bytes its descriptor wrote.
pub(crate) type PublishedOutput = (SavedPublication, NativeSavedInput);

#[derive(Clone)]
pub(crate) enum SaveAuthority {
    Renderer(NativeRequestOwner),
    Native(NativeExistingDocumentBinding),
}

/// A native selection must retain its operation-bound destination through commit.
pub(crate) enum SaveDestination {
    Renderer(std::path::PathBuf),
    Native(shell_contract::ipc::NativeSaveDestination),
}

impl SaveDestination {
    pub fn path(&self) -> &std::path::Path {
        match self {
            Self::Renderer(path) => path,
            Self::Native(destination) => destination.path(),
        }
    }
}

impl SaveAuthority {
    pub fn renderer(&self) -> Result<&NativeRequestOwner, IpcError> {
        match self {
            Self::Renderer(owner) => Ok(owner),
            Self::Native(_) => Err(thrown("This save is owned by a native operation")),
        }
    }

    pub fn loss_token(&self) -> Option<CancelToken> {
        match self {
            Self::Renderer(owner) => owner.loss_token(),
            Self::Native(binding) => Some(binding.operation().loss_token()),
        }
    }
}
enum ActiveAuthority<'a> {
    Renderer(&'a NativeRequestOwner),
    Revision(&'a shell_contract::ipc::NativeSaveRevisionSnapshot),
    Binding(&'a NativeExistingDocumentBinding),
}

macro_rules! by_authority {
    ($self:expr, $target:expr,
     renderer: $r_method:ident($($r_pre:expr),*; $r_auth:expr; $($r_post:expr),*),
     revision: $v_method:ident($($v_pre:expr),*; $v_auth:expr; $($v_post:expr),*),
     binding: $b_method:ident($($b_pre:expr),*; $b_auth:expr; $($b_post:expr),*) $(,)?) => {
        match $self.active() {
            ActiveAuthority::Renderer(origin) => {
                let auth = $r_auth(origin);
                $target.$r_method($($r_pre,)* auth $(, $r_post)*)
            }
            ActiveAuthority::Revision(snapshot) => {
                let auth = $v_auth(snapshot);
                $target.$v_method($($v_pre,)* auth $(, $v_post)*)
            }
            ActiveAuthority::Binding(binding) => {
                let auth = $b_auth(binding);
                $target.$b_method($($b_pre,)* auth $(, $b_post)*)
            }
        }
    };
}

/// Origin authority and the destination document are independent lifetimes.
#[derive(Clone)]
pub(crate) struct OwnedSave {
    pub authority: SaveAuthority,
    pub destination: NativeRequestOwner,
    pub cancel: CancelToken,
    pub document: RendererGeneration,
    pub pending: CancelToken,
    pub additional: Vec<CancelToken>,
    pub callback_owner: Option<NativeRequestOwner>,
    pub prior_callback_owners: Vec<NativeRequestOwner>,
    pub revision: Option<shell_contract::ipc::NativeSaveRevisionAuthority>,
    pub revision_snapshot: Option<shell_contract::ipc::NativeSaveRevisionSnapshot>,
    pub effects: shell_contract::hosts::OwnedEffectsHost,
}

impl OwnedSave {
    pub fn new(
        origin: NativeRequestOwner,
        mut destination: NativeRequestOwner,
        cancel: CancelToken,
        document: RendererGeneration,
        effects: shell_contract::hosts::OwnedEffectsHost,
    ) -> Result<Self, IpcError> {
        if destination
            .context
            .document_lease()
            .is_some_and(|captured| !captured.same_generation(&document))
        {
            return Err(thrown("The captured destination document was replaced"));
        }
        destination.context = destination.context.with_document_lease(document.clone());
        let request = Self {
            authority: SaveAuthority::Renderer(origin),
            destination,
            cancel,
            document,
            pending: CancelToken::default(),
            additional: Vec::new(),
            callback_owner: None,
            prior_callback_owners: Vec::new(),
            revision: None,
            revision_snapshot: None,
            effects,
        };
        request.check()?;
        Ok(request)
    }

    pub fn new_native(
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        document: RendererGeneration,
        effects: shell_contract::hosts::OwnedEffectsHost,
    ) -> Result<Self, IpcError> {
        let destination = binding.owner().clone();
        if !destination
            .context
            .document_lease()
            .is_some_and(|captured| captured.same_generation(&document))
        {
            return Err(thrown("The captured destination document was replaced"));
        }
        let request = Self {
            authority: SaveAuthority::Native(binding),
            destination,
            cancel,
            document,
            pending,
            additional: Vec::new(),
            callback_owner: None,
            prior_callback_owners: Vec::new(),
            revision: None,
            revision_snapshot: None,
            effects,
        };
        request.check()?;
        Ok(request)
    }

    /// Verify that a native save command matches `(surface, view, mode, path)`.
    pub fn check_native_save_selection(
        binding: &NativeExistingDocumentBinding,
        surface: Surface,
        view: ViewId,
        mode: SaveMode,
        path: Option<&Path>,
        mismatch_err: &str,
    ) -> Result<(), IpcError> {
        let valid = match (binding.operation().selection(), path) {
            (
                NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
                    surface: s,
                    view: selected,
                    selection: NativeSaveSelection::Mode(selected_mode),
                }),
                None,
            ) => *s == surface && *selected == view && *selected_mode == mode,
            (
                NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
                    surface: s,
                    view: selected,
                    selection: NativeSaveSelection::ExactPath(selected_path),
                }),
                Some(path),
            ) => *s == surface && *selected == view && selected_path == path,
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(thrown(mismatch_err))
        }
    }

    /// Subscribe every loss token of this save scope to run `on_loss` on the core thread.
    pub fn watch_losses(
        &self,
        services: &Services,
        owns_pending: bool,
        on_loss: impl Fn() + Send + Sync + 'static,
    ) -> Vec<CancelSubscription> {
        let mut losses = vec![self.cancel.clone(), self.document.loss_token()];
        if let Some(loss) = self.authority.loss_token() {
            losses.push(loss);
        }
        for owner in self.participants(&[]) {
            if let Some(loss) = owner.loss_token() {
                losses.push(loss);
            }
        }
        let on_loss = Arc::new(on_loss);
        losses
            .into_iter()
            .map(|loss| {
                let pending = self.pending.clone();
                let core = services.core.clone();
                let on_loss = on_loss.clone();
                loss.on_cancel(move || {
                    if owns_pending {
                        pending.cancel();
                    }
                    core.post(Box::new(move || on_loss()));
                })
            })
            .collect()
    }

    /// Resolve a `NativeSaveDestination` from an existing-document native binding for `path`.
    pub fn select_native_destination(
        &self,
        path: &str,
        current_matches: impl FnOnce() -> bool,
        replaced_err: &str,
        missing_err: &str,
    ) -> Result<Option<NativeSaveDestination>, IpcError> {
        let SaveAuthority::Native(binding) = &self.authority else {
            return Ok(None);
        };
        self.effect(|| match binding.operation().selection() {
            NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
                selection: NativeSaveSelection::ExactPath(_),
                ..
            }) => NativeSaveDestination::from_exact_selection(binding.clone()).map_err(thrown),
            NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
                selection: NativeSaveSelection::Mode(SaveMode::Save),
                ..
            }) => {
                if !current_matches() {
                    return Err(thrown(replaced_err));
                }
                NativeSaveDestination::from_current_document(binding.clone(), path.into())
                    .map_err(thrown)
            }
            _ => Err(thrown(missing_err)),
        })
        .map(Some)
    }

    pub fn retain_native_selection(
        &mut self,
        selection: &shell_contract::ipc::NativeSaveDestination,
    ) -> Result<(), IpcError> {
        if !matches!(&self.authority, SaveAuthority::Native(binding) if selection.matches_binding(binding))
        {
            return Err(thrown("The selected destination belongs to another save"));
        }
        if self.revision.is_some() {
            return Err(thrown("The native save destination was already selected"));
        }
        self.effect(|| Ok(()))?;
        let revision = shell_contract::ipc::NativeSaveRevisionAuthority::new(
            selection.clone(),
            vec![self.destination.clone()],
        );
        self.revision_snapshot = Some(revision.snapshot().map_err(thrown)?);
        self.revision = Some(revision);
        Ok(())
    }

    pub fn apply_revision_receipt(
        &mut self,
        receipt: &shell_contract::ipc::NativeSaveRevisionReceipt,
    ) -> Result<(), IpcError> {
        let previous = self
            .revision_snapshot
            .as_ref()
            .ok_or_else(|| thrown("The native save revision is unavailable"))?;
        if !receipt.succeeds(previous) || !matches!(&self.authority, SaveAuthority::Native(_)) {
            return Err(thrown(
                "The native save revision does not follow this operation",
            ));
        }
        let renew = |owner: &NativeRequestOwner| {
            receipt
                .renewed_owner(owner)
                .cloned()
                .unwrap_or_else(|| owner.clone())
        };
        let destination = renew(&self.destination);
        let callback_owner = self.callback_owner.as_ref().map(&renew);
        let prior_callback_owners = self.prior_callback_owners.iter().map(&renew).collect();
        let snapshot = receipt.snapshot().clone();
        self.authority = SaveAuthority::Native(snapshot.selection().binding().clone());
        self.destination = destination;
        self.callback_owner = callback_owner;
        self.prior_callback_owners = prior_callback_owners;
        self.revision_snapshot = Some(snapshot);
        Ok(())
    }

    fn active(&self) -> ActiveAuthority<'_> {
        match (&self.authority, &self.revision_snapshot) {
            (SaveAuthority::Renderer(origin), _) => ActiveAuthority::Renderer(origin),
            (SaveAuthority::Native(_), Some(snapshot)) => ActiveAuthority::Revision(snapshot),
            (SaveAuthority::Native(binding), None) => ActiveAuthority::Binding(binding),
        }
    }

    pub fn capture_callback(&self, cx: &CallContext) -> Result<Self, IpcError> {
        self.validate_sender(cx)?;
        let actual = NativeRequestOwner {
            view: cx.sender.view,
            context: cx
                .native
                .clone()
                .ok_or_else(|| thrown("The save callback has no native authority"))?,
        };
        let mut additional = self.additional.clone();
        additional.push(cx.cancel.clone());
        let refs = additional.iter().collect::<Vec<_>>();
        let participants = self.participants(&[]);
        let mut admitted = || Ok(());
        by_authority!(
            self,
            self.effects,
            renderer: with_same_native_origin_effect(; |_| &self.destination; &actual, &participants, &self.cancel, &self.pending, &refs, &mut admitted),
            revision: with_native_save_revision_same_origin_effect(; |s| s; &actual, &participants, &self.cancel, &self.pending, &refs, &mut admitted),
            binding: with_existing_document_same_origin_effect(; |b| b; &actual, &participants, &self.cancel, &self.pending, &refs, &mut admitted),
        )
        .map_err(thrown)?;
        let mut captured = self.clone();
        if let Some(previous) = captured.callback_owner.take() {
            captured.prior_callback_owners.push(previous);
        }
        captured.additional = additional;
        captured.callback_owner = Some(actual);
        Ok(captured)
    }

    pub fn participants(&self, participants: &[NativeRequestOwner]) -> Vec<NativeRequestOwner> {
        let mut targets = participants.to_vec();
        targets.push(self.destination.clone());
        targets.extend(self.prior_callback_owners.iter().cloned());
        if let Some(owner) = &self.callback_owner {
            targets.push(owner.clone());
        }
        targets
    }

    /// The destination a native save retained, if it has selected one.
    pub fn native_selection(&self) -> Option<&NativeSaveDestination> {
        self.revision_snapshot
            .as_ref()
            .map(shell_contract::ipc::NativeSaveRevisionSnapshot::selection)
    }

    /// Publishes a staged output on the core turn. A native authority validates
    /// inside the shell's publication admission; a renderer authority has no
    /// validating variant, so `validate` runs on the same core turn immediately
    /// before the admitted publication, with nothing able to interleave.
    pub fn publish_staged(
        &self,
        selection: Option<&NativeSaveDestination>,
        mut staged: StagedOutput,
        validate: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<PublishedOutput, IpcError> {
        self.check()?;
        let commit = staged.take_ipc()?;
        let path = commit.path().to_owned();
        let result = match (&self.authority, selection) {
            (SaveAuthority::Renderer(origin), None) => {
                if let Err(error) = validate() {
                    staged.restore(commit);
                    return Err(thrown(error));
                }
                let mut callbacks = self.prior_callback_owners.clone();
                callbacks.extend(self.callback_owner.clone());
                self.effects.publish_owned_staged_write(
                    origin,
                    &self.destination,
                    &callbacks,
                    &self.cancel,
                    &self.pending,
                    &self.additional,
                    &path,
                    commit,
                )
            }
            (SaveAuthority::Native(binding), Some(selection))
                if selection.matches_binding(binding) && selection.path() == path =>
            {
                self.effects.publish_native_staged_write_validated(
                    selection,
                    &self.participants(&[]),
                    &self.cancel,
                    &self.pending,
                    &self.additional,
                    commit,
                    validate,
                )
            }
            _ => {
                staged.restore(commit);
                return Err(thrown(
                    "The output destination does not match its save authority",
                ));
            }
        };
        staged.conclude_ipc(result)
    }

    /// Worker-side await. Native UI admission releases every gate before action.
    pub fn ui_effect(
        &self,
        action: Box<dyn FnOnce() -> Result<(), String> + Send>,
    ) -> Result<(), IpcError> {
        self.check()?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let done = Box::new(move |result| {
            let _ = tx.send(result);
        });
        let targets = self.participants(&[]);
        by_authority!(
            self,
            self.effects,
            renderer: post_ui_owned_many_extra(; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), action, done),
            revision: post_ui_native_save_revision_snapshot(; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), action, done),
            binding: post_ui_existing_document_save_extra(; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), action, done),
        );
        rx.recv()
            .map_err(|_| thrown("The owned native UI action did not complete"))?
            .map_err(thrown)?;
        self.check()
    }

    pub fn effect_many<T>(
        &self,
        participants: &[NativeRequestOwner],
        effect: impl FnOnce() -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let targets = self.participants(participants);
        let additional = self.additional.iter().collect::<Vec<_>>();
        self.effect_admitted(
            |run| {
                by_authority!(
                    self,
                    self.effects,
                    renderer: with_owned_effect_many_extra(; |o| o; &targets, &self.cancel, &self.pending, &additional, run),
                    revision: with_native_save_revision_snapshot_effect(; |s| s; &targets, &self.cancel, &self.pending, &additional, run),
                    binding: with_existing_document_save_effect_extra(; |b| b; &targets, &self.cancel, &self.pending, &additional, run),
                )
            },
            effect,
        )
    }

    pub fn effect_destination<T>(
        &self,
        destination: &shell_contract::ipc::NativeSaveDestination,
        path: &std::path::Path,
        effect: impl FnOnce() -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        if !matches!(&self.authority, SaveAuthority::Native(binding) if destination.matches_binding(binding))
        {
            return Err(thrown("The selected destination belongs to another save"));
        }
        let targets = self.participants(&[]);
        let additional = self.additional.iter().collect::<Vec<_>>();
        match &self.revision_snapshot {
            Some(snapshot) => {
                if snapshot.selection().path() != path || destination.path() != path {
                    return Err(thrown("The selected save destination changed"));
                }
                self.effect_admitted(
                    |run| {
                        self.effects.with_native_save_revision_snapshot_effect(
                            snapshot,
                            &targets,
                            &self.cancel,
                            &self.pending,
                            &additional,
                            run,
                        )
                    },
                    effect,
                )
            }
            None => self.effect_admitted(
                |run| {
                    self.effects.with_existing_document_destination_effect(
                        destination,
                        path,
                        &targets,
                        &self.cancel,
                        &self.pending,
                        &additional,
                        run,
                    )
                },
                effect,
            ),
        }
    }

    pub fn effect_invocation<T>(
        &self,
        document: &shell_contract::ipc::NativeInvocationDocument,
        participants: &[NativeRequestOwner],
        effect: impl FnOnce() -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let targets = self.participants(participants);
        let additional = self.additional.iter().collect::<Vec<_>>();
        let origin = self.authority.renderer()?;
        self.effect_admitted(
            |run| {
                self.effects.with_native_invocation_effect_extra(
                    document,
                    origin,
                    &targets,
                    &self.cancel,
                    &self.pending,
                    &additional,
                    run,
                )
            },
            effect,
        )
    }

    fn effect_admitted<T>(
        &self,
        admit: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
        effect: impl FnOnce() -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let mut effect = Some(effect);
        let mut output = None;
        let mut error = None;
        let admitted = admit(&mut || {
            self.check().map_err(|error| error.message)?;
            let run = effect
                .take()
                .ok_or_else(|| "The save effect was already committed".to_owned())?;
            match run() {
                Ok(value) => {
                    output = Some(value);
                    Ok(())
                }
                Err(failure) => {
                    let message = failure.message.clone();
                    error = Some(failure);
                    Err(message)
                }
            }
        });
        if let Some(error) = error {
            return Err(error);
        }
        admitted.map_err(thrown)?;
        output.ok_or_else(|| thrown("The native save effect did not run"))
    }

    pub fn effect<T>(&self, effect: impl FnOnce() -> Result<T, IpcError>) -> Result<T, IpcError> {
        self.effect_many(&[], effect)
    }

    pub fn emit(
        &self,
        destination: &NativeRequestOwner,
        channel: &str,
        args: Vec<shell_contract::IpcValue>,
    ) -> Result<(), IpcError> {
        self.emit_many(std::slice::from_ref(destination), 0, channel, args)
    }

    pub fn emit_many(
        &self,
        participants: &[NativeRequestOwner],
        target: usize,
        channel: &str,
        args: Vec<shell_contract::IpcValue>,
    ) -> Result<(), IpcError> {
        let targets = self.participants(participants);
        let additional = self.additional.iter().collect::<Vec<_>>();
        by_authority!(
            self,
            self.effects,
            renderer: emit_owned_many_extra(; |o| o; &targets, target, &self.cancel, &self.pending, &additional, channel, args),
            revision: emit_native_save_revision_snapshot(; |s| s; &targets, target, &self.cancel, &self.pending, &additional, channel, args),
            binding: emit_existing_document_save_many_extra(; |b| b; &targets, target, &self.cancel, &self.pending, &additional, channel, args),
        )
        .map_err(thrown)
    }

    pub fn save_dialog(
        &self,
        dialogs: &shell_contract::DialogsHost,
        parent: Option<shell_contract::WindowId>,
        options: shell_contract::hosts::FileDialog,
        done: Box<dyn FnOnce(Result<Option<SaveDestination>, String>) + Send>,
    ) {
        let targets = self.participants(&[]);
        match self.active() {
            ActiveAuthority::Renderer(origin) => dialogs.save_owned_many_extra(
                parent,
                options,
                origin.clone(),
                targets,
                self.cancel.clone(),
                self.pending.clone(),
                self.additional.clone(),
                Box::new(move |r| done(r.map(|p| p.map(SaveDestination::Renderer)))),
            ),
            ActiveAuthority::Revision(snapshot) => dialogs.save_existing_document_revision(
                parent,
                options,
                snapshot.clone(),
                targets,
                self.cancel.clone(),
                self.pending.clone(),
                self.additional.clone(),
                Box::new(move |r| done(r.map(|p| p.map(SaveDestination::Native)))),
            ),
            ActiveAuthority::Binding(binding) => dialogs.save_existing_document(
                parent,
                options,
                binding.clone(),
                targets,
                self.cancel.clone(),
                self.pending.clone(),
                self.additional.clone(),
                Box::new(move |r| done(r.map(|p| p.map(SaveDestination::Native)))),
            ),
        }
    }

    pub fn message_dialog(
        &self,
        dialogs: &shell_contract::DialogsHost,
        parent: Option<shell_contract::WindowId>,
        options: shell_contract::hosts::MessageBox,
        done: Box<dyn FnOnce(Result<shell_contract::hosts::MessageBoxAnswer, String>) + Send>,
    ) {
        let targets = self.participants(&[]);
        by_authority!(
            self,
            dialogs,
            renderer: message_owned_many_extra(parent, options; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), done),
            revision: message_existing_document_revision(parent, options; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), done),
            binding: message_existing_document(parent, options; Clone::clone; targets, self.cancel.clone(), self.pending.clone(), self.additional.clone(), done),
        );
    }

    pub fn check(&self) -> Result<(), IpcError> {
        if self.cancel.is_cancelled()
            || self.pending.is_cancelled()
            || self.additional.iter().any(CancelToken::is_cancelled)
        {
            return Err(thrown("The save request was cancelled"));
        }
        if !self.document.is_active() {
            return Err(thrown("The destination document was replaced"));
        }
        if let SaveAuthority::Native(binding) = &self.authority {
            let operation = binding.operation();
            if operation.loss_token().is_cancelled()
                || operation.cancel().is_cancelled()
                || operation.shutdown().is_cancelled()
            {
                return Err(thrown("The native save operation was released"));
            }
        }
        let renderer_origin = match &self.authority {
            SaveAuthority::Renderer(owner) => Some(owner),
            SaveAuthority::Native(_) => None,
        };
        for owner in renderer_origin
            .into_iter()
            .chain(std::iter::once(&self.destination))
        {
            let generation = owner
                .context
                .renderer()
                .ok_or_else(|| thrown("The save has no captured native renderer"))?;
            let loss = owner
                .loss_token()
                .ok_or_else(|| thrown("The native save owner lifetime is unavailable"))?;
            if !generation.is_active() || loss.is_cancelled() {
                return Err(thrown("The native save owner was released"));
            }
        }
        Ok(())
    }

    pub fn validate_sender(&self, cx: &CallContext) -> Result<(), IpcError> {
        self.check()?;
        let actual = cx.native.as_ref().and_then(|native| native.renderer());
        let expected = self.destination.context.renderer();
        if cx.sender.view != self.destination.view
            || !actual
                .zip(expected)
                .is_some_and(|(actual, expected)| actual.same_generation(expected))
        {
            return Err(thrown("The save response belongs to another renderer"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shell_contract::hosts::synthetic::SyntheticOwnedEffects;

    fn owner(view: u32, generation: RendererGeneration) -> NativeRequestOwner {
        NativeRequestOwner {
            view: shell_contract::ViewId(view),
            context: shell_contract::ipc::NativeContext::with_owner_loss(
                (),
                generation.clone(),
                generation.loss_token(),
            ),
        }
    }

    fn request() -> OwnedSave {
        OwnedSave::new(
            owner(1, RendererGeneration::new()),
            owner(2, RendererGeneration::new()),
            CancelToken::default(),
            RendererGeneration::new(),
            SyntheticOwnedEffects::standalone().0,
        )
        .unwrap()
    }

    #[test]
    fn origin_destination_document_and_cancellation_independently_prevent_commit() {
        for lost in 0..5 {
            let scope = request();
            match lost {
                0 => scope
                    .authority
                    .renderer()
                    .unwrap()
                    .context
                    .renderer()
                    .unwrap()
                    .revoke(),
                1 => scope.destination.context.renderer().unwrap().revoke(),
                2 => scope.document.revoke(),
                3 => scope.cancel.cancel(),
                _ => scope.pending.cancel(),
            }
            let mut writes = 0;
            assert!(
                scope
                    .effect(|| {
                        writes += 1;
                        Ok(())
                    })
                    .is_err()
            );
            assert_eq!(writes, 0);
        }
    }

    #[test]
    fn callback_cancellation_blocks_a_later_save_effect_without_cancelling_the_request() {
        let scope = request();
        let callback = CancelToken::default();
        let cx = CallContext {
            sender: shell_contract::ipc::Sender {
                view: scope.destination.view,
                window: shell_contract::WindowId(1),
                surface: shell_contract::Surface::Sheets,
            },
            request: None,
            cancel: callback.clone(),
            native: Some(scope.destination.context.clone()),
        };
        let captured = scope.capture_callback(&cx).unwrap();
        callback.cancel();
        let mut writes = 0;
        assert!(
            captured
                .effect(|| {
                    writes += 1;
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(writes, 0);
        assert!(!scope.pending.is_cancelled());
    }

    #[test]
    fn native_commit_preserves_effect_result_and_original_error() {
        let scope = request();
        assert_eq!(scope.effect(|| Ok(17)).unwrap(), 17);
        let failure = IpcError {
            name: Some("RangeError".into()),
            message: "original failure".into(),
        };
        assert_eq!(
            scope.effect::<()>(|| Err(failure.clone())).unwrap_err(),
            failure
        );
    }

    #[test]
    fn response_from_successor_renderer_cannot_claim_original_request() {
        let scope = request();
        let actual = owner(2, RendererGeneration::new());
        let cx = CallContext {
            sender: shell_contract::ipc::Sender {
                view: actual.view,
                window: shell_contract::WindowId(1),
                surface: shell_contract::Surface::Sheets,
            },
            request: None,
            cancel: CancelToken::default(),
            native: Some(actual.context),
        };
        assert!(scope.validate_sender(&cx).is_err());
        assert!(scope.check().is_ok());
    }
}
