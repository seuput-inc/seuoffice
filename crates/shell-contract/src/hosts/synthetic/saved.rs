use super::*;
use crate::ipc::{NativeSavedDocument, NativeSavedPath, NativeSavedTarget};
use crate::runtime::AdmittedDocumentRetirement;

/// Prepare all ownership gates before taking a Drive state lock. The Drive
/// receipt supplies state-only admission and never re-enters the owner gates.
pub(super) fn admit(
    model: &SyntheticOwnedEffects,
    target: &NativeSavedTarget,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[&CancelToken],
    effect: &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>,
) -> Result<(), String> {
    prepared(
        model,
        target,
        participants,
        cancel,
        pending,
        additional,
        |enter| enter(effect),
    )
}

pub(super) fn prepared(
    model: &SyntheticOwnedEffects,
    target: &NativeSavedTarget,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[&CancelToken],
    use_plan: impl FnOnce(
        &mut dyn FnMut(
            &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>,
        ) -> Result<(), String>,
    ) -> Result<(), String>,
) -> Result<(), String> {
    let (drive, moved) = match target.path() {
        NativeSavedPath::Selected(_) => (None, false),
        NativeSavedPath::DriveMoved(receipt) => (Some(receipt.preflight_reopen()?), true),
        NativeSavedPath::DriveFallback(receipt) => (Some(receipt.preflight_reopen()?), false),
    };
    let publication = target.output();
    let mut owners: Vec<&NativeRequestOwner> = vec![publication.source_owner()];
    let mut gates = GateInputs::new();
    gates.generations.push(target.created());
    gates
        .controls
        .extend([cancel, pending, target.cancel(), target.pending()]);
    collect_saved_publication_gates(
        publication,
        &mut gates.generations,
        &mut gates.controls,
        |owner| owners.push(owner),
    );
    owners.extend(target.participants());
    owners.extend(participants);
    if let Some(snapshot) = &drive {
        owners.extend(snapshot.participants());
        gates.controls.extend(snapshot.controls());
    }
    gates.push_owners_checked(model, owners, true)?;
    gates.controls.extend(target.additional());
    gates.controls.extend_from_slice(additional);
    let mut controls = gates.controls;
    controls.extend(gates.losses.iter());
    let mut generations =
        crate::runtime::RendererGenerationGatePlan::from_generations(gates.generations);
    let mut retirement = generations.prepare_retirement(&gates.documents)?;
    let mut pdf = crate::ipc::PdfDocumentGatePlan::new(&gates.pdf);
    let mut controls = crate::runtime::CancelTokenGatePlan::from_tokens(controls);
    let mut panic_payload = None;
    let result = {
        let mut admit =
            |effect: &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>| {
                let mut enter = || {
                    generations
                        .with_active_retiring(&mut retirement, |retirement| {
                            pdf.with_live(|| {
                                controls.with_active(|| {
                                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                        || effect(retirement),
                                    )) {
                                        Ok(result) => result,
                                        Err(payload) => {
                                            panic_payload = Some(payload);
                                            Err("The synthetic saved effect panicked.".into())
                                        }
                                    }
                                })
                            })
                        })
                        .flatten()
                        .flatten()
                        .ok_or_else(|| LOST.to_owned())?
                };
                match &drive {
                    Some(snapshot) => snapshot.with_committed_state(
                        moved,
                        target.input().source_commit(),
                        &mut enter,
                    ),
                    None => enter(),
                }
            };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| use_plan(&mut admit)))
    };
    drop(retirement);
    if let Some(payload) = panic_payload {
        std::panic::resume_unwind(payload);
    }
    match result {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn document(
    model: &SyntheticOwnedEffects,
    document: &NativeSavedDocument,
    actual: Option<(&NativeRequestOwner, &CancelToken)>,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[&CancelToken],
    effect: &mut dyn FnMut(&mut AdmittedDocumentRetirement<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let target = document.target();
    let registered = document.owner();
    let mut owners = vec![registered.clone()];
    let mut controls = additional.to_vec();
    if let Some((actual, actual_cancel)) = actual {
        if !same_origin_and_renderer(registered, actual) {
            return Err(LOST.into());
        }
        owners.push(actual.clone());
        controls.push(actual_cancel);
    }
    owners.extend_from_slice(participants);
    admit(
        model,
        target,
        &owners,
        cancel,
        pending,
        &controls,
        &mut |retirement| {
            target.reservation().with_owner(target.browser(), |_| {
                target
                    .with_registered_state(registered, || effect(retirement))
                    .ok_or_else(|| LOST.to_owned())?
            })
        },
    )
}
