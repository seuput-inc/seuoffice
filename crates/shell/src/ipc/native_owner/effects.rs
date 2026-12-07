use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;

use main_core::docs::byte_handoff::{
    AdmittedMediaRetirement, DeferredMediaLoss, MediaPermit, MediaPermitGatePlan, MediaViewLease,
    PreparedMediaCandidate,
};
use shell_contract::{
    IpcValue, ViewId,
    hosts::{
        DocsMediaStage, DocsMediaTransition, NativeSaveReloadHandoff, NativeSaveReloadReceipt,
        OwnedEffects, OwnedEffectsHost,
    },
    ipc::{
        AdmittedPdfReloadRetirement, AdmittedPdfRevisionRetirement, AdmittedPdfRevisionSet,
        CommandRecoveryConstraint, DeferredRecoverySettlement, NativeBrowserOwner,
        NativeEditorCommand, NativeExistingDocumentBinding, NativeInvocationDocument,
        NativeInvocationOperation, NativeInvocationPurpose, NativeInvocationSelection,
        NativeInvocationTarget, NativeRequestOwner, NativeSaveRevisionSnapshot,
        NativeSavedDocument, NativeSavedInput, NativeSavedPath, NativeSavedTarget,
        PdfDocumentGatePlan, PdfDocumentLease, PreparedNativeSaveRevision,
        PreparedRecoveryAuthorityRenewal, RecoveryAuthoritySnapshot, RecoveryOpenContext,
        RecoveryOpenTarget, RecoveryRequestConstraint, RecoverySeedReceipt, SavedPublication,
        StartupRecoveryConstraint,
    },
    runtime::{
        AdmittedDocumentRetirement, CancelToken, CancelTokenGatePlan, DocumentRetirementPlan,
        RendererGeneration, RendererGenerationGatePlan, Thread,
    },
};
use tauri::Manager;

use super::NativeOwnerAuthority;
use crate::{
    host::HostContext,
    native::{DocumentContext, DocumentGatePlan},
    views::{
        AssetLeaseGatePlan, NativeAssetAuthorization, SlidesViewLease, SlidesViewLeaseGatePlan,
    },
};

fn proof(owner: &NativeRequestOwner) -> Option<&NativeOwnerAuthority> {
    owner
        .context
        .authority_ref::<NativeOwnerAuthority>()
        .filter(|proof| proof.view == owner.view)
}

fn same_owner_origin(expected: &NativeRequestOwner, actual: &NativeRequestOwner) -> bool {
    expected.view == actual.view
        && proof(expected)
            .zip(proof(actual))
            .is_some_and(|(a, b)| a.origin == b.origin)
        && expected
            .context
            .renderer()
            .zip(actual.context.renderer())
            .is_some_and(|(a, b)| a.same_generation(b))
}

fn saved_docs_origin<'a>(
    document: &NativeSavedDocument,
    actual: &NativeRequestOwner,
    original: &'a NativeRequestOwner,
) -> Result<&'a NativeOwnerAuthority, String> {
    let registered = document.owner();
    let expected = proof(registered).ok_or("The registered saved document is unavailable.")?;
    let caller = proof(actual).ok_or("The calling renderer is unavailable.")?;
    let media = proof(original).ok_or("The captured Docs owner is unavailable.")?;
    let renderer = registered
        .context
        .renderer()
        .ok_or("The saved renderer is unavailable.")?;
    if actual.view != registered.view
        || original.view != registered.view
        || caller.origin != expected.origin
        || media.origin != expected.origin
        || !actual
            .context
            .renderer()
            .is_some_and(|v| v.same_generation(renderer))
        || !original
            .context
            .renderer()
            .is_some_and(|v| v.same_generation(renderer))
    {
        return Err("The saved Docs renderer does not match its registered origin.".into());
    }
    Ok(media)
}

#[cfg(test)]
struct DeferredDocumentRetirements([Option<CancelToken>; 2]);
#[cfg(test)]
impl Drop for DeferredDocumentRetirements {
    fn drop(&mut self) {
        for notification in &mut self.0 {
            if let Some(notification) = notification.take() {
                notification.cancel();
            }
        }
    }
}

struct DeferredSettlement(Option<DeferredRecoverySettlement>);
impl Drop for DeferredSettlement {
    fn drop(&mut self) {
        if let Some(notification) = self.0.take() {
            notification.notify();
        }
    }
}

struct DeferredPreparation(Option<CancelToken>);
impl Drop for DeferredPreparation {
    fn drop(&mut self) {
        if let Some(loss) = self.0.take() {
            loss.cancel();
        }
    }
}

macro_rules! gate_fns {
    ($(
        $(#[$meta:meta])*
        $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* $(,)?) -> Option<R> => $body:expr;
    )*) => {
        $(
            $(#[$meta])*
            $vis fn $name<R>($($arg: $ty),*) -> Option<R> { $body }
        )*
    };
}

macro_rules! ui_gate_fns {
    ($(
        $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* ; $action:ident) => $admit:expr;
    )*) => {
        $(
            $vis fn $name<R>(ui: &dyn Thread, $($arg: $ty,)* $action: impl FnOnce() -> R) -> Result<R, String> {
                if !ui.is_current() {
                    return Err("Native UI admission requires the UI thread.".into());
                }
                super::execute_accepted($admit)
            }
        )*
    };
}

gate_fns! {
    pub(crate) fn with_paired_effect(origin: &NativeRequestOwner, destination: &NativeRequestOwner, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_transition(origin, std::slice::from_ref(destination), cancel, pending, |_| effect());
    pub(crate) fn with_service_pair_effect(origin: &NativeRequestOwner, destination: &NativeRequestOwner, service: &DocumentContext, service_generation: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, std::slice::from_ref(destination), Some(service), &[service_generation], &[], cancel, pending, |_| effect());
    pub(crate) fn with_many_owner_transition(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce(&mut AdmittedDocumentRetirement<'_>) -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, destinations, None, &[], &[], cancel, pending, effect);
    pub(crate) fn with_many_owner_effect_extra(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, additional: &[&CancelToken], effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, destinations, None, &[], additional, cancel, pending, |_| effect());
    #[allow(clippy::too_many_arguments)]
    pub(super) fn with_many_owner_generations_transition(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], service: Option<&DocumentContext>, additional_generations: &[&RendererGeneration], additional_cancellation: &[&CancelToken], cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce(&mut AdmittedDocumentRetirement<'_>) -> R) -> Option<R>
        => with_many_owner_generations_media_transition(origin, destinations, service, additional_generations, additional_cancellation, cancel, pending, None, |r, _| effect(r));
    pub(crate) fn with_service_many_effect(origin: &NativeRequestOwner, participants: &[NativeRequestOwner], service: &DocumentContext, generation: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, participants, Some(service), &[generation], &[], cancel, pending, |_| effect());
    pub(crate) fn with_native_invocation_effect(target: &NativeInvocationTarget, owner: &NativeRequestOwner, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_native_invocation_fences(target, owner, &[], None, &[], &[], cancel, pending, effect);
    pub(crate) fn with_native_invocation_many_effect(target: &NativeInvocationTarget, owner: &NativeRequestOwner, participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_native_invocation_fences(target, owner, participants, None, &[], &[], cancel, pending, effect);
    pub(crate) fn with_service_native_invocation_effect(target: &NativeInvocationTarget, owner: &NativeRequestOwner, service: &DocumentContext, service_generation: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_native_invocation_fences(target, owner, &[], Some(service), &[service_generation], &[], cancel, pending, effect);
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_native_invocation_print_many_effect(target: &NativeInvocationTarget, owner: &NativeRequestOwner, participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, actor: &CancelToken, stop: &CancelToken, print_generation: &RendererGeneration, effect: impl FnOnce() -> R) -> Option<R>
        => with_native_invocation_fences(target, owner, participants, None, &[print_generation], &[actor, stop], cancel, pending, effect);
    pub(crate) fn with_recovery_seed_effect(target: &RecoveryOpenTarget, effect: impl FnOnce() -> R) -> Option<R>
        => with_recovery_pre_navigation_effect(target, None, None, None, effect);
    pub(crate) fn with_recovery_seed_snapshot(target: &RecoveryOpenTarget, snapshot: &RecoveryAuthoritySnapshot, effect: impl FnOnce() -> R) -> Option<R>
        => with_recovery_pre_navigation_snapshot(target, snapshot, None, None, None, effect);
    pub(crate) fn with_native_invocation_operation_effect(operation: &NativeInvocationOperation, origin: &NativeRequestOwner, participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, participants, None, &[operation.authority_generation()], &[operation.cancel(), operation.shutdown()], cancel, pending, |_| effect());
    pub(crate) fn with_existing_document_save_many_effect(binding: &NativeExistingDocumentBinding, participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, additional: &[&CancelToken], effect: impl FnOnce() -> R) -> Option<R>
        => with_existing_document_fences(binding, participants, None, None, None, additional, cancel, pending, effect);
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_existing_document_service_effect(binding: &NativeExistingDocumentBinding, participants: &[NativeRequestOwner], service: &DocumentContext, generation: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken, additional: &[&CancelToken], effect: impl FnOnce() -> R) -> Option<R>
        => with_existing_document_fences(binding, participants, Some(service), Some(generation), None, additional, cancel, pending, effect);
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_existing_document_print_effect(binding: &NativeExistingDocumentBinding, participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken, stop: &CancelToken, print_generation: &RendererGeneration, additional: &[&CancelToken], effect: impl FnOnce() -> R) -> Option<R>
        => with_existing_document_fences(binding, participants, None, Some(print_generation), Some(stop), additional, cancel, pending, effect);
    pub(crate) fn with_recovery_open_effect(receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner, cancel: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_recovery_open_service_effect(receipt, receiver, &[], None, None, cancel, None, effect);
    pub(crate) fn with_service_recovery_open_effect(receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner, service: &DocumentContext, service_generation: &RendererGeneration, cancel: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_recovery_open_service_effect(receipt, receiver, &[], Some(service), Some(service_generation), cancel, None, effect);
    #[allow(clippy::too_many_arguments)]
    fn with_recovery_open_service_effect(receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner, participants: &[NativeRequestOwner], service: Option<&DocumentContext>, service_generation: Option<&RendererGeneration>, cancel: &CancelToken, pending: Option<&CancelToken>, effect: impl FnOnce() -> R) -> Option<R>
        => with_recovery_open_service_effect_extra(receipt, receiver, participants, service, service_generation, cancel, pending, &[], effect);
    pub(crate) fn with_print_pair_effect(origin: &NativeRequestOwner, destination: &NativeRequestOwner, target_generation: &RendererGeneration, actor: &CancelToken, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, std::slice::from_ref(destination), None, &[target_generation], &[actor], cancel, pending, |_| effect());
    pub(crate) fn with_created_many_effect(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], created: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken, effect: impl FnOnce() -> R) -> Option<R>
        => with_many_owner_generations_transition(origin, destinations, None, &[created], &[], cancel, pending, |_| effect());
}

ui_gate_fns! {
    pub(crate) fn run_accepted_ui_many(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken; action)
        => with_many_owner_transition(origin, destinations, cancel, pending, |_| action);
    pub(crate) fn run_accepted_created_ui_many(origin: &NativeRequestOwner, destinations: &[NativeRequestOwner], created: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken; action)
        => with_created_many_effect(origin, destinations, created, cancel, pending, || action);
    pub(crate) fn run_accepted_ui_pair(origin: &NativeRequestOwner, destination: &NativeRequestOwner, cancel: &CancelToken, pending: &CancelToken; action)
        => with_paired_effect(origin, destination, cancel, pending, || action);
}

#[allow(clippy::too_many_arguments)]
fn with_optional_owners<R>(
    participants: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    extra_generations: &[&RendererGeneration],
    extra_cancellation: &[&CancelToken],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if let Some((origin, rest)) = participants.split_first() {
        with_many_owner_generations_transition(
            origin,
            rest,
            service,
            extra_generations,
            extra_cancellation,
            cancel,
            pending,
            |_| effect(),
        )
    } else {
        let mut generations =
            RendererGenerationGatePlan::from_generations(extra_generations.to_vec());
        let mut tokens = Vec::with_capacity(extra_cancellation.len() + 2);
        tokens.extend([cancel, pending]);
        tokens.extend_from_slice(extra_cancellation);
        let mut cancellation = CancelTokenGatePlan::from_tokens(tokens);
        let run = || {
            generations
                .with_active(|| cancellation.with_active(effect))
                .flatten()
        };
        match service {
            Some(service) => DocumentContext::with_live_all([Some(service)], run).flatten(),
            None => run(),
        }
    }
}

pub(super) struct PreparedOwnerTransition<'a> {
    native: Option<DocumentGatePlan<'a>>,
    assets: Option<AssetLeaseGatePlan<'a>>,
    generations: RendererGenerationGatePlan<'a>,
    retirement: DocumentRetirementPlan<'a>,
    slides: SlidesViewLeaseGatePlan<'a>,
    media: MediaPermitGatePlan<'a>,
    pdf: PdfDocumentGatePlan<'a>,
    cancellation: CancelTokenGatePlan<'a>,
}

/// Build the full canonical multi-category gate plan for an owner slice.
fn prepare_owner_plan<'a>(
    owners: &[&'a NativeRequestOwner],
    service: Option<&'a DocumentContext>,
    extra_generations: &[&'a RendererGeneration],
    extra_pdf: &[&'a PdfDocumentLease],
    extra_controls: &[&'a CancelToken],
) -> Result<PreparedOwnerTransition<'a>, String> {
    let proofs: Vec<_> = owners
        .iter()
        .copied()
        .map(proof)
        .collect::<Option<_>>()
        .ok_or("The native owner is unavailable.")?;
    let losses: Vec<_> = owners
        .iter()
        .copied()
        .map(|owner| owner.loss_token_ref())
        .collect::<Option<_>>()
        .ok_or("The owner lifetime is unavailable.")?;
    let mut native_tokens = Vec::with_capacity(proofs.len() + usize::from(service.is_some()));
    native_tokens.extend(proofs.iter().copied().map(|p| &p.origin));
    if let Some(service) = service {
        native_tokens.push(service);
    }
    let mut assets = Vec::with_capacity(owners.len());
    let mut generations = Vec::with_capacity(owners.len() * 2 + extra_generations.len());
    let mut documents = Vec::with_capacity(owners.len());
    let mut slides = Vec::with_capacity(owners.len());
    let mut media = Vec::with_capacity(owners.len());
    let mut pdf = Vec::with_capacity(extra_pdf.len() + owners.len() * 2);
    pdf.extend_from_slice(extra_pdf);
    for (owner, authority) in owners.iter().copied().zip(proofs.iter().copied()) {
        generations.push(
            owner
                .context
                .renderer()
                .ok_or("The renderer is unavailable.")?,
        );
        if let Some(document) = owner.context.document_lease() {
            generations.push(document);
            documents.push(document);
        }
        if authority.docs_bound && authority.docs_permit.is_none() {
            return Err("The Docs permit is unavailable.".into());
        }
        if let Some(permit) = authority.docs_permit.as_ref() {
            media.push(permit);
        }
        if let Some(asset) = owner.context.downcast_ref::<NativeAssetAuthorization>() {
            if asset.view != owner.view || !asset.matches_native_context(&authority.origin) {
                return Err("The asset owner changed.".into());
            }
            assets.push(asset);
        }
        if let Some(lease) = owner.context.downcast_ref::<SlidesViewLease>() {
            slides.push(lease);
        }
        if let Some(slot) = owner.pdf_document() {
            pdf.push(slot);
        }
        if let Some(revision) = owner.pdf_revision() {
            pdf.push(revision);
        }
    }
    generations.extend_from_slice(extra_generations);
    let generations = RendererGenerationGatePlan::from_generations(generations);
    let retirement = generations.prepare_retirement(&documents)?;
    let native = DocumentGatePlan::new(&native_tokens).ok_or("The native owner is unavailable.")?;
    let mut cancellation = Vec::with_capacity(losses.len() + extra_controls.len());
    cancellation.extend_from_slice(extra_controls);
    cancellation.extend(losses);
    Ok(PreparedOwnerTransition {
        native: Some(native),
        assets: Some(AssetLeaseGatePlan::new(&assets)),
        generations,
        retirement,
        slides: SlidesViewLeaseGatePlan::new(&slides),
        media: MediaPermitGatePlan::new(&media),
        pdf: PdfDocumentGatePlan::new(&pdf),
        cancellation: CancelTokenGatePlan::from_tokens(cancellation),
    })
}

pub(super) fn prepare_many_owner_generations_transition<'a>(
    origin: &'a NativeRequestOwner,
    destinations: &'a [NativeRequestOwner],
    service: Option<&'a DocumentContext>,
    additional_generations: &[&'a RendererGeneration],
    additional_cancellation: &[&'a CancelToken],
    cancel: &'a CancelToken,
    pending: &'a CancelToken,
) -> Option<PreparedOwnerTransition<'a>> {
    let owners: Vec<_> = std::iter::once(origin).chain(destinations.iter()).collect();
    let mut controls = Vec::with_capacity(additional_cancellation.len() + 2);
    controls.extend([cancel, pending]);
    controls.extend_from_slice(additional_cancellation);
    prepare_owner_plan(&owners, service, additional_generations, &[], &controls).ok()
}

impl<'a> PreparedOwnerTransition<'a> {
    pub(super) fn with_live<R>(
        &mut self,
        effect: impl FnOnce(&mut AdmittedDocumentRetirement<'_>) -> R,
    ) -> Option<R> {
        self.with_media(None, |retirement, _| effect(retirement))
    }

    /// Run inside all outer categories (`native -> assets -> generations -> slides -> media`)
    /// handing `&mut PdfDocumentGatePlan<'a>` and `&mut CancelTokenGatePlan<'a>` to the inner PDF step.
    fn with_outer_and_pdf<R>(
        &mut self,
        media_retirement: Option<(&MediaPermit, &MediaPermit, &mut DeferredMediaLoss)>,
        inner: impl FnOnce(
            &mut AdmittedDocumentRetirement<'_>,
            Option<&mut AdmittedMediaRetirement<'_>>,
            &mut PdfDocumentGatePlan<'a>,
            &mut CancelTokenGatePlan<'a>,
        ) -> Option<R>,
    ) -> Option<R> {
        let native = self.native.take()?;
        let assets = self.assets.take()?;
        let Self {
            generations,
            retirement,
            slides,
            media,
            pdf,
            cancellation,
            ..
        } = self;
        let mut inner = Some(inner);
        native
            .with_live(|| {
                assets
                    .with_lease_live_fenced(|| {
                        generations
                            .with_active_retiring(retirement, |capability| {
                                slides
                                    .with_active(|| match media_retirement {
                                        Some((old, successor, notifications)) => media
                                            .with_active_retiring(
                                                old,
                                                successor,
                                                notifications,
                                                |mr| {
                                                    inner.take().expect("single admission")(
                                                        capability,
                                                        Some(mr),
                                                        pdf,
                                                        cancellation,
                                                    )
                                                },
                                            )
                                            .flatten(),
                                        None => media
                                            .with_active(|| {
                                                inner.take().expect("single admission")(
                                                    capability,
                                                    None,
                                                    pdf,
                                                    cancellation,
                                                )
                                            })
                                            .flatten(),
                                    })
                                    .flatten()
                            })
                            .flatten()
                    })
                    .flatten()
            })
            .flatten()
    }

    pub(super) fn with_media<R>(
        &mut self,
        media_retirement: Option<(&MediaPermit, &MediaPermit, &mut DeferredMediaLoss)>,
        effect: impl FnOnce(
            &mut AdmittedDocumentRetirement<'_>,
            Option<&mut AdmittedMediaRetirement<'_>>,
        ) -> R,
    ) -> Option<R> {
        self.with_outer_and_pdf(media_retirement, |cap, mr, pdf, cancellation| {
            pdf.with_live(|| cancellation.with_active(|| effect(cap, mr)))
                .flatten()
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn with_many_owner_generations_media_transition<R>(
    origin: &NativeRequestOwner,
    destinations: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    additional_generations: &[&RendererGeneration],
    additional_cancellation: &[&CancelToken],
    cancel: &CancelToken,
    pending: &CancelToken,
    media_retirement: Option<(&MediaPermit, &MediaPermit, &mut DeferredMediaLoss)>,
    effect: impl FnOnce(
        &mut AdmittedDocumentRetirement<'_>,
        Option<&mut AdmittedMediaRetirement<'_>>,
    ) -> R,
) -> Option<R> {
    prepare_many_owner_generations_transition(
        origin,
        destinations,
        service,
        additional_generations,
        additional_cancellation,
        cancel,
        pending,
    )?
    .with_media(media_retirement, effect)
}

pub(super) fn collect_publication_fences<'a>(
    publication: &'a SavedPublication,
    map_owner: impl Fn(&NativeRequestOwner) -> NativeRequestOwner,
    owners: &mut Vec<NativeRequestOwner>,
    generations: &mut Vec<&'a RendererGeneration>,
    controls: &mut Vec<&'a CancelToken>,
) {
    match publication {
        SavedPublication::Native(value) => {
            let operation = value.selection().binding().operation();
            owners.extend(value.participants().iter().map(&map_owner));
            controls.extend([
                operation.cancel(),
                operation.shutdown(),
                value.cancel(),
                value.pending(),
            ]);
            controls.extend(value.additional().iter());
            generations.push(operation.authority_generation());
        }
        SavedPublication::Renderer(value) => {
            owners.push(map_owner(value.destination()));
            owners.extend(value.participants().iter().map(&map_owner));
            controls.extend([value.cancel(), value.pending()]);
            controls.extend(value.additional().iter());
        }
    }
}

pub(super) fn preflight_saved_path(
    path: &NativeSavedPath,
) -> Result<(Option<shell_ipc_a::drive::DriveReopenSnapshot>, bool), String> {
    match path {
        NativeSavedPath::Selected(_) => Ok((None, false)),
        NativeSavedPath::DriveMoved(receipt) => Ok((
            Some(shell_ipc_a::drive::preflight_committed_reopen(receipt)?),
            true,
        )),
        NativeSavedPath::DriveFallback(receipt) => Ok((
            Some(shell_ipc_a::drive::preflight_committed_reopen(receipt)?),
            false,
        )),
    }
}

fn same_registered_origin(
    target: &NativeInvocationTarget,
    owner: &NativeRequestOwner,
) -> Option<NativeInvocationDocument> {
    let registered = target.registered_document().ok()?;
    let actual = proof(owner)?;
    let original = proof(registered.owner())?;
    if owner.view != target.view()
        || registered.owner().view != owner.view
        || actual.origin != original.origin
        || !owner.context.renderer()?.same_generation(target.created())
        || !registered
            .owner()
            .context
            .renderer()?
            .same_generation(target.created())
    {
        return None;
    }
    Some(registered)
}

#[allow(clippy::too_many_arguments)]
fn with_native_invocation_fences<R>(
    target: &NativeInvocationTarget,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    extra_generations: &[&RendererGeneration],
    extra_controls: &[&CancelToken],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let registered = same_registered_origin(target, owner)?;
    let operation = target.operation();
    let mut generations = Vec::with_capacity(2 + extra_generations.len());
    generations.extend([operation.authority_generation(), target.created()]);
    generations.extend_from_slice(extra_generations);
    let mut controls = Vec::with_capacity(2 + extra_controls.len());
    controls.extend([operation.cancel(), operation.shutdown()]);
    controls.extend_from_slice(extra_controls);
    with_many_owner_generations_transition(
        owner,
        participants,
        service,
        &generations,
        &controls,
        cancel,
        pending,
        |_| target.with_registered_state(registered.owner(), effect),
    )
    .flatten()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_owned_print_many_extra_effect<R>(
    origin: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    stop: &CancelToken,
    print_generation: &RendererGeneration,
    additional: &[&CancelToken],
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let mut controls = Vec::with_capacity(additional.len() + 1);
    controls.push(stop);
    controls.extend_from_slice(additional);
    with_many_owner_generations_transition(
        origin,
        participants,
        None,
        &[print_generation],
        &controls,
        cancel,
        pending,
        |_| effect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_native_invocation_print_many_extra_effect<R>(
    target: &NativeInvocationTarget,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    stop: &CancelToken,
    print_generation: &RendererGeneration,
    additional: &[&CancelToken],
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let mut controls = Vec::with_capacity(additional.len() + 1);
    controls.push(stop);
    controls.extend_from_slice(additional);
    with_native_invocation_fences(
        target,
        owner,
        participants,
        None,
        &[print_generation],
        &controls,
        cancel,
        pending,
        effect,
    )
}

#[derive(Clone, Copy)]
enum StartupOriginCheck {
    Exact,
    Snapshot,
}

fn collect_recovery_lineage<'a>(
    operation: &'a NativeInvocationOperation,
    snapshot: &'a RecoveryAuthoritySnapshot,
    check: StartupOriginCheck,
    include_request: bool,
    owners: &mut Vec<NativeRequestOwner>,
    generations: &mut Vec<&'a RendererGeneration>,
    controls: &mut Vec<&'a CancelToken>,
) -> Result<(), &'static str> {
    if let Some(command) = snapshot.command.as_ref() {
        let lineage = match snapshot.startup.as_ref() {
            Some(startup) => command.command.is_child_of(&startup.startup),
            None => command.command.is_root_native_command(),
        };
        if !lineage || !operation.is_child_of(&command.command) {
            return Err("The recovery child does not match its native command.");
        }
        owners.extend_from_slice(&command.participants);
        generations.push(command.command.authority_generation());
        controls.extend([
            command.command.cancel(),
            command.command.shutdown(),
            &command.cancel,
            &command.pending,
        ]);
    }
    if let Some(startup) = snapshot.startup.as_ref() {
        let original = match check {
            StartupOriginCheck::Exact => Some(
                same_startup_origin(&startup.startup, &startup.shell)
                    .ok_or("The startup Shell owner is no longer available.")?,
            ),
            StartupOriginCheck::Snapshot => {
                matches_startup_snapshot_origin(&startup.startup, &startup.shell)
                    .ok_or("The startup Shell owner is no longer available.")?;
                None
            }
        };
        let parent_matches = match snapshot.command.as_ref() {
            Some(command) => {
                command.command.is_child_of(&startup.startup)
                    && operation.is_child_of(&command.command)
            }
            None => operation.is_child_of(&startup.startup),
        };
        if !parent_matches {
            return Err("The recovery child does not match its startup.");
        }
        owners.push(startup.shell.clone());
        if let Some(original) = original {
            owners.push(original.clone());
        }
        owners.extend_from_slice(&startup.participants);
        generations.push(startup.startup.authority_generation());
        controls.extend([
            startup.startup.cancel(),
            startup.startup.shutdown(),
            &startup.cancel,
            &startup.pending,
        ]);
    }
    if include_request && let Some(request) = snapshot.request.as_ref() {
        owners.push(request.source.clone());
        owners.extend_from_slice(&request.participants);
        controls.extend([&request.cancel, &request.pending]);
    }
    Ok(())
}

pub(super) fn register_native_invocation_target(
    target: &NativeInvocationTarget,
    owner: NativeRequestOwner,
) -> Result<(), String> {
    register_native_invocation_target_with(target, &owner, None)
}

pub(super) fn register_native_recovery_target(
    target: &RecoveryOpenTarget,
    owner: NativeRequestOwner,
) -> Result<(), String> {
    register_native_invocation_target_with(
        target
            .invocation_target()
            .ok_or("The recovery reservation is unavailable.")?,
        &owner,
        Some(target),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn register_startup_command_target(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    target: &NativeInvocationTarget,
    expected: &NativeEditorCommand,
    owner: NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
) -> Result<(), String> {
    let original =
        same_startup_origin(startup, shell).ok_or("The startup Shell owner is unavailable.")?;
    let child = target.operation();
    if !child.is_child_of(startup)
        || !matches_native_command(child, expected)
        || owner.view != target.view()
        || !owner
            .context
            .renderer()
            .is_some_and(|renderer| renderer.same_generation(target.created()))
    {
        return Err("The native command target does not match its captured reservation.".into());
    }
    let mut captured = Vec::with_capacity(participants.len() + 2);
    captured.extend([shell.clone(), original.clone()]);
    captured.extend_from_slice(participants);
    with_many_owner_generations_transition(
        &owner,
        &captured,
        None,
        &[
            startup.authority_generation(),
            child.authority_generation(),
            target.created(),
        ],
        &[
            startup.cancel(),
            startup.shutdown(),
            child.cancel(),
            child.shutdown(),
        ],
        cancel,
        pending,
        |_| target.register_from_native_admitted(owner.clone()),
    )
    .ok_or_else(|| "The startup command target is no longer available.".to_owned())?
}

fn register_native_invocation_target_with(
    target: &NativeInvocationTarget,
    owner: &NativeRequestOwner,
    recovery: Option<&RecoveryOpenTarget>,
) -> Result<(), String> {
    if owner.view != target.view()
        || !owner
            .context
            .renderer()
            .is_some_and(|renderer| renderer.same_generation(target.created()))
    {
        return Err("The registered native target does not match its reservation.".into());
    }
    let operation = target.operation();
    let snapshot = recovery.map(|r| r.authority_snapshot()).transpose()?;
    let mut participants = Vec::new();
    let mut generations = vec![operation.authority_generation(), target.created()];
    let mut controls = vec![operation.cancel(), operation.shutdown()];
    if let Some(snapshot) = snapshot.as_ref() {
        collect_recovery_lineage(
            operation,
            snapshot,
            StartupOriginCheck::Exact,
            false,
            &mut participants,
            &mut generations,
            &mut controls,
        )?;
    }
    with_many_owner_generations_transition(
        owner,
        &participants,
        None,
        &generations,
        &controls,
        operation.cancel(),
        operation.shutdown(),
        |_| match &snapshot {
            Some(snapshot) => snapshot.register_native_from_admitted(owner.clone()),
            None => target.register_from_native_admitted(owner.clone()),
        },
    )
    .ok_or_else(|| "The registered native target is no longer available.".to_owned())?
}

fn commit_recovery_seed_with(
    target: &RecoveryOpenTarget,
    snapshot: Option<&RecoveryAuthoritySnapshot>,
    enqueue: impl FnOnce() -> Result<(), String>,
) -> Result<RecoverySeedReceipt, String> {
    let mut notification = DeferredPreparation(None);
    let commit = || {
        let receipt = target.commit_seed_from_admitted(enqueue)?;
        notification.0 = Some(target.preparation_loss_token());
        Ok(receipt)
    };
    let result = match snapshot {
        Some(s) => with_recovery_pre_navigation_snapshot(target, s, None, None, None, commit),
        None => with_recovery_pre_navigation_effect(target, None, None, None, commit),
    };
    result.ok_or_else(|| "The recovery preparation is no longer available.".to_owned())?
}

pub(crate) fn commit_recovery_seed(
    target: &RecoveryOpenTarget,
    enqueue: impl FnOnce() -> Result<(), String>,
) -> Result<RecoverySeedReceipt, String> {
    commit_recovery_seed_with(target, None, enqueue)
}

pub(crate) fn commit_recovery_seed_snapshot(
    target: &RecoveryOpenTarget,
    snapshot: &RecoveryAuthoritySnapshot,
    enqueue: impl FnOnce() -> Result<(), String>,
) -> Result<RecoverySeedReceipt, String> {
    commit_recovery_seed_with(target, Some(snapshot), enqueue)
}

pub(super) fn with_recovery_seeded_effect<R>(
    receipt: &RecoverySeedReceipt,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let target = receipt.target();
    let snapshot = target.authority_snapshot().ok()?;
    let initialize = || {
        snapshot
            .with_current(|| receipt.matches(target).then(effect))
            .flatten()
    };
    if snapshot.startup.is_some() || snapshot.command.is_some() {
        let invocation = target.invocation_target()?;
        let child = invocation.operation();
        let mut participants = Vec::new();
        let mut generations = vec![child.authority_generation(), target.created()];
        let mut controls = vec![child.cancel(), child.shutdown()];
        collect_recovery_lineage(
            child,
            &snapshot,
            StartupOriginCheck::Snapshot,
            false,
            &mut participants,
            &mut generations,
            &mut controls,
        )
        .ok()?;
        let (cancel, pending) = match (&snapshot.startup, &snapshot.command) {
            (Some(s), _) => (&s.cancel, &s.pending),
            (None, Some(c)) => (&c.cancel, &c.pending),
            (None, None) => unreachable!(),
        };
        return with_optional_owners(
            &participants,
            None,
            &generations,
            &controls,
            cancel,
            pending,
            || invocation.with_reserved_state(initialize).flatten(),
        )
        .flatten();
    }
    match &snapshot.context {
        RecoveryOpenContext::NativeStartup(_) => target
            .invocation_target()?
            .with_active(initialize)
            .flatten(),
        RecoveryOpenContext::Renderer { .. } => target.created().with_active(initialize).flatten(),
    }
}

#[allow(clippy::too_many_arguments)]
fn with_existing_document_fences<R>(
    binding: &NativeExistingDocumentBinding,
    participants: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    extra_gen: Option<&RendererGeneration>,
    extra_cancel: Option<&CancelToken>,
    additional: &[&CancelToken],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let operation = binding.operation();
    let mut generations = vec![operation.authority_generation()];
    generations.extend(extra_gen);
    let mut controls = vec![operation.cancel(), operation.shutdown()];
    controls.extend(extra_cancel);
    controls.extend_from_slice(additional);
    with_many_owner_generations_transition(
        binding.owner(),
        participants,
        service,
        &generations,
        &controls,
        cancel,
        pending,
        |_| effect(),
    )
}

pub(crate) fn with_native_save_revision_snapshot<R>(
    snapshot: &NativeSaveRevisionSnapshot,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[&CancelToken],
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let mut owners = snapshot.aliases().to_vec();
    owners.extend_from_slice(participants);
    with_existing_document_save_many_effect(
        snapshot.selection().binding(),
        &owners,
        cancel,
        pending,
        additional,
        || snapshot.with_current(effect),
    )
    .flatten()
}

fn matches_native_command(
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
) -> bool {
    !matches!(expected, NativeEditorCommand::SaveDocument { .. })
        && operation.is_native_command()
        && matches!(operation.selection(), NativeInvocationSelection::NativeCommand(command) if command == expected)
}

pub(crate) fn with_command_recovery_preparation_effect<R>(
    command: &NativeInvocationOperation,
    child: &NativeInvocationOperation,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !command.is_root_native_command()
        || !child.is_child_of(command)
        || child.purpose() != NativeInvocationPurpose::Recovery
    {
        return None;
    }
    with_optional_owners(
        participants,
        None,
        &[command.authority_generation(), child.authority_generation()],
        &[
            command.cancel(),
            command.shutdown(),
            child.cancel(),
            child.shutdown(),
        ],
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_command_recovery_target_effect<R>(
    command: &NativeInvocationOperation,
    child: &NativeInvocationDocument,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let operation = child.operation();
    if !command.is_root_native_command()
        || !operation.is_child_of(command)
        || operation.purpose() != NativeInvocationPurpose::Recovery
    {
        return None;
    }
    with_native_invocation_fences(
        child.target(),
        owner,
        participants,
        None,
        &[command.authority_generation()],
        &[command.cancel(), command.shutdown()],
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_native_command_preparation_effect<R>(
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !operation.is_root_native_command() || !matches_native_command(operation, expected) {
        return None;
    }
    with_optional_owners(
        participants,
        None,
        &[operation.authority_generation()],
        &[operation.cancel(), operation.shutdown()],
        cancel,
        pending,
        effect,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_command_preparation_service_effect<R>(
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    startup: Option<(&NativeInvocationOperation, &NativeRequestOwner)>,
    participants: &[NativeRequestOwner],
    service: &DocumentContext,
    service_generation: &RendererGeneration,
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !matches_native_command(operation, expected) {
        return None;
    }
    if let Some((root, shell)) = startup {
        let original = same_startup_origin(root, shell)?;
        if !operation.is_child_of(root) {
            return None;
        }
        let mut captured = Vec::with_capacity(participants.len() + 1);
        captured.push(original.clone());
        captured.extend_from_slice(participants);
        with_many_owner_generations_transition(
            shell,
            &captured,
            Some(service),
            &[
                root.authority_generation(),
                operation.authority_generation(),
                service_generation,
            ],
            &[
                root.cancel(),
                root.shutdown(),
                operation.cancel(),
                operation.shutdown(),
            ],
            cancel,
            pending,
            |_| effect(),
        )
    } else {
        if !operation.is_root_native_command() {
            return None;
        }
        with_optional_owners(
            participants,
            Some(service),
            &[operation.authority_generation(), service_generation],
            &[operation.cancel(), operation.shutdown()],
            cancel,
            pending,
            effect,
        )
    }
}

pub(crate) fn with_native_command_creation_effect<R>(
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    created: &RendererGeneration,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !operation.is_root_native_command() || !matches_native_command(operation, expected) {
        return None;
    }
    with_optional_owners(
        participants,
        None,
        &[operation.authority_generation(), created],
        &[operation.cancel(), operation.shutdown()],
        cancel,
        pending,
        effect,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_native_command_target_effect<R>(
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    document: &NativeInvocationDocument,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !operation.is_root_native_command()
        || !matches_native_command(operation, expected)
        || !operation
            .authority_generation()
            .same_generation(document.operation().authority_generation())
    {
        return None;
    }
    with_native_invocation_fences(
        document.target(),
        owner,
        participants,
        None,
        &[operation.authority_generation()],
        &[operation.cancel(), operation.shutdown()],
        cancel,
        pending,
        effect,
    )
}

fn check_startup_origin<'a>(
    operation: &'a NativeInvocationOperation,
    owner: &NativeRequestOwner,
    check_pdf_revision: bool,
) -> Option<&'a NativeRequestOwner> {
    if operation.purpose() != NativeInvocationPurpose::StartupLaunch {
        return None;
    }
    let original = operation.startup_owner()?;
    let same_gen = |a: Option<&RendererGeneration>, b: Option<&RendererGeneration>| match (a, b) {
        (Some(a), Some(b)) => a.same_generation(b),
        (None, None) => true,
        _ => false,
    };
    let same_pdf = |a: Option<&PdfDocumentLease>, b: Option<&PdfDocumentLease>| match (a, b) {
        (Some(a), Some(b)) => a.same_document(b),
        (None, None) => true,
        _ => false,
    };
    if owner.view != original.view
        || proof(owner)?.origin != proof(original)?.origin
        || !same_gen(owner.context.renderer(), original.context.renderer())
        || !same_gen(
            owner.context.document_lease(),
            original.context.document_lease(),
        )
        || !same_pdf(owner.pdf_document(), original.pdf_document())
        || (check_pdf_revision && !same_pdf(owner.pdf_revision(), original.pdf_revision()))
    {
        return None;
    }
    Some(original)
}

fn same_startup_origin<'a>(
    operation: &'a NativeInvocationOperation,
    owner: &NativeRequestOwner,
) -> Option<&'a NativeRequestOwner> {
    check_startup_origin(operation, owner, true)
}

fn matches_startup_snapshot_origin(
    operation: &NativeInvocationOperation,
    owner: &NativeRequestOwner,
) -> Option<()> {
    check_startup_origin(operation, owner, false).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
fn with_startup_child_fences<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    extra_gen: Option<&RendererGeneration>,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let original = same_startup_origin(startup, shell)?;
    let mut captured = Vec::with_capacity(participants.len() + 1);
    captured.push(original.clone());
    captured.extend_from_slice(participants);
    let mut generations = vec![startup.authority_generation(), child.authority_generation()];
    generations.extend(extra_gen);
    with_many_owner_generations_transition(
        shell,
        &captured,
        None,
        &generations,
        &[
            startup.cancel(),
            startup.shutdown(),
            child.cancel(),
            child.shutdown(),
        ],
        cancel,
        pending,
        |_| effect(),
    )
}

pub(crate) fn with_startup_operation_effect<R>(
    operation: &NativeInvocationOperation,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let original = same_startup_origin(operation, owner)?;
    let mut captured = Vec::with_capacity(participants.len() + 1);
    captured.push(original.clone());
    captured.extend_from_slice(participants);
    with_many_owner_generations_transition(
        owner,
        &captured,
        None,
        &[operation.authority_generation()],
        &[operation.cancel(), operation.shutdown()],
        cancel,
        pending,
        |_| effect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_startup_command_preparation_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !child.is_child_of(startup) || !matches_native_command(child, expected) {
        return None;
    }
    with_startup_child_fences(
        startup,
        shell,
        child,
        None,
        participants,
        cancel,
        pending,
        effect,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_startup_command_creation_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    created: &RendererGeneration,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !child.is_child_of(startup) || !matches_native_command(child, expected) {
        return None;
    }
    with_startup_child_fences(
        startup,
        shell,
        child,
        Some(created),
        participants,
        cancel,
        pending,
        effect,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_startup_command_target_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    document: &NativeInvocationDocument,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let original = same_startup_origin(startup, shell)?;
    if !child.is_child_of(startup)
        || !matches_native_command(child, expected)
        || !child
            .authority_generation()
            .same_generation(document.operation().authority_generation())
    {
        return None;
    }
    let mut captured = Vec::with_capacity(participants.len() + 2);
    captured.extend([shell.clone(), original.clone()]);
    captured.extend_from_slice(participants);
    with_native_invocation_fences(
        document.target(),
        owner,
        &captured,
        None,
        &[startup.authority_generation(), child.authority_generation()],
        &[
            startup.cancel(),
            startup.shutdown(),
            child.cancel(),
            child.shutdown(),
        ],
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_startup_recovery_preparation_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !child.is_child_of(startup) || child.purpose() != NativeInvocationPurpose::Recovery {
        return None;
    }
    with_startup_child_fences(
        startup,
        shell,
        child,
        None,
        participants,
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_startup_command_recovery_preparation_effect<R>(
    startup: &StartupRecoveryConstraint,
    command: &CommandRecoveryConstraint,
    child: &NativeInvocationOperation,
    request: Option<&RecoveryRequestConstraint>,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let original = same_startup_origin(&startup.startup, &startup.shell)?;
    if !command.command.is_child_of(&startup.startup)
        || !child.is_child_of(&command.command)
        || child.purpose() != NativeInvocationPurpose::Recovery
        || !matches!(command.command.selection(), NativeInvocationSelection::NativeCommand(
            NativeEditorCommand::OpenFile { surface, .. }) if *surface == child.selection().surface())
    {
        return None;
    }
    let mut captured = Vec::with_capacity(
        startup.participants.len()
            + command.participants.len()
            + 1
            + request.map_or(0, |r| r.participants.len() + 1),
    );
    captured.push(original.clone());
    captured.extend_from_slice(&startup.participants);
    captured.extend_from_slice(&command.participants);
    let mut controls = vec![
        startup.startup.cancel(),
        startup.startup.shutdown(),
        command.command.cancel(),
        command.command.shutdown(),
        child.cancel(),
        child.shutdown(),
        &command.cancel,
        &command.pending,
    ];
    if let Some(request) = request {
        captured.push(request.source.clone());
        captured.extend_from_slice(&request.participants);
        controls.extend([&request.cancel, &request.pending]);
    }
    with_many_owner_generations_transition(
        &startup.shell,
        &captured,
        None,
        &[
            startup.startup.authority_generation(),
            command.command.authority_generation(),
            child.authority_generation(),
        ],
        &controls,
        &startup.cancel,
        &startup.pending,
        |_| effect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_startup_recovery_creation_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationOperation,
    created: &RendererGeneration,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !child.is_child_of(startup) || child.purpose() != NativeInvocationPurpose::Recovery {
        return None;
    }
    with_startup_child_fences(
        startup,
        shell,
        child,
        Some(created),
        participants,
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_startup_recovery_seed_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    target: &NativeInvocationTarget,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    with_startup_recovery_creation_effect(
        startup,
        shell,
        target.operation(),
        target.created(),
        participants,
        cancel,
        pending,
        || target.with_reserved_state(effect),
    )
    .flatten()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_startup_recovery_effect<R>(
    startup: &NativeInvocationOperation,
    shell: &NativeRequestOwner,
    child: &NativeInvocationDocument,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let original_shell = same_startup_origin(startup, shell)?;
    let child_op = child.operation();
    if child_op.purpose() != NativeInvocationPurpose::Recovery || !child_op.is_child_of(startup) {
        return None;
    }
    let mut captured = Vec::with_capacity(participants.len() + 2);
    captured.extend([shell.clone(), original_shell.clone()]);
    captured.extend_from_slice(participants);
    with_native_invocation_fences(
        child.target(),
        owner,
        &captured,
        None,
        &[startup.authority_generation()],
        &[startup.cancel(), startup.shutdown()],
        cancel,
        pending,
        effect,
    )
}

pub(crate) fn with_recovery_dialog_effect<R>(
    target: &RecoveryOpenTarget,
    dialog: &NativeRequestOwner,
    created: &RendererGeneration,
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !dialog.context.renderer()?.same_generation(created) {
        return None;
    }
    with_recovery_pre_navigation_effect(
        target,
        Some(created),
        Some(dialog),
        Some((cancel, pending)),
        effect,
    )
}

fn with_recovery_pre_navigation_effect<R>(
    target: &RecoveryOpenTarget,
    created: Option<&RendererGeneration>,
    dialog: Option<&NativeRequestOwner>,
    controls: Option<(&CancelToken, &CancelToken)>,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let snapshot = target.authority_snapshot().ok()?;
    with_recovery_pre_navigation_snapshot(target, &snapshot, created, dialog, controls, effect)
}

pub(crate) fn with_recovery_pre_navigation_snapshot<R>(
    target: &RecoveryOpenTarget,
    snapshot: &RecoveryAuthoritySnapshot,
    created: Option<&RendererGeneration>,
    dialog: Option<&NativeRequestOwner>,
    controls: Option<(&CancelToken, &CancelToken)>,
    effect: impl FnOnce() -> R,
) -> Option<R> {
    if !snapshot.belongs_to(target) {
        return None;
    }
    let extra_created = created.unwrap_or(target.created());
    let seed = || {
        snapshot
            .with_current(|| {
                (snapshot.registered.is_none() && !target.is_seed_committed()).then(effect)
            })
            .flatten()
    };
    match &snapshot.context {
        RecoveryOpenContext::NativeStartup(_) => {
            let invocation = target.invocation_target()?;
            let operation = invocation.operation();
            let cancel = controls.map_or(operation.cancel(), |c| c.0);
            let pending = controls.map_or(operation.shutdown(), |c| c.1);
            let mut owners = Vec::new();
            let mut generations = vec![
                operation.authority_generation(),
                target.created(),
                extra_created,
            ];
            let mut tokens = vec![operation.cancel(), operation.shutdown()];
            let include_request = !(snapshot.command.is_some() && snapshot.startup.is_none());
            collect_recovery_lineage(
                operation,
                snapshot,
                StartupOriginCheck::Exact,
                include_request,
                &mut owners,
                &mut generations,
                &mut tokens,
            )
            .ok()?;
            owners.extend(dialog.cloned());
            with_optional_owners(
                &owners,
                None,
                &generations,
                &tokens,
                cancel,
                pending,
                || invocation.with_reserved_state(seed).flatten(),
            )
            .flatten()
        }
        RecoveryOpenContext::Renderer {
            source,
            participants,
            cancel,
            pending,
        } => {
            let (c0, c1) = controls.unwrap_or((cancel, pending));
            let request = snapshot.request.as_ref();
            let mut captured = Vec::with_capacity(
                participants.len()
                    + usize::from(dialog.is_some())
                    + request.map_or(0, |r| r.participants.len() + 1),
            );
            captured.extend_from_slice(participants);
            captured.extend(dialog.cloned());
            if let Some(request) = request {
                captured.push(request.source.clone());
                captured.extend_from_slice(&request.participants);
            }
            let (rc0, rc1) = request.map_or((cancel, pending), |r| (&r.cancel, &r.pending));
            with_many_owner_generations_transition(
                source,
                &captured,
                None,
                &[target.created(), extra_created],
                &[c0, c1, rc0, rc1],
                cancel,
                pending,
                |_| seed(),
            )
            .flatten()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn with_recovery_open_service_effect_extra<R>(
    receipt: &RecoverySeedReceipt,
    receiver: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    service_generation: Option<&RendererGeneration>,
    cancel: &CancelToken,
    pending: Option<&CancelToken>,
    additional: &[&CancelToken],
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let snapshot = receipt.target().authority_snapshot().ok()?;
    with_recovery_open_service_snapshot(
        receipt,
        &snapshot,
        receiver,
        participants,
        service,
        service_generation,
        cancel,
        pending,
        additional,
        effect,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_recovery_open_service_snapshot<R>(
    receipt: &RecoverySeedReceipt,
    snapshot: &RecoveryAuthoritySnapshot,
    receiver: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    service: Option<&DocumentContext>,
    service_generation: Option<&RendererGeneration>,
    cancel: &CancelToken,
    pending: Option<&CancelToken>,
    additional: &[&CancelToken],
    effect: impl FnOnce() -> R,
) -> Option<R> {
    let target = receipt.target();
    if !receipt.matches(target) || !snapshot.belongs_to(target) {
        return None;
    }
    let registered = snapshot.registered.as_ref()?;
    if receiver.view != target.view()
        || registered.view != receiver.view
        || proof(receiver)?.origin != proof(registered)?.origin
        || !receiver
            .context
            .renderer()?
            .same_generation(target.created())
        || !registered
            .context
            .renderer()?
            .same_generation(target.created())
    {
        return None;
    }
    let apply = || snapshot.with_current(effect);
    let service_generation = service_generation.unwrap_or(target.created());
    if snapshot.startup.is_some()
        || snapshot.command.is_some()
        || matches!(&snapshot.context, RecoveryOpenContext::NativeStartup(_))
    {
        let invocation = target.invocation_target()?;
        let child = invocation.operation();
        let first_registered = same_registered_origin(invocation, receiver)?;
        let mut captured = participants.to_vec();
        let mut generations = vec![
            child.authority_generation(),
            target.created(),
            service_generation,
        ];
        let mut controls = vec![child.cancel(), child.shutdown()];
        collect_recovery_lineage(
            child,
            snapshot,
            StartupOriginCheck::Snapshot,
            false,
            &mut captured,
            &mut generations,
            &mut controls,
        )
        .ok()?;
        controls.extend_from_slice(additional);
        return with_many_owner_generations_transition(
            receiver,
            &captured,
            service,
            &generations,
            &controls,
            cancel,
            pending.unwrap_or(child.shutdown()),
            |_| invocation.with_registered_state(first_registered.owner(), apply),
        )
        .flatten()
        .flatten();
    }
    let loss = receiver.loss_token()?;
    with_many_owner_generations_transition(
        receiver,
        participants,
        service,
        &[target.created(), service_generation],
        additional,
        cancel,
        pending.unwrap_or(&loss),
        |_| apply(),
    )
    .flatten()
}

fn drain_event(ticket: Option<crate::ipc::outlet::DrainTicket>) {
    if let Some(ticket) = ticket {
        let _ = ticket.drain();
    }
}

pub(crate) struct NativeOwnedEffects {
    cx: HostContext,
}

pub(crate) fn capture_owner(
    views: &crate::views::ViewTable,
    view: ViewId,
    expected: &RendererGeneration,
) -> Result<NativeRequestOwner, String> {
    let captured = views.capture_native_owner(view, expected).ok_or_else(|| {
        crate::trace::trace!(
            "refused",
            "capture of the owner of view {} failed: {}",
            view.0,
            views.explain_native_owner(view, expected)
        );
        "Renderer document authentication is not ready."
    })?;
    let (origin, renderer) = (captured.origin.clone(), captured.renderer.clone());
    let (kind, built) = if let Some(asset) = captured.asset {
        (
            "asset",
            super::asset_owner_with_browser(
                view,
                captured.origin,
                asset,
                captured.renderer,
                captured.browser_owner,
            ),
        )
    } else if let Some(slides) = captured.slides {
        (
            "slides",
            super::owner_with_browser(
                view,
                captured.origin,
                captured.renderer,
                slides,
                captured.browser_owner,
            ),
        )
    } else if let Some(docs) = captured.docs {
        (
            "docs",
            super::owner_with_browser(
                view,
                captured.origin,
                captured.renderer,
                docs,
                captured.browser_owner,
            ),
        )
    } else {
        (
            "plain",
            super::owner_with_browser(
                view,
                captured.origin,
                captured.renderer,
                (),
                captured.browser_owner,
            ),
        )
    };
    built.ok_or_else(|| {
        crate::trace::trace!(
            "refused",
            "the {kind} owner of view {} could not be built: origin live {}, registered {}, \
             renderer active {}",
            view.0,
            origin.is_live(),
            origin.is_registered(),
            renderer.is_active()
        );
        "Renderer document is no longer available.".into()
    })
}

pub(crate) fn host(cx: &HostContext) -> OwnedEffectsHost {
    Arc::new(NativeOwnedEffects { cx: cx.clone() })
}

type MediaRecoveryFences<'a> = (
    Option<(&'a RecoveryOpenTarget, NativeRequestOwner)>,
    Vec<&'a RendererGeneration>,
    Vec<&'a CancelToken>,
    Vec<NativeRequestOwner>,
);

fn media_recovery_fences<'a>(
    recovery: Option<&'a RecoverySeedReceipt>,
    snapshot: Option<&'a RecoveryAuthoritySnapshot>,
    original: &NativeRequestOwner,
) -> Result<MediaRecoveryFences<'a>, String> {
    let authority = proof(original).ok_or("The original Docs owner is unavailable")?;
    let recovery = recovery
        .map(|receipt| {
            let target = receipt.target();
            let registered = snapshot
                .and_then(|s| s.registered.clone())
                .ok_or("The recovery target is not registered")?;
            if !receipt.matches(target)
                || target.view() != original.view
                || registered.view != original.view
                || proof(&registered).is_none_or(|r| r.origin != authority.origin)
                || !original
                    .context
                    .renderer()
                    .is_some_and(|r| r.same_generation(target.created()))
                || !registered
                    .context
                    .renderer()
                    .is_some_and(|r| r.same_generation(target.created()))
            {
                return Err(
                    "The recovery receipt does not match the captured Docs owner".to_owned(),
                );
            }
            Ok((target, registered))
        })
        .transpose()?;
    let mut generations = Vec::new();
    let mut cancellation = Vec::new();
    let mut owners = Vec::new();
    if let Some((target, _)) = &recovery {
        generations.push(target.created());
        if let Some(invocation) = target.invocation_target() {
            let op = invocation.operation();
            generations.push(op.authority_generation());
            cancellation.extend([op.cancel(), op.shutdown()]);
            if let Some(snapshot) = snapshot {
                collect_recovery_lineage(
                    op,
                    snapshot,
                    StartupOriginCheck::Snapshot,
                    false,
                    &mut owners,
                    &mut generations,
                    &mut cancellation,
                )?;
            }
        }
    }
    Ok((recovery, generations, cancellation, owners))
}

#[allow(clippy::too_many_arguments)]
fn with_recovery_pdf_revision_transition(
    receipt: &RecoverySeedReceipt,
    receiver: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    old: &PdfDocumentLease,
    successor: &PdfDocumentLease,
    renewal: &mut PreparedRecoveryAuthorityRenewal,
    before_notify: &mut dyn FnMut(),
    effect: &mut dyn FnMut(
        &mut AdmittedPdfRevisionRetirement<'_, '_>,
        &mut PreparedRecoveryAuthorityRenewal,
    ) -> Result<(), String>,
) -> Result<(), String> {
    if !renewal.matches(receipt) {
        return Err("The PDF renewal belongs to another recovery target.".into());
    }
    let destination = participants
        .first()
        .ok_or("The PDF destination is unavailable.")?;
    let snapshot = receipt.target().authority_snapshot()?;
    let (recovery, extra_generations, extra_cancellation, extra_owners) =
        media_recovery_fences(Some(receipt), Some(&snapshot), receiver)?;
    let (target, registered) = recovery.ok_or("The recovery target is unavailable.")?;
    let mut captured =
        Vec::with_capacity(participants.len() + extra_owners.len() + renewal.sources().len());
    captured.extend_from_slice(participants);
    captured.extend(extra_owners);
    captured.extend_from_slice(renewal.sources());
    let owners: Vec<_> = std::iter::once(receiver).chain(captured.iter()).collect();
    let mut controls = vec![cancel, pending];
    controls.extend(extra_cancellation);
    let mut plan = prepare_owner_plan(
        &owners,
        None,
        &extra_generations,
        &[old, successor],
        &controls,
    )?;
    let mut retirement = plan
        .pdf
        .prepare_retirement_many(destination, &owners, old, successor)?;
    let mut action = Some(effect);
    let result = catch_unwind(AssertUnwindSafe(|| {
        plan.with_outer_and_pdf(None, |_, _, pdf, cancellation| {
            pdf.with_live_retiring(&mut retirement, |admitted| {
                cancellation.with_active(|| {
                    let mut apply =
                        || action.take().expect("single PDF admission")(admitted, renewal);
                    match target.invocation_target() {
                        Some(inv) => inv
                            .with_registered_state(&registered, apply)
                            .ok_or("The recovery target was replaced.")?,
                        None => apply(),
                    }
                })
            })
            .flatten()
        })
        .ok_or_else(|| "The captured PDF recovery authority expired.".to_owned())?
    }));
    let cleanup = catch_unwind(AssertUnwindSafe(before_notify));
    let notification = catch_unwind(AssertUnwindSafe(|| renewal.notify_replaced()));
    drop(retirement);
    match (result, cleanup, notification) {
        (Err(p), _, _) | (Ok(_), Err(p), _) | (Ok(_), Ok(()), Err(p)) => resume_unwind(p),
        (Ok(r), Ok(()), Ok(())) => r,
    }
}

fn with_native_save_revision_transition(
    prepared: &mut PreparedNativeSaveRevision,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[&CancelToken],
    before_notify: &mut dyn FnMut(),
    effect: &mut dyn FnMut(
        &mut AdmittedPdfRevisionSet<'_, '_>,
        &mut PreparedNativeSaveRevision,
    ) -> Result<(), String>,
) -> Result<(), String> {
    let snapshot = prepared.snapshot().clone();
    let pairs = prepared.pairs().to_vec();
    let pair_refs: Vec<_> = pairs.iter().map(|(old, new)| (old, new)).collect();
    let mut captured = snapshot.aliases().to_vec();
    captured.extend(prepared.request_aliases().cloned());
    captured.extend_from_slice(participants);
    let owners: Vec<_> = std::iter::once(snapshot.selection().binding().owner())
        .chain(captured.iter())
        .collect();
    let extra_pdf: Vec<_> = pairs.iter().flat_map(|(a, b)| [a, b]).collect();
    let operation = snapshot.selection().binding().operation();
    let mut controls = vec![cancel, pending, operation.cancel(), operation.shutdown()];
    controls.extend_from_slice(additional);
    let mut plan = prepare_owner_plan(
        &owners,
        None,
        &[operation.authority_generation()],
        &extra_pdf,
        &controls,
    )?;
    let mut revision_plan = plan.pdf.prepare_revision_set(&pair_refs)?;
    let result = catch_unwind(AssertUnwindSafe(|| {
        plan.with_outer_and_pdf(None, |_, _, pdf, controls| {
            pdf.with_live_revision_set(&mut revision_plan, |retirement| {
                controls.with_active(|| {
                    effect(retirement, prepared)?;
                    if !retirement.is_retired() || !prepared.is_committed() {
                        return Err("The native save revision transition was not committed.".into());
                    }
                    Ok(())
                })
            })
            .flatten()
        })
        .ok_or("The native save revision authority expired.")?
    }));
    let cleanup = catch_unwind(AssertUnwindSafe(before_notify));
    let notification = catch_unwind(AssertUnwindSafe(|| prepared.notify_replaced()));
    drop(revision_plan);
    match (result, cleanup, notification) {
        (Err(p), _, _) | (Ok(_), Err(p), _) | (Ok(_), Ok(()), Err(p)) => resume_unwind(p),
        (Ok(r), Ok(()), Ok(())) => r,
    }
}

fn extract_docs_stage<'a>(
    stage: &'a dyn DocsMediaStage,
    original: &NativeRequestOwner,
    authority: &NativeOwnerAuthority,
) -> Result<
    (
        &'a MediaViewLease,
        &'a MediaPermit,
        &'a PreparedMediaCandidate,
        Option<&'a MediaPermit>,
    ),
    String,
> {
    let lease = stage
        .lease()
        .downcast_ref::<MediaViewLease>()
        .ok_or("Invalid Docs media lease")?;
    let old = stage
        .old()
        .downcast_ref::<MediaPermit>()
        .ok_or("Invalid original Docs permit")?;
    let prepared_candidate = stage
        .candidate()
        .downcast_ref::<PreparedMediaCandidate>()
        .ok_or("Invalid prepared Docs permit")?;
    let candidate = prepared_candidate.permit();
    let prior = stage
        .prior()
        .map(|v| {
            v.downcast_ref::<MediaPermit>()
                .ok_or("Invalid previous Docs permit")
        })
        .transpose()?;
    if lease.view() != original.view.0
        || old.owner().view != original.view.0
        || candidate.owner().view != original.view.0
        || prior.is_some_and(|p| p.owner().view != original.view.0)
        || stage.old_identity() != (original.view, old.owner().generation)
        || !authority
            .docs_permit
            .as_ref()
            .is_some_and(|p| p.same_session(old))
    {
        return Err("The captured Docs media stage does not match its owner".into());
    }
    Ok((lease, old, prepared_candidate, prior))
}

fn extract_docs_transition<'a>(
    transition: &'a dyn DocsMediaTransition,
    original: &NativeRequestOwner,
    authority: &NativeOwnerAuthority,
) -> Result<(&'a MediaViewLease, &'a MediaPermit, &'a MediaPermit), String> {
    let lease = transition
        .lease()
        .downcast_ref::<MediaViewLease>()
        .ok_or("Invalid Docs media lease")?;
    let old = transition
        .old()
        .downcast_ref::<MediaPermit>()
        .ok_or("Invalid original Docs permit")?;
    let successor = transition
        .successor()
        .downcast_ref::<MediaPermit>()
        .ok_or("Invalid staged Docs permit")?;
    if lease.view() != original.view.0
        || old.owner().view != original.view.0
        || successor.owner().view != original.view.0
        || !authority
            .docs_permit
            .as_ref()
            .is_some_and(|p| p.same_session(old))
        || transition.old_identity() != (original.view, old.owner().generation)
        || transition.successor_identity() != (original.view, successor.owner().generation)
    {
        return Err("The captured Docs media transition does not match its owner".into());
    }
    Ok((lease, old, successor))
}

fn make_staging_owner(
    view: ViewId,
    authority: &NativeOwnerAuthority,
    renderer: &RendererGeneration,
    permit: &MediaPermit,
) -> Result<NativeRequestOwner, String> {
    super::owner_with_browser(
        view,
        authority.origin.clone(),
        renderer.clone(),
        super::SuccessorMediaPermit(permit.clone()),
        authority.browser_owner.clone(),
    )
    .ok_or_else(|| "The captured Docs staging permit is unavailable".to_owned())
}

fn commit_in_recovery(
    snapshot: &Option<RecoveryAuthoritySnapshot>,
    recovery: &Option<(&RecoveryOpenTarget, NativeRequestOwner)>,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let apply = || match snapshot {
        Some(s) => s
            .with_current(commit)
            .ok_or_else(|| "The recovery authority was replaced".to_owned())?,
        None => commit(),
    };
    match recovery {
        Some((target, registered)) => match target.invocation_target() {
            Some(inv) => inv
                .with_registered_state(registered, apply)
                .ok_or_else(|| "The registered recovery target was replaced".to_owned())?,
            None => apply(),
        },
        None => apply(),
    }
}

impl NativeOwnedEffects {
    fn emit_fenced(
        &self,
        view: ViewId,
        generation: &RendererGeneration,
        channel: &str,
        args: Vec<IpcValue>,
        expired: &str,
        admit: impl FnOnce(
            &mut dyn FnMut() -> Result<Option<crate::ipc::outlet::DrainTicket>, String>,
        ) -> Option<Result<Option<crate::ipc::outlet::DrainTicket>, String>>,
    ) -> Result<(), String> {
        let mut frame = Some(shell_core::outlet::event_frame(channel, &args));
        let ipc = self
            .cx
            .app
            .try_state::<crate::ipc::Ipc>()
            .ok_or("IPC output is not ready.")?;
        let outlet = ipc.outlet.clone();
        let queued = admit(&mut || {
            let frame = frame
                .take()
                .ok_or("The event frame was already enqueued.")?;
            outlet.enqueue_generation_fenced(view, generation, frame)
        })
        .ok_or_else(|| expired.to_owned())??;
        drain_event(queued);
        Ok(())
    }

    fn emit_at(
        &self,
        participants: &[NativeRequestOwner],
        index: usize,
        channel: &str,
        args: Vec<IpcValue>,
        expired: &str,
        admit: impl FnOnce(
            &mut dyn FnMut() -> Result<Option<crate::ipc::outlet::DrainTicket>, String>,
        ) -> Option<Result<Option<crate::ipc::outlet::DrainTicket>, String>>,
    ) -> Result<(), String> {
        let target = participants
            .get(index)
            .ok_or("The captured event target is unavailable.")?;
        let generation = target
            .context
            .renderer()
            .ok_or("Renderer document is no longer available.")?;
        self.emit_fenced(target.view, generation, channel, args, expired, admit)
    }

    fn emit_saved_at(
        &self,
        participants: &[NativeRequestOwner],
        index: usize,
        channel: &str,
        args: Vec<IpcValue>,
        admit: impl FnOnce(
            &mut dyn FnMut(&NativeSavedInput) -> Result<(), String>,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        let target = participants
            .get(index)
            .ok_or("The captured event target is unavailable.")?;
        let generation = target
            .context
            .renderer()
            .ok_or("Renderer document is no longer available.")?;
        let mut frame = Some(shell_core::outlet::event_frame(channel, &args));
        let ipc = self
            .cx
            .app
            .try_state::<crate::ipc::Ipc>()
            .ok_or("IPC output is not ready.")?;
        let mut queued = None;
        admit(&mut |_| {
            let frame = frame
                .take()
                .ok_or("The saved document event was already enqueued.")?;
            queued = Some(
                ipc.outlet
                    .enqueue_generation_fenced(target.view, generation, frame)?,
            );
            Ok(())
        })?;
        drain_event(queued.ok_or("The saved document event was not admitted.")?);
        Ok(())
    }

    fn post_ui_admitted(
        &self,
        action: Box<dyn FnOnce() -> Result<(), String> + Send>,
        done: Box<dyn FnOnce(Result<(), String>) + Send>,
        expired: &'static str,
        admit: impl FnOnce(
            Box<dyn FnOnce() -> Result<(), String> + Send>,
        ) -> Option<Box<dyn FnOnce() -> Result<(), String> + Send>>
        + Send
        + 'static,
    ) {
        self.cx.ui.post(Box::new(move || {
            let result = admit(action)
                .ok_or_else(|| expired.to_owned())
                .and_then(|action| action());
            done(result);
        }));
    }
}

macro_rules! delegate_effect {
    (
        $(
            fn $name:ident ( &self $(, $arg:ident : $ty:ty )* ) -> Result<(), String>
            => $call:expr ; $err:expr ;
        )*
    ) => {
        $(
            fn $name(&self $(, $arg: $ty)*) -> Result<(), String> {
                $call.ok_or_else(|| $err.to_owned())?
            }
        )*
    };
}

macro_rules! delegate_post_ui {
    ($(
        $name:ident ($($arg:ident : $ty:ty),*) => $err:expr ; |$a:ident| $body:expr ;
    )*) => {
        $(
            fn $name(
                &self,
                $($arg: $ty,)*
                action: Box<dyn FnOnce() -> Result<(), String> + Send>,
                done: Box<dyn FnOnce(Result<(), String>) + Send>,
            ) {
                self.post_ui_admitted(action, done, $err, move |$a| $body);
            }
        )*
    };
    (checked $(
        $name:ident ($($arg:ident : $ty:ty),*) => |$ui:ident, $a:ident| $body:expr ;
    )*) => {
        $(
            fn $name(
                &self,
                $($arg: $ty,)*
                action: Box<dyn FnOnce() -> Result<(), String> + Send>,
                done: Box<dyn FnOnce(Result<(), String>) + Send>,
            ) {
                let ui = self.cx.ui.clone();
                let $ui = ui.clone();
                ui.post(Box::new(move || {
                    let $a = action;
                    let result = ($body).and_then(|result| result);
                    done(result);
                }));
            }
        )*
    };
}

macro_rules! delegate_emit_at {
    (
        $(
            $name:ident ( $($arg:ident : $ty:ty),* ; $part:ident ; $($extra:ident : $ety:ty),* )
            => $err:expr ; |$cancel:ident, $pending:ident, $f:ident| $body:expr ;
        )*
    ) => {
        $(
            fn $name(
                &self,
                $($arg: $ty,)*
                $part: &[NativeRequestOwner],
                target: usize,
                $cancel: &CancelToken,
                $pending: &CancelToken,
                $($extra: $ety,)*
                channel: &str,
                args: Vec<IpcValue>,
            ) -> Result<(), String> {
                self.emit_at($part, target, channel, args, $err, |$f| $body)
            }
        )*
    };
}

impl OwnedEffects for NativeOwnedEffects {
    fn capture_owner(
        &self,
        view: ViewId,
        expected: &RendererGeneration,
    ) -> Result<NativeRequestOwner, String> {
        capture_owner(&self.cx.views, view, expected)
    }

    fn with_exact_browser_owner_effect(
        &self,
        expected: &NativeBrowserOwner,
        actual: &NativeRequestOwner,
        cancel: &CancelToken,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let authority = proof(actual).ok_or("The authenticated browser owner is unavailable.")?;
        if !authority
            .browser_owner
            .as_ref()
            .is_some_and(|owner| owner.same_owner(expected))
        {
            return Err("The authenticated browser owner does not match.".into());
        }
        let renderer = actual
            .context
            .renderer()
            .ok_or("The authenticated renderer is unavailable.")?;
        let slot = self
            .cx
            .views
            .capture_browser_owner(actual.view, &authority.origin, renderer, expected)
            .ok_or("The captured browser record is unavailable.")?;
        with_many_owner_effect_extra(actual, &[], cancel, cancel, &[], || {
            expected.reservation().with_owner(expected, |transition| {
                if !slot.matches(transition) {
                    return Err("The captured browser owner was replaced.".into());
                }
                effect()
            })
        })
        .ok_or_else(|| "The authenticated browser owner expired.".to_owned())?
    }

    fn docs_document_identity(&self, owner: &NativeRequestOwner) -> Option<(ViewId, u64)> {
        let identity = proof(owner)?.docs_permit.as_ref()?.owner();
        Some((ViewId(identity.view), identity.generation))
    }

    fn with_native_saved_target_seed(
        &self,
        target: &NativeSavedTarget,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut(&NativeSavedInput) -> Result<(), String>,
    ) -> Result<(), String> {
        super::saved_target::with_saved_target_seed_effect(
            target,
            participants,
            cancel,
            pending,
            additional,
            effect,
        )
    }

    fn with_native_saved_document_input(
        &self,
        document: &NativeSavedDocument,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut(&NativeSavedInput) -> Result<(), String>,
    ) -> Result<(), String> {
        super::saved_target::with_saved_document_input_effect(
            document,
            participants,
            cancel,
            pending,
            additional,
            effect,
        )
    }

    fn emit_native_saved_document_input(
        &self,
        document: &NativeSavedDocument,
        participants: &[NativeRequestOwner],
        target: usize,
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        self.emit_saved_at(participants, target, channel, args, |f| {
            self.with_native_saved_document_input(
                document,
                participants,
                cancel,
                pending,
                additional,
                f,
            )
        })
    }

    fn post_ui_native_saved_document_input(
        &self,
        document: NativeSavedDocument,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        action: Box<dyn FnOnce() -> Result<(), String> + Send>,
        done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        let take_admitted =
            |doc: &NativeSavedDocument,
             parts: &[NativeRequestOwner],
             cancel: &CancelToken,
             pending: &CancelToken,
             extra: &[CancelToken],
             action: Box<dyn FnOnce() -> Result<(), String> + Send>,
             err_dup: &str,
             err_missing: &str|
             -> Result<Box<dyn FnOnce() -> Result<(), String> + Send>, String> {
                let controls: Vec<_> = extra.iter().collect();
                let mut slot = Some(action);
                let mut accepted = None;
                super::saved_target::with_saved_document_input_effect(
                    doc,
                    parts,
                    cancel,
                    pending,
                    &controls,
                    &mut |_| {
                        accepted = Some(slot.take().ok_or(err_dup)?);
                        Ok(())
                    },
                )?;
                accepted.ok_or_else(|| err_missing.to_owned())
            };
        let action = match take_admitted(
            &document,
            &participants,
            &cancel,
            &pending,
            &additional,
            action,
            "The saved UI action was already accepted.",
            "The saved UI action was not accepted.",
        ) {
            Ok(action) => action,
            Err(error) => return done(Err(error)),
        };
        self.cx.ui.post(Box::new(move || {
            let result = take_admitted(
                &document,
                &participants,
                &cancel,
                &pending,
                &additional,
                action,
                "The saved UI action was already consumed.",
                "The saved UI action was not admitted.",
            )
            .and_then(|action| action());
            done(result);
        }));
    }

    fn emit_native_saved_document_same_origin(
        &self,
        document: &NativeSavedDocument,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        participants: &[NativeRequestOwner],
        target: usize,
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        self.emit_saved_at(participants, target, channel, args, |f| {
            self.with_native_saved_document_same_origin(
                document,
                actual,
                actual_cancel,
                participants,
                cancel,
                pending,
                additional,
                f,
            )
        })
    }

    fn with_native_saved_document_same_origin(
        &self,
        document: &NativeSavedDocument,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut(&NativeSavedInput) -> Result<(), String>,
    ) -> Result<(), String> {
        super::saved_target::with_native_saved_document_same_origin(
            document,
            actual,
            actual_cancel,
            participants,
            cancel,
            pending,
            additional,
            effect,
        )
    }

    fn with_native_saved_document_transition(
        &self,
        document: &NativeSavedDocument,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut(
            &NativeSavedInput,
            &mut AdmittedDocumentRetirement<'_>,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        super::saved_target::with_native_saved_document_transition(
            document,
            actual,
            actual_cancel,
            participants,
            cancel,
            pending,
            additional,
            effect,
        )
    }

    delegate_effect! {
        fn with_native_command_preparation_effect(
            &self, operation: &NativeInvocationOperation, expected: &NativeEditorCommand,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_command_preparation_effect(operation, expected, participants, cancel, pending, effect);
            "The captured native command is no longer available.";

        fn with_startup_command_target_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            child: &NativeInvocationOperation, expected: &NativeEditorCommand,
            document: &NativeInvocationDocument, owner: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_command_target_effect(startup, shell, child, expected, document, owner, participants, cancel, pending, effect);
            "The captured startup command target is no longer available.";

        fn with_startup_command_creation_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            child: &NativeInvocationOperation, expected: &NativeEditorCommand,
            created: &RendererGeneration, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_command_creation_effect(startup, shell, child, expected, created, participants, cancel, pending, effect);
            "The captured startup command constructor is no longer available.";

        fn with_startup_command_preparation_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            child: &NativeInvocationOperation, expected: &NativeEditorCommand,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_command_preparation_effect(startup, shell, child, expected, participants, cancel, pending, effect);
            "The captured startup command is no longer available.";

        fn with_native_command_creation_effect(
            &self, operation: &NativeInvocationOperation, expected: &NativeEditorCommand,
            created: &RendererGeneration, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_command_creation_effect(operation, expected, created, participants, cancel, pending, effect);
            "The captured native command is no longer available.";

        fn with_native_command_target_effect(
            &self, operation: &NativeInvocationOperation, expected: &NativeEditorCommand,
            document: &NativeInvocationDocument, owner: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_command_target_effect(operation, expected, document, owner, participants, cancel, pending, effect);
            "The captured native command target is no longer available.";

        fn with_created_effect(
            &self, source: &NativeRequestOwner, created: &RendererGeneration,
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => super::with_created_effect(source, created, cancel, pending, effect);
            "Renderer document is no longer available.";

        fn with_created_many_effect(
            &self, source: &NativeRequestOwner, participants: &[NativeRequestOwner],
            created: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_created_many_effect(source, participants, created, cancel, pending, effect);
            "Renderer document is no longer available.";

        fn with_owned_effect(
            &self, origin: &NativeRequestOwner, destination: &NativeRequestOwner,
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_paired_effect(origin, destination, cancel, pending, effect);
            "Renderer document is no longer available.";

        fn with_owned_transition(
            &self, origin: &NativeRequestOwner, destination: &NativeRequestOwner,
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>
        ) -> Result<(), String>
        => with_many_owner_transition(origin, std::slice::from_ref(destination), cancel, pending, effect);
            "Renderer document is no longer available.";

        fn with_owned_transition_many(
            &self, origin: &NativeRequestOwner, destinations: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>
        ) -> Result<(), String>
        => with_many_owner_transition(origin, destinations, cancel, pending, effect);
            "Renderer document is no longer available.";

        fn with_owned_effect_many(
            &self, origin: &NativeRequestOwner, destinations: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_many_owner_transition(origin, destinations, cancel, pending, |_| effect());
            "Renderer document is no longer available.";

        fn with_owned_effect_many_extra(
            &self, origin: &NativeRequestOwner, destinations: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken, additional: &[&CancelToken],
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_many_owner_effect_extra(origin, destinations, cancel, pending, additional, effect);
            "Renderer document is no longer available.";

        fn with_native_invocation_effect(
            &self, document: &NativeInvocationDocument, origin: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_invocation_many_effect(document.target(), origin, participants, cancel, pending, effect);
            "The native invocation document is no longer available.";

        fn with_native_invocation_effect_extra(
            &self, document: &NativeInvocationDocument, origin: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            additional: &[&CancelToken], effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_invocation_fences(document.target(), origin, participants, None, &[], additional, cancel, pending, effect);
            "The native invocation document is no longer available.";

        fn with_native_operation_effect(
            &self, operation: &NativeInvocationOperation, origin: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_operation_effect(operation, origin, participants, cancel, pending, effect);
            "The startup operation is no longer available.";

        fn with_existing_document_save_effect(
            &self, binding: &NativeExistingDocumentBinding, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_native_invocation_operation_effect(binding.operation(), binding.owner(), participants, cancel, pending, effect);
            "The existing document save is no longer available.";

        fn with_existing_document_save_effect_extra(
            &self, binding: &NativeExistingDocumentBinding, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken, additional: &[&CancelToken],
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_existing_document_save_many_effect(binding, participants, cancel, pending, additional, effect);
            "The existing document save is no longer available.";

        fn with_startup_recovery_creation_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            child: &NativeInvocationOperation, created: &RendererGeneration,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_recovery_creation_effect(startup, shell, child, created, participants, cancel, pending, effect);
            "The startup recovery constructor is no longer available.";

        fn with_startup_recovery_seed_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            target: &NativeInvocationTarget, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_recovery_seed_effect(startup, shell, target, participants, cancel, pending, effect);
            "The startup recovery seed is no longer available.";

        fn with_startup_recovery_effect(
            &self, startup: &NativeInvocationOperation, shell: &NativeRequestOwner,
            child: &NativeInvocationDocument, owner: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_startup_recovery_effect(startup, shell, child, owner, participants, cancel, pending, effect);
            "The startup recovery document is no longer available.";

        fn with_command_recovery_target_effect(
            &self, command: &NativeInvocationOperation, child: &NativeInvocationDocument,
            owner: &NativeRequestOwner, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_command_recovery_target_effect(command, child, owner, participants, cancel, pending, effect);
            "The command recovery document is no longer available.";

        fn with_recovery_seed_effect(
            &self, target: &RecoveryOpenTarget, effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_seed_effect(target, effect);
            "The recovery constructor is no longer available.";

        fn with_recovery_seed_snapshot(
            &self, target: &RecoveryOpenTarget, snapshot: &RecoveryAuthoritySnapshot,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_seed_snapshot(target, snapshot, effect);
            "The recovery constructor is no longer available.";

        fn with_recovery_open_effect(
            &self, receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner,
            cancel: &CancelToken, effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_open_effect(receipt, receiver, cancel, effect);
            "The recovery document is no longer available.";

        fn with_recovery_open_snapshot(
            &self, receipt: &RecoverySeedReceipt, snapshot: &RecoveryAuthoritySnapshot,
            receiver: &NativeRequestOwner, participants: &[NativeRequestOwner],
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_open_service_snapshot(receipt, snapshot, receiver, participants, None, None, cancel, Some(pending), &[], effect);
            "The recovery document is no longer available.";

        fn with_recovery_open_effect_pending(
            &self, receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner,
            cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_open_service_effect(receipt, receiver, &[], None, None, cancel, Some(pending), effect);
            "The recovery document is no longer available.";

        fn with_recovery_open_effect_many(
            &self, receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_open_service_effect(receipt, receiver, participants, None, None, cancel, Some(pending), effect);
            "The recovery document is no longer available.";

        fn with_recovery_open_effect_many_extra(
            &self, receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner,
            participants: &[NativeRequestOwner], cancel: &CancelToken, pending: &CancelToken,
            additional: &[&CancelToken], effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_open_service_effect_extra(receipt, receiver, participants, None, None, cancel, Some(pending), additional, effect);
            "The recovery document is no longer available.";

        fn with_recovery_dialog_effect(
            &self, target: &RecoveryOpenTarget, dialog: &NativeRequestOwner,
            dialog_generation: &RendererGeneration, cancel: &CancelToken, pending: &CancelToken,
            effect: &mut dyn FnMut() -> Result<(), String>
        ) -> Result<(), String>
        => with_recovery_dialog_effect(target, dialog, dialog_generation, cancel, pending, effect);
            "The protected recovery dialog is no longer available.";
    }

    fn stage_saved_docs_media(
        &self,
        document: &NativeSavedDocument,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        original: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        stage: &dyn DocsMediaStage,
    ) -> Result<(), String> {
        let authority = saved_docs_origin(document, actual, original)?;
        let (lease, old, prepared_candidate, prior) =
            extract_docs_stage(stage, original, authority)?;
        let candidate = prepared_candidate.permit();
        let renderer = original
            .context
            .renderer()
            .ok_or("The original Docs renderer is unavailable")?;
        let mut captured = Vec::with_capacity(participants.len() + 5);
        captured.extend_from_slice(participants);
        captured.extend([
            document.owner().clone(),
            actual.clone(),
            original.clone(),
            make_staging_owner(original.view, authority, renderer, candidate)?,
        ]);
        if let Some(prior) = prior.filter(|p| p.is_active()) {
            captured.push(make_staging_owner(
                original.view,
                authority,
                renderer,
                prior,
            )?);
        }
        let mut controls = Vec::with_capacity(additional.len() + 1);
        controls.push(actual_cancel);
        controls.extend_from_slice(additional);
        let target = document.target();
        let mut notifications = DeferredMediaLoss::default();
        let result = super::saved_target::with_prepared_saved_target_media(
            target,
            &captured,
            cancel,
            pending,
            &controls,
            |admit| {
                lease.with_prepared_stage(old, prior, prepared_candidate, |prepared| {
                    let retirement_target = prepared.retirement_target().clone();
                    let mut prepared = Some(prepared);
                    admit(
                        Some((&retirement_target, candidate, &mut notifications)),
                        &mut |_, retirement| {
                            let retirement =
                                retirement.ok_or("Missing admitted Docs media retirement")?;
                            target.reservation().with_owner(target.browser(), |_| {
                                target
                                    .with_registered_state(document.owner(), || {
                                        prepared
                                            .take()
                                            .ok_or("The Docs media stage was already consumed")?
                                            .commit(retirement)
                                    })
                                    .ok_or("The registered saved document was replaced")?
                            })
                        },
                    )
                })?
            },
        );
        drop(notifications);
        result
    }

    fn transition_saved_docs_media(
        &self,
        document: &NativeSavedDocument,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        original: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        transition: &dyn DocsMediaTransition,
        retain: &mut dyn FnMut(
            &NativeRequestOwner,
            &mut dyn FnMut() -> Result<(), String>,
        ) -> Result<(), String>,
        before_notify: &mut dyn FnMut(
            &NativeSavedDocument,
            &NativeRequestOwner,
        ) -> Result<(), String>,
    ) -> Result<(NativeSavedDocument, NativeRequestOwner), String> {
        let authority = saved_docs_origin(document, actual, original)?;
        let (lease, old, successor) = extract_docs_transition(transition, original, authority)?;
        let registered = document.owner();
        let registered_proof =
            proof(registered).ok_or("The registered saved document is unavailable")?;
        let renderer = original
            .context
            .renderer()
            .ok_or("The original Docs renderer is unavailable")?;
        let fresh_owner = |source: &NativeRequestOwner,
                           source_proof: &NativeOwnerAuthority|
         -> Result<NativeRequestOwner, String> {
            if source_proof._asset_loss.is_some() || source_proof._slides_loss.is_some() {
                return Err(
                    "The captured Docs owner has incompatible native lifetime evidence".into(),
                );
            }
            let base = super::owner_with_browser(
                source.view,
                source_proof.origin.clone(),
                renderer.clone(),
                super::SuccessorMediaPermit(successor.clone()),
                source_proof.browser_owner.clone(),
            )
            .ok_or("The staged Docs owner is unavailable")?;
            let context = source
                .context
                .with_media_successor_base(&base.context)
                .ok_or("The captured Docs owner cannot retain its native constraints")?;
            Ok(NativeRequestOwner {
                view: source.view,
                context,
            })
        };
        let transfer_if_docs = |src: &NativeRequestOwner,
                                src_proof: &NativeOwnerAuthority,
                                role: &str|
         -> Result<NativeRequestOwner, String> {
            match src_proof.docs_permit.as_ref() {
                Some(p) if p.same_session(old) => fresh_owner(src, src_proof),
                Some(_) => Err(format!("The {role} Docs media owner was replaced")),
                None if src_proof.docs_bound => {
                    Err(format!("The {role} Docs media owner is unavailable"))
                }
                None => Ok(src.clone()),
            }
        };
        let next_owner = fresh_owner(original, authority)?;
        let next_registered = transfer_if_docs(registered, registered_proof, "registered saved")?;
        let reply = actual
            .context
            .request_authority::<crate::ipc::ReplyAuthority>()
            .ok_or("The native request reply authority is unavailable")?;
        if actual.dispatcher_cancellation_for(actual_cancel).is_none() {
            return Err("The saved Docs request cancellation does not match its ingress".into());
        }
        let actual_proof = proof(actual).ok_or("The calling renderer is unavailable")?;
        let next_actual = transfer_if_docs(actual, actual_proof, "calling")?;
        let prepared_successor = document.prepare_owner_successor(next_registered.clone())?;
        let mut captured = Vec::with_capacity(participants.len() + 6);
        captured.extend_from_slice(participants);
        captured.extend([
            registered.clone(),
            actual.clone(),
            original.clone(),
            next_owner.clone(),
            next_registered,
            next_actual.clone(),
        ]);
        let mut controls = Vec::with_capacity(additional.len() + 1);
        controls.push(actual_cancel);
        controls.extend_from_slice(additional);
        let target = document.target();
        let mut notifications = DeferredMediaLoss::default();
        let mut committed = None;
        let result = catch_unwind(AssertUnwindSafe(|| {
            super::saved_target::with_prepared_saved_target_media(
                target,
                &captured,
                cancel,
                pending,
                &controls,
                |admit| {
                    lease.with_staged_transition(old, successor, |staged| {
                        let mut staged = Some(staged);
                        admit(
                            Some((old, successor, &mut notifications)),
                            &mut |_, retirement| {
                                let retirement =
                                    retirement.ok_or("Missing admitted Docs media retirement")?;
                                target.reservation().with_owner(target.browser(), |browser| {
                                    let mut guard =
                                        Some(prepared_successor.validate_in_transition(browser)?);
                                    let mut commit = || {
                                        reply.with_media_transfer(
                                            actual,
                                            actual_cancel,
                                            next_actual.clone(),
                                            || {
                                                staged
                                                    .take()
                                                    .ok_or(
                                                        "The Docs media transition was already consumed",
                                                    )?
                                                    .commit(retirement)?;
                                                committed = Some((
                                                    guard
                                                        .take()
                                                        .expect("validated saved Docs successor")
                                                        .commit(),
                                                    next_actual.clone(),
                                                ));
                                                Ok(())
                                            },
                                        )
                                    };
                                    retain(&next_owner, &mut commit)?;
                                    if committed.is_none() {
                                        return Err(
                                            "The Docs media transition was not committed".into(),
                                        );
                                    }
                                    Ok(())
                                })
                            },
                        )
                    })?
                },
            )
        }));
        let notify = catch_unwind(AssertUnwindSafe(|| match committed.as_ref() {
            Some((s, a)) => before_notify(s, a),
            None => Ok(()),
        }));
        drop(notifications);
        match (result, notify) {
            (Err(p), _) | (Ok(_), Err(p)) => resume_unwind(p),
            (Ok(r), Ok(n)) => {
                r?;
                n?;
                committed.ok_or_else(|| "The saved Docs successor was not committed".into())
            }
        }
    }

    fn stage_docs_media(
        &self,
        original: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        stage: &dyn DocsMediaStage,
        recovery: Option<&RecoverySeedReceipt>,
    ) -> Result<(), String> {
        let authority = proof(original).ok_or("The original Docs owner is unavailable")?;
        let (lease, old, prepared_candidate, prior) =
            extract_docs_stage(stage, original, authority)?;
        let candidate = prepared_candidate.permit();
        let snapshot = recovery
            .map(|r| r.target().authority_snapshot())
            .transpose()?;
        let (recovery, extra_generations, extra_cancellation, extra_owners) =
            media_recovery_fences(recovery, snapshot.as_ref(), original)?;
        let renderer = original
            .context
            .renderer()
            .ok_or("The original Docs renderer is unavailable")?;
        let mut captured = Vec::with_capacity(participants.len() + 2);
        captured.extend_from_slice(participants);
        captured.extend(extra_owners);
        captured.push(make_staging_owner(
            original.view,
            authority,
            renderer,
            candidate,
        )?);
        if let Some(prior) = prior.filter(|p| p.is_active()) {
            captured.push(make_staging_owner(
                original.view,
                authority,
                renderer,
                prior,
            )?);
        }
        let mut notifications = DeferredMediaLoss::default();
        let result = lease.with_prepared_stage(old, prior, prepared_candidate, |prepared| {
            let retirement_target = prepared.retirement_target().clone();
            with_many_owner_generations_media_transition(
                original,
                &captured,
                None,
                &extra_generations,
                &extra_cancellation,
                cancel,
                pending,
                Some((&retirement_target, candidate, &mut notifications)),
                |_, retirement| {
                    let admitted = retirement.ok_or("Missing admitted Docs media staging gate")?;
                    commit_in_recovery(&snapshot, &recovery, || prepared.commit(admitted))
                },
            )
            .ok_or("The captured Docs staging authority expired")?
        });
        drop(notifications);
        result?
    }

    fn transition_docs_media(
        &self,
        original: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        transition: &dyn DocsMediaTransition,
        recovery: Option<&RecoverySeedReceipt>,
        retain: &mut dyn FnMut(
            &NativeRequestOwner,
            &mut dyn FnMut() -> Result<(), String>,
        ) -> Result<(), String>,
    ) -> Result<NativeRequestOwner, String> {
        let authority = proof(original).ok_or("The original Docs owner is unavailable")?;
        let (lease, old, successor) = extract_docs_transition(transition, original, authority)?;
        let snapshot = recovery
            .map(|r| r.target().authority_snapshot())
            .transpose()?;
        let (recovery, extra_generations, extra_cancellation, extra_owners) =
            media_recovery_fences(recovery, snapshot.as_ref(), original)?;
        let renderer = original
            .context
            .renderer()
            .ok_or("The original Docs renderer is unavailable")?
            .clone();
        let mut next_owner = super::owner_with_browser(
            original.view,
            authority.origin.clone(),
            renderer,
            super::SuccessorMediaPermit(successor.clone()),
            authority.browser_owner.clone(),
        )
        .ok_or("The staged Docs owner is unavailable")?;
        if let Some(document) = original.context.document_lease() {
            next_owner.context = next_owner.context.with_document_lease(document.clone());
        }
        let mut captured = Vec::with_capacity(participants.len() + 1);
        captured.extend_from_slice(participants);
        captured.extend(extra_owners);
        captured.push(next_owner.clone());
        let mut notifications = DeferredMediaLoss::default();
        let result = lease.with_staged_transition(old, successor, |staged| {
            with_many_owner_generations_media_transition(
                original,
                &captured,
                None,
                &extra_generations,
                &extra_cancellation,
                cancel,
                pending,
                Some((old, successor, &mut notifications)),
                |_, retirement| -> Result<(), String> {
                    let admitted = retirement.ok_or("Missing admitted Docs media retirement")?;
                    let mut staged = Some(staged);
                    let mut committed = false;
                    let mut commit = || {
                        let mut apply_transition = || -> Result<(), String> {
                            let staged = staged
                                .take()
                                .ok_or("The Docs media transition was already consumed")?;
                            commit_in_recovery(&snapshot, &recovery, || staged.commit(admitted))?;
                            committed = true;
                            Ok(())
                        };
                        match original
                            .context
                            .request_authority::<crate::ipc::ReplyAuthority>()
                        {
                            Some(reply) => reply.with_media_transfer(
                                original,
                                cancel,
                                next_owner.clone(),
                                apply_transition,
                            ),
                            None => apply_transition(),
                        }
                    };
                    retain(&next_owner, &mut commit)?;
                    if !committed {
                        return Err("The Docs media transition was not committed".into());
                    }
                    Ok(())
                },
            )
            .ok_or("The captured Docs media authority expired")?
        });
        drop(notifications);
        result??;
        Ok(next_owner)
    }

    fn with_same_native_origin_effect(
        &self,
        expected: &NativeRequestOwner,
        actual: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional_cancellation: &[&CancelToken],
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if !same_owner_origin(expected, actual) {
            return Err("The native document origin does not match.".into());
        }
        let mut captured = Vec::with_capacity(participants.len() + 1);
        captured.push(actual.clone());
        captured.extend_from_slice(participants);
        with_many_owner_effect_extra(
            expected,
            &captured,
            cancel,
            pending,
            additional_cancellation,
            effect,
        )
        .ok_or_else(|| "Renderer document is no longer available.".to_owned())?
    }

    fn emit_owned(
        &self,
        origin: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        cancel: &CancelToken,
        pending: &CancelToken,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        let generation = destination
            .context
            .renderer()
            .ok_or("Renderer document is no longer available.")?;
        self.emit_fenced(
            destination.view,
            generation,
            channel,
            args,
            "Renderer document is no longer available.",
            |f| with_paired_effect(origin, destination, cancel, pending, f),
        )
    }

    delegate_emit_at! {
        emit_owned_many(origin: &NativeRequestOwner; destinations;)
            => "Renderer document is no longer available.";
            |cancel, pending, f| with_many_owner_transition(origin, destinations, cancel, pending, |_| f());
        emit_owned_many_extra(origin: &NativeRequestOwner; destinations; additional: &[&CancelToken])
            => "Renderer document is no longer available.";
            |cancel, pending, f| with_many_owner_effect_extra(origin, destinations, cancel, pending, additional, f);
        emit_native_command_creation_many(operation: &NativeInvocationOperation, expected: &NativeEditorCommand, created: &RendererGeneration; participants;)
            => "The native command creation is no longer available.";
            |cancel, pending, f| with_native_command_creation_effect(operation, expected, created, participants, cancel, pending, f);
        emit_native_invocation_many(document: &NativeInvocationDocument, origin: &NativeRequestOwner; participants;)
            => "The native invocation document is no longer available.";
            |cancel, pending, f| with_native_invocation_many_effect(document.target(), origin, participants, cancel, pending, f);
        emit_native_operation_many(operation: &NativeInvocationOperation, origin: &NativeRequestOwner; participants;)
            => "The startup operation is no longer available.";
            |cancel, pending, f| with_startup_operation_effect(operation, origin, participants, cancel, pending, f);
        emit_existing_document_save_many(binding: &NativeExistingDocumentBinding; participants;)
            => "The existing document save is no longer available.";
            |cancel, pending, f| with_native_invocation_operation_effect(binding.operation(), binding.owner(), participants, cancel, pending, f);
        emit_existing_document_save_many_extra(binding: &NativeExistingDocumentBinding; participants; additional: &[&CancelToken])
            => "The existing document save is no longer available.";
            |cancel, pending, f| with_existing_document_save_many_effect(binding, participants, cancel, pending, additional, f);
        emit_startup_recovery_many(startup: &NativeInvocationOperation, shell: &NativeRequestOwner, child: &NativeInvocationDocument, owner: &NativeRequestOwner; participants;)
            => "The startup recovery document is no longer available.";
            |cancel, pending, f| with_startup_recovery_effect(startup, shell, child, owner, participants, cancel, pending, f);
        emit_native_save_revision_snapshot(snapshot: &NativeSaveRevisionSnapshot; participants; additional: &[&CancelToken])
            => "The native save snapshot was replaced.";
            |cancel, pending, f| with_native_save_revision_snapshot(snapshot, participants, cancel, pending, additional, f);
        emit_recovery_open_many(receipt: &RecoverySeedReceipt, receiver: &NativeRequestOwner; participants;)
            => "The recovery document is no longer available.";
            |cancel, pending, f| with_recovery_open_service_effect(receipt, receiver, participants, None, None, cancel, Some(pending), f);
        emit_recovery_open_snapshot(receipt: &RecoverySeedReceipt, snapshot: &RecoveryAuthoritySnapshot, receiver: &NativeRequestOwner; participants;)
            => "The recovery document is no longer available.";
            |cancel, pending, f| with_recovery_open_service_snapshot(receipt, snapshot, receiver, participants, None, None, cancel, Some(pending), &[], f);
    }

    fn with_prepared_saved_publication(
        &self,
        publication: &SavedPublication,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        use_plan: &mut dyn FnMut(
            &mut dyn FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut owners = Vec::new();
        let mut controls = Vec::new();
        let mut generations = Vec::new();
        collect_publication_fences(
            publication,
            Clone::clone,
            &mut owners,
            &mut generations,
            &mut controls,
        );
        owners.extend_from_slice(participants);
        controls.extend_from_slice(additional);
        let mut plan = prepare_many_owner_generations_transition(
            publication.source_owner(),
            &owners,
            None,
            &generations,
            &controls,
            cancel,
            pending,
        )
        .ok_or("The saved publication authority is unavailable")?;
        let mut attempted = false;
        let mut admitted = false;
        let mut panic_payload = None;
        let mut admit = |effect: &mut dyn FnMut() -> Result<(), String>| {
            if attempted {
                return Err("The saved publication plan was already consumed".into());
            }
            attempted = true;
            let result = plan
                .with_live(|_| match catch_unwind(AssertUnwindSafe(&mut *effect)) {
                    Ok(result) => result,
                    Err(payload) => {
                        panic_payload = Some(payload);
                        Err("The saved publication effect panicked".into())
                    }
                })
                .ok_or_else(|| "The saved publication authority expired".to_owned())?;
            admitted = result.is_ok();
            result
        };
        let result = catch_unwind(AssertUnwindSafe(|| use_plan(&mut admit)));
        drop(plan);
        if let Some(payload) = panic_payload {
            resume_unwind(payload);
        }
        match result {
            Err(payload) => resume_unwind(payload),
            Ok(Ok(())) if !admitted => Err("The saved publication plan was not admitted".into()),
            Ok(result) => result,
        }
    }

    fn with_existing_document_same_origin_effect(
        &self,
        binding: &NativeExistingDocumentBinding,
        actual: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if !same_owner_origin(binding.owner(), actual) {
            return Err("The native document origin does not match.".into());
        }
        let mut captured = Vec::with_capacity(participants.len() + 1);
        captured.push(actual.clone());
        captured.extend_from_slice(participants);
        with_existing_document_save_many_effect(
            binding, &captured, cancel, pending, additional, effect,
        )
        .ok_or_else(|| "The existing document save is no longer available.".to_owned())?
    }

    fn with_saved_reload_acceptance_effect(
        &self,
        input: &NativeSavedInput,
        path: &NativeSavedPath,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if !path.matches_publication(input.output()) {
            return Err("The PDF reload publication changed".into());
        }
        if matches!(path, NativeSavedPath::Selected(_))
            && !input.output().commit().same_commit(input.source_commit())
        {
            return Err("The PDF reload input does not match its selected publication".into());
        }
        let (snapshot, moved) = preflight_saved_path(path)?;
        let mut owners = participants.to_vec();
        let mut controls = additional.to_vec();
        if let Some(snapshot) = &snapshot {
            owners.extend_from_slice(snapshot.participants());
            controls.extend(snapshot.controls().iter());
        }
        self.with_prepared_saved_publication(
            input.output(),
            &owners,
            cancel,
            pending,
            &controls,
            &mut |admit| match &snapshot {
                Some(snapshot) => shell_ipc_a::drive::with_committed_reopen_snapshot(
                    snapshot,
                    moved,
                    input.source_commit(),
                    &mut || admit(effect),
                ),
                None => admit(effect),
            },
        )
    }

    fn with_native_save_reload_completion_effect(
        &self,
        handoff: &NativeSaveReloadHandoff,
        loaded: &NativeRequestOwner,
        before_notify: &mut dyn FnMut(),
        effect: &mut dyn FnMut(&mut AdmittedPdfReloadRetirement<'_, '_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut participants = handoff.completion_participants(loaded)?;
        let mut controls = vec![
            handoff.cancel(),
            handoff.pending(),
            handoff.browser_loss(),
            handoff.reservation_loss(),
        ];
        let mut generations = Vec::new();
        collect_publication_fences(
            handoff.publication(),
            |owner| {
                if handoff.retires(owner) {
                    loaded.clone()
                } else {
                    owner.clone()
                }
            },
            &mut participants,
            &mut generations,
            &mut controls,
        );
        controls.extend(handoff.additional().iter());
        let owners: Vec<_> = std::iter::once(loaded).chain(participants.iter()).collect();
        let extra_pdf = [
            handoff
                .predecessor()
                .pdf_document()
                .ok_or("The previous PDF slot is unavailable.")?,
            handoff
                .predecessor()
                .pdf_revision()
                .ok_or("The previous PDF revision is unavailable.")?,
        ];
        let mut plan = prepare_owner_plan(&owners, None, &generations, &extra_pdf, &controls)?;
        let mut pdf_retirement = plan
            .pdf
            .prepare_reload_retirement(handoff.predecessor(), loaded)?;
        let result = catch_unwind(AssertUnwindSafe(|| {
            plan.with_outer_and_pdf(None, |_, _, pdf, controls| {
                pdf.with_live_reloading(&mut pdf_retirement, |retirement| {
                    controls.with_active(|| {
                        effect(retirement)?;
                        if !retirement.is_retired() {
                            return Err("The PDF predecessor was not retired.".into());
                        }
                        handoff.record_completion_admitted(loaded, retirement)
                    })
                })
                .flatten()
            })
            .ok_or("The native save reload completion is no longer available.")?
        }));
        let cleanup = catch_unwind(AssertUnwindSafe(before_notify));
        drop(pdf_retirement);
        match (result, cleanup) {
            (Err(p), _) | (Ok(_), Err(p)) => resume_unwind(p),
            (Ok(r), Ok(())) => r,
        }
    }

    fn with_native_save_reload_parser_effect(
        &self,
        handoff: &NativeSaveReloadHandoff,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        effect: &mut dyn FnMut(&NativeSavedInput) -> Result<(), String>,
    ) -> Result<(), String> {
        let registered = handoff
            .completed_owner()
            .ok_or("The PDF reload successor is not registered")?;
        proof(&registered).ok_or("The registered PDF native origin is unavailable")?;
        proof(actual).ok_or("The PDF parser native origin is unavailable")?;
        if !same_owner_origin(&registered, actual) {
            return Err("The PDF parser does not match the registered successor".into());
        }
        let mut owners = handoff.completion_participants(&registered)?;
        owners.push(actual.clone());
        let mut controls = vec![
            handoff.browser_loss(),
            handoff.reservation_loss(),
            handoff.pending(),
        ];
        controls.extend(handoff.additional().iter());
        if matches!(handoff.path(), NativeSavedPath::Selected(_))
            && !handoff
                .publication()
                .commit()
                .same_commit(handoff.input().source_commit())
        {
            return Err("The PDF reload input does not match its selected publication".into());
        }
        let (drive, moved) = preflight_saved_path(handoff.path())?;
        let map_owner = |owner: &NativeRequestOwner| {
            if handoff.retires(owner) {
                registered.clone()
            } else {
                owner.clone()
            }
        };
        if let Some(snapshot) = &drive {
            owners.extend(snapshot.participants().iter().map(map_owner));
            controls.extend(snapshot.controls().iter());
        }
        let mut generations = Vec::new();
        collect_publication_fences(
            handoff.publication(),
            map_owner,
            &mut owners,
            &mut generations,
            &mut controls,
        );
        let mut plan = prepare_many_owner_generations_transition(
            &registered,
            &owners,
            None,
            &generations,
            &controls,
            actual_cancel,
            handoff.cancel(),
        )
        .ok_or("The PDF reload parser authority is unavailable")?;
        let mut panic_payload = None;
        let mut enter = || {
            plan.with_live(|_| {
                match catch_unwind(AssertUnwindSafe(|| {
                    handoff.with_completed_owner(&registered, &mut || effect(handoff.input()))
                })) {
                    Ok(result) => result,
                    Err(payload) => {
                        panic_payload = Some(payload);
                        Err("The PDF reload parser effect panicked".into())
                    }
                }
            })
            .ok_or_else(|| "The PDF reload parser authority is unavailable".to_owned())?
        };
        let result = catch_unwind(AssertUnwindSafe(|| match &drive {
            Some(snapshot) => shell_ipc_a::drive::with_committed_reopen_snapshot(
                snapshot,
                moved,
                handoff.input().source_commit(),
                &mut enter,
            ),
            None => enter(),
        }));
        drop(plan);
        if let Some(payload) = panic_payload {
            resume_unwind(payload);
        }
        match result {
            Ok(result) => result,
            Err(payload) => resume_unwind(payload),
        }
    }

    fn with_native_save_reload_reader_effect(
        &self,
        receipt: &NativeSaveReloadReceipt,
        actual: &NativeRequestOwner,
        actual_cancel: &CancelToken,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let registered = receipt.successor();
        proof(registered).ok_or("The registered PDF native origin is unavailable")?;
        proof(actual).ok_or("The PDF reader native origin is unavailable")?;
        if !same_owner_origin(registered, actual) {
            return Err("The PDF reader does not match the registered successor".into());
        }
        with_many_owner_transition(
            registered,
            std::slice::from_ref(actual),
            actual_cancel,
            actual_cancel,
            |_| effect(),
        )
        .ok_or_else(|| "The PDF successor document is unavailable".to_owned())?
    }

    fn with_native_save_reload_effect(
        &self,
        receipt: &NativeSaveReloadReceipt,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.with_native_save_reload_many_effect(
            receipt,
            receipt.successor(),
            &[],
            receipt.cancel(),
            receipt.pending(),
            effect,
        )
    }

    fn with_native_save_reload_many_effect_extra(
        &self,
        receipt: &NativeSaveReloadReceipt,
        owner: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let publication = receipt.publication();
        let mut owners = Vec::with_capacity(receipt.participants().len() + participants.len() + 3);
        owners.extend_from_slice(receipt.participants());
        owners.push(
            receipt
                .owner_after_reload(publication.source_owner())
                .clone(),
        );
        owners.push(receipt.owner_after_reload(owner).clone());
        owners.extend(
            participants
                .iter()
                .map(|o| receipt.owner_after_reload(o).clone()),
        );
        let mut controls = vec![
            receipt.browser_loss(),
            receipt.reservation_loss(),
            receipt.cancel(),
            receipt.pending(),
        ];
        controls.extend(receipt.additional().iter());
        controls.extend_from_slice(additional);
        let mut generations = Vec::new();
        collect_publication_fences(
            publication,
            |o| receipt.owner_after_reload(o).clone(),
            &mut owners,
            &mut generations,
            &mut controls,
        );
        with_many_owner_generations_transition(
            receipt.successor(),
            &owners,
            None,
            &generations,
            &controls,
            cancel,
            pending,
            |_| effect(),
        )
        .ok_or_else(|| "The completed native save reload is no longer available.".to_owned())?
    }

    fn commit_recovery_seed(
        &self,
        target: &RecoveryOpenTarget,
        enqueue: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<RecoverySeedReceipt, String> {
        commit_recovery_seed(target, enqueue)
    }

    fn commit_recovery_seed_snapshot(
        &self,
        target: &RecoveryOpenTarget,
        snapshot: &RecoveryAuthoritySnapshot,
        enqueue: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<RecoverySeedReceipt, String> {
        commit_recovery_seed_snapshot(target, snapshot, enqueue)
    }

    fn with_recovery_pdf_revision_transition(
        &self,
        receipt: &RecoverySeedReceipt,
        receiver: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        old: &PdfDocumentLease,
        successor: &PdfDocumentLease,
        renewal: &mut PreparedRecoveryAuthorityRenewal,
        before_notify: &mut dyn FnMut(),
        effect: &mut dyn FnMut(
            &mut AdmittedPdfRevisionRetirement<'_, '_>,
            &mut PreparedRecoveryAuthorityRenewal,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        with_recovery_pdf_revision_transition(
            receipt,
            receiver,
            participants,
            cancel,
            pending,
            old,
            successor,
            renewal,
            before_notify,
            effect,
        )
    }

    fn with_native_save_revision_transition(
        &self,
        prepared: &mut PreparedNativeSaveRevision,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[&CancelToken],
        before_notify: &mut dyn FnMut(),
        effect: &mut dyn FnMut(
            &mut AdmittedPdfRevisionSet<'_, '_>,
            &mut PreparedNativeSaveRevision,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        with_native_save_revision_transition(
            prepared,
            participants,
            cancel,
            pending,
            additional,
            before_notify,
            effect,
        )
    }

    delegate_post_ui! {
        post_ui_native_save_revision_snapshot(snapshot: NativeSaveRevisionSnapshot, participants: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken, additional: Vec<CancelToken>)
            => "The native save snapshot was replaced.";
            |a| { let c: Vec<_> = additional.iter().collect(); with_native_save_revision_snapshot(&snapshot, &participants, &cancel, &pending, &c, || a) };
        post_ui_recovery_open_many(receipt: RecoverySeedReceipt, receiver: NativeRequestOwner, participants: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken)
            => "The recovery document is no longer available.";
            |a| with_recovery_open_service_effect(&receipt, &receiver, &participants, None, None, &cancel, Some(&pending), || a);
        post_ui_existing_document_save(binding: NativeExistingDocumentBinding, participants: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken)
            => "The existing document save is no longer available.";
            |a| with_native_invocation_operation_effect(binding.operation(), binding.owner(), &participants, &cancel, &pending, || a);
        post_ui_existing_document_save_extra(binding: NativeExistingDocumentBinding, participants: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken, additional: Vec<CancelToken>)
            => "The existing document save is no longer available.";
            |a| { let c: Vec<_> = additional.iter().collect(); with_existing_document_save_many_effect(&binding, &participants, &cancel, &pending, &c, || a) };
        post_ui_owned_many_extra(origin: NativeRequestOwner, destinations: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken, additional: Vec<CancelToken>)
            => "Renderer document is no longer available.";
            |a| { let c: Vec<_> = additional.iter().collect(); with_many_owner_effect_extra(&origin, &destinations, &cancel, &pending, &c, || a) };
    }

    delegate_post_ui! {
        checked
        post_ui_owned_many(origin: NativeRequestOwner, destinations: Vec<NativeRequestOwner>, cancel: CancelToken, pending: CancelToken)
            => |ui, a| run_accepted_ui_many(ui.as_ref(), &origin, &destinations, &cancel, &pending, a);
        post_ui_owned(origin: NativeRequestOwner, destination: NativeRequestOwner, cancel: CancelToken, pending: CancelToken)
            => |ui, a| run_accepted_ui_pair(ui.as_ref(), &origin, &destination, &cancel, &pending, a);
    }

    fn settle_recovery_seed(
        &self,
        receipt: &RecoverySeedReceipt,
        receiver: &NativeRequestOwner,
        cancel: &CancelToken,
        result: Result<(), String>,
    ) -> Result<(), String> {
        let mut deferred = DeferredSettlement(None);
        with_recovery_open_effect(receipt, receiver, cancel, || {
            deferred.0 = Some(receipt.settle_from_admitted(result)?);
            Ok(())
        })
        .ok_or_else(|| "The recovery document is no longer available.".to_owned())?
    }

    fn settle_recovery_seed_snapshot(
        &self,
        receipt: &RecoverySeedReceipt,
        snapshot: &RecoveryAuthoritySnapshot,
        receiver: &NativeRequestOwner,
        cancel: &CancelToken,
        result: Result<(), String>,
    ) -> Result<(), String> {
        let mut deferred = DeferredSettlement(None);
        with_recovery_open_service_snapshot(
            receipt,
            snapshot,
            receiver,
            &[],
            None,
            None,
            cancel,
            None,
            &[],
            || {
                deferred.0 = Some(receipt.settle_from_admitted(result)?);
                Ok(())
            },
        )
        .ok_or_else(|| "The recovery document is no longer available.".to_owned())?
    }

    fn with_recovery_dialog_snapshot(
        &self,
        target: &RecoveryOpenTarget,
        snapshot: &RecoveryAuthoritySnapshot,
        dialog: &NativeRequestOwner,
        dialog_generation: &RendererGeneration,
        cancel: &CancelToken,
        pending: &CancelToken,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if !dialog
            .context
            .renderer()
            .is_some_and(|g| g.same_generation(dialog_generation))
        {
            return Err("The protected recovery dialog is no longer available.".into());
        }
        with_recovery_pre_navigation_snapshot(
            target,
            snapshot,
            Some(dialog_generation),
            Some(dialog),
            Some((cancel, pending)),
            effect,
        )
        .ok_or_else(|| "The protected recovery dialog is no longer available.".to_owned())?
    }

    fn emit_recovery_dialog(
        &self,
        target: &RecoveryOpenTarget,
        dialog: &NativeRequestOwner,
        dialog_generation: &RendererGeneration,
        cancel: &CancelToken,
        pending: &CancelToken,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        self.emit_fenced(
            dialog.view,
            dialog_generation,
            channel,
            args,
            "The protected recovery dialog is no longer available.",
            |f| with_recovery_dialog_effect(target, dialog, dialog_generation, cancel, pending, f),
        )
    }

    fn emit_recovery_dialog_snapshot(
        &self,
        target: &RecoveryOpenTarget,
        snapshot: &RecoveryAuthoritySnapshot,
        dialog: &NativeRequestOwner,
        dialog_generation: &RendererGeneration,
        cancel: &CancelToken,
        pending: &CancelToken,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        if !dialog
            .context
            .renderer()
            .is_some_and(|g| g.same_generation(dialog_generation))
        {
            return Err("The protected recovery dialog is no longer available.".into());
        }
        self.emit_fenced(
            dialog.view,
            dialog_generation,
            channel,
            args,
            "The protected recovery dialog is no longer available.",
            |f| {
                with_recovery_pre_navigation_snapshot(
                    target,
                    snapshot,
                    Some(dialog_generation),
                    Some(dialog),
                    Some((cancel, pending)),
                    f,
                )
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::mpsc,
    };

    #[test]
    fn retirement_notification_unwinds_after_outer_and_inner_admission_guards() {
        let outer = RendererGeneration::new();
        let renderer = RendererGeneration::new();
        let document = RendererGeneration::new();
        let cancel = CancelToken::default();
        let observed_outer = outer.clone();
        let observed_renderer = renderer.clone();
        let observed_document = document.clone();
        let observed_cancel = cancel.clone();
        let (send, receive) = mpsc::channel();
        let _subscription = document.loss_token().on_cancel(move || {
            let admitted = observed_outer
                .with_active(|| {
                    observed_renderer.with_active(|| observed_cancel.with_active(|| ()))
                })
                .flatten()
                .flatten()
                .is_some();
            let retired = observed_document.with_active(|| ()).is_none();
            send.send((admitted, retired)).unwrap();
        });
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut notifications = DeferredDocumentRetirements([None, None]);
            outer.with_active(|| {
                RendererGeneration::with_active_all_retiring(
                    [Some(&renderer), Some(&document)],
                    [Some(&document), None],
                    &mut notifications.0,
                    |retirement| {
                        cancel.with_active::<()>(|| {
                            retirement.retire(&document).unwrap();
                            assert!(receive.try_recv().is_err());
                            panic!("terminal transition unwound after logical retirement");
                        })
                    },
                )
            });
        }));
        assert!(result.is_err());
        assert_eq!(receive.recv().unwrap(), (true, true));
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn committed_preparation_notification_survives_unwind_outside_gate() {
        let generation = RendererGeneration::new();
        let loss = CancelToken::default();
        let observed = generation.clone();
        let (send, receive) = mpsc::channel();
        let _subscription =
            loss.on_cancel(move || send.send(observed.with_active(|| ()).is_some()).unwrap());
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut deferred = DeferredPreparation(None);
            generation.with_active(|| {
                deferred.0 = Some(loss);
                panic!("unwind after the preparation committed");
            });
        }));
        assert!(result.is_err());
        assert!(receive.recv().unwrap());
    }

    #[test]
    fn native_command_root_requires_issuer_selection_and_live_controls() {
        use shell_contract::ipc::{
            NativeEditorCommand, NativeInvocationIssuer, NativeInvocationSelection,
        };
        let shutdown = CancelToken::default();
        let issuer = NativeInvocationIssuer::new(shutdown.clone());
        let cancel = CancelToken::default();
        let pending = CancelToken::default();
        let created = RendererGeneration::new();
        let command = NativeEditorCommand::OpenHome;
        let operation = issuer.issue_command(command.clone(), cancel.clone());
        let generic = issuer.issue(
            NativeInvocationSelection::NativeCommand(command.clone()),
            CancelToken::default(),
        );
        assert!(
            with_native_command_creation_effect(
                &generic,
                &command,
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        assert!(
            with_native_command_creation_effect(
                &operation,
                &NativeEditorCommand::OpenHelp { topic: None },
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        assert!(
            with_native_command_creation_effect(
                &operation,
                &command,
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_some()
        );
        let help = NativeEditorCommand::OpenHelp {
            topic: Some("guide".into()),
        };
        let help_operation = issuer.issue_command(help.clone(), CancelToken::default());
        assert!(
            with_native_command_creation_effect(
                &help_operation,
                &help,
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_some()
        );
        assert!(
            with_native_command_creation_effect(
                &help_operation,
                &NativeEditorCommand::OpenHelp { topic: None },
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        let shell_generation = RendererGeneration::new();
        let shell = NativeRequestOwner {
            view: ViewId(91),
            context: shell_contract::ipc::NativeContext::with_owner_loss(
                (),
                shell_generation,
                CancelToken::default(),
            ),
        };
        let startup = issuer.issue_startup(Vec::new(), false, shell, CancelToken::default());
        let child = issuer
            .issue_command_child(&startup, command.clone(), CancelToken::default())
            .unwrap();
        assert!(
            with_native_command_preparation_effect(&child, &command, &[], &cancel, &pending, || ())
                .is_none()
        );
        assert!(
            with_native_command_creation_effect(
                &child,
                &command,
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        let target = child.reserve_target(ViewId(92), created.clone()).unwrap();
        let target_owner = NativeRequestOwner {
            view: ViewId(92),
            context: shell_contract::ipc::NativeContext::with_owner_loss(
                (),
                created.clone(),
                CancelToken::default(),
            ),
        };
        target
            .register_from_native_admitted(target_owner.clone())
            .unwrap();
        let document = target.registered_document().unwrap();
        assert!(
            with_native_command_target_effect(
                &child,
                &command,
                &document,
                &target_owner,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        pending.cancel();
        assert!(
            with_native_command_creation_effect(
                &operation,
                &command,
                &created,
                &[],
                &cancel,
                &pending,
                || ()
            )
            .is_none()
        );
        shutdown.cancel();
        assert!(
            with_native_command_preparation_effect(
                &operation,
                &command,
                &[],
                &cancel,
                &CancelToken::default(),
                || ()
            )
            .is_none()
        );
    }
}
