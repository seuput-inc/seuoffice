use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn transition(
    model: &SyntheticOwnedEffects,
    receipt: &crate::ipc::RecoverySeedReceipt,
    receiver: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    old: &PdfDocumentLease,
    successor: &PdfDocumentLease,
    renewal: &mut crate::ipc::PreparedRecoveryAuthorityRenewal,
    before_notify: &mut dyn FnMut(),
    effect: &mut dyn FnMut(
        &mut crate::ipc::AdmittedPdfRevisionRetirement<'_, '_>,
        &mut crate::ipc::PreparedRecoveryAuthorityRenewal,
    ) -> Result<(), String>,
) -> Result<(), String> {
    let source = participants.first().ok_or(LOST)?;
    if !source
        .pdf_revision()
        .is_some_and(|revision| revision.same_document(old))
    {
        return Err(LOST.into());
    }
    let target = receipt.target();
    if !receipt.matches(target) || !renewal.matches(receipt) {
        return Err(LOST.into());
    }
    let snapshot = target.authority_snapshot()?;
    let registered = snapshot.registered.as_ref().ok_or(LOST)?;
    if !same_native_origin(registered, receiver)
        || receiver.view != target.view()
        || !receiver
            .context
            .renderer()
            .is_some_and(|generation| generation.same_generation(target.created()))
    {
        return Err(LOST.into());
    }
    let mut gates = GateInputs::new();
    gates.generations.push(target.created());
    let renewal_sources = renewal.sources().to_vec();
    let mut owners: Vec<&NativeRequestOwner> =
        std::iter::once(receiver).chain(participants).collect();
    owners.extend(renewal_sources.iter());
    gates.controls.extend([cancel, pending]);
    let mut invocation = None;
    if let crate::ipc::RecoveryOpenContext::NativeStartup(child) = &snapshot.context {
        validate_recovery_lineage(&snapshot, child)?;
        gates.generations.push(child.authority_generation());
        gates.controls.extend([child.cancel(), child.shutdown()]);
        invocation = Some(
            target
                .invocation_target()
                .ok_or(LOST)?
                .registered_document()?,
        );
        push_recovery_constraints(
            snapshot.startup.as_ref(),
            snapshot.command.as_ref(),
            &mut owners,
            &mut gates.generations,
            &mut gates.controls,
        )?;
    }
    gates.pdf.extend([old, successor]);
    gates.push_owners_checked(model, owners.iter().copied(), true)?;
    let mut tokens = gates.controls;
    tokens.extend(gates.losses.iter());
    let mut generations =
        crate::runtime::RendererGenerationGatePlan::from_generations(gates.generations);
    let mut pdf = crate::ipc::PdfDocumentGatePlan::new(&gates.pdf);
    let mut retirement = pdf.prepare_retirement_many(source, &owners, old, successor)?;
    let mut tokens = crate::runtime::CancelTokenGatePlan::from_tokens(tokens);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        generations
            .with_active(|| {
                pdf.with_live_retiring(&mut retirement, |admitted| {
                    tokens.with_active(|| match &invocation {
                        Some(document) => document
                            .target()
                            .with_registered_state(document.owner(), || effect(admitted, renewal)),
                        None => Some(effect(admitted, renewal)),
                    })
                })
            })
            .flatten()
            .flatten()
            .flatten()
            .ok_or_else(|| LOST.to_owned())?
    }));
    let notify = std::panic::catch_unwind(std::panic::AssertUnwindSafe(before_notify));
    let replaced =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| renewal.notify_replaced()));
    drop(retirement);
    resume_three_panics(result, notify, replaced)
}
