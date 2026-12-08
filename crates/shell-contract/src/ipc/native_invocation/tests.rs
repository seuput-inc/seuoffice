//! Contract-state regressions; these do not authenticate a CEF renderer.
use super::*;
use crate::ipc::{NativeClosureIssuer, NativeContext};

fn operation(cancel: CancelToken, shutdown: CancelToken) -> NativeInvocationOperation {
    NativeInvocationIssuer::new(shutdown).issue(
        NativeInvocationSelection::HeadlessExport {
            surface: Surface::Docs,
            input: PathBuf::from("input.docx"),
            output: PathBuf::from("output.pdf"),
            format: "pdf".into(),
            page: None,
            ops: None,
            batch: None,
        },
        cancel,
    )
}

fn synthetic_owner(view: ViewId, created: &RendererGeneration) -> NativeRequestOwner {
    NativeRequestOwner {
        view,
        context: NativeContext::with_owner_loss((), created.clone(), CancelToken::default()),
    }
}

fn leased_owner(view: ViewId, created: &RendererGeneration) -> NativeRequestOwner {
    let mut owner = synthetic_owner(view, created);
    owner.context = owner.context.with_document_lease(RendererGeneration::new());
    owner
}

fn save_binding(
    issuer: &NativeInvocationIssuer,
    surface: Surface,
    view: ViewId,
    selection: NativeSaveSelection,
    owner: NativeRequestOwner,
) -> NativeExistingDocumentBinding {
    issuer
        .issue_existing_document_save(surface, view, selection, owner, CancelToken::default())
        .unwrap()
}

fn open_file(surface: Surface, path: &str) -> NativeEditorCommand {
    NativeEditorCommand::OpenFile {
        surface,
        path: path.into(),
    }
}

fn recovery_blank(surface: Surface, title: &str) -> NativeInvocationSelection {
    NativeInvocationSelection::RecoveryBlank {
        surface,
        title: title.into(),
    }
}

fn command_constraint(command: NativeInvocationOperation) -> CommandRecoveryConstraint {
    CommandRecoveryConstraint {
        command,
        participants: Vec::new(),
        cancel: CancelToken::default(),
        pending: CancelToken::default(),
    }
}

fn headless_cleanup_fixture(
    view: u32,
    cancel: CancelToken,
    cleanup_shutdown: CancelToken,
) -> (
    NativeInvocationOperation,
    NativeInvocationTarget,
    NativeClosureReservation,
    NativeBrowserOwner,
    NativeHeadlessCleanup,
) {
    let op = operation(cancel, CancelToken::default());
    let created = RendererGeneration::new();
    let target = op.reserve_target(ViewId(view), created.clone()).unwrap();
    let (_issuer, reservation, owner) = NativeClosureIssuer::new_with_owner(target.view(), created);
    let cleanup =
        NativeHeadlessCleanup::capture(&target, &reservation, &owner, cleanup_shutdown).unwrap();
    (op, target, reservation, owner, cleanup)
}

fn startup_command_fixture(
    issuer: &NativeInvocationIssuer,
    view: u32,
    path: &str,
    title: &str,
) -> (
    NativeRequestOwner,
    NativeInvocationOperation,
    NativeInvocationOperation,
    NativeInvocationOperation,
) {
    let shell = synthetic_owner(ViewId(view), &RendererGeneration::new());
    let startup = issuer.issue_startup(vec![], false, shell.clone(), CancelToken::default());
    let command = issuer
        .issue_command_child(
            &startup,
            open_file(Surface::Docs, path),
            CancelToken::default(),
        )
        .unwrap();
    let child = issuer
        .issue_startup_command_recovery_child(
            &startup,
            &command,
            recovery_blank(Surface::Docs, title),
            CancelToken::default(),
        )
        .unwrap();
    (shell, startup, command, child)
}

fn direct_publication_fixture(
    dir: &std::path::Path,
    view: ViewId,
    predecessor: &NativeRequestOwner,
    name: &str,
    bytes: &[u8],
) -> (crate::ipc::NativeSavedInput, crate::ipc::NativeSavedPath) {
    use crate::ipc::{
        NativeCommittedOutput, NativeSavedInput, NativeSavedPath, SavedPublication,
        native_saved_target::NativeOutputScope,
    };
    let path = dir.join(name);
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = save_binding(
        &issuer,
        Surface::Pdf,
        view,
        NativeSaveSelection::ExactPath(path.clone()),
        predecessor.clone(),
    );
    let selected = NativeSaveDestination::from_exact_selection(binding).unwrap();
    let parent = file_commit::open_output_parent(dir).unwrap();
    let write = file_commit::prepare_direct(&parent, &path)
        .unwrap()
        .open()
        .unwrap();
    let snapshot = match write.write_owned(bytes.to_vec()) {
        file_commit::DirectOwnedWriteAttempt::Completed(
            file_commit::DirectOwnedWriteOutcome::Committed(snapshot),
        ) => snapshot,
        _ => panic!("synthetic direct write lacked a receipt"),
    };
    let scope = Arc::new(NativeOutputScope {
        participants: vec![],
        cancel: CancelToken::default(),
        pending: CancelToken::default(),
        additional: vec![],
    });
    let publication = SavedPublication::Native(
        NativeCommittedOutput::from_publication_admitted(
            selected,
            snapshot.receipt().clone(),
            scope,
        )
        .unwrap(),
    );
    let input = NativeSavedInput::from_written_snapshot(publication.clone(), snapshot).unwrap();
    (input, NativeSavedPath::Selected(publication))
}

fn register_synthetic_state(
    target: &NativeInvocationTarget,
    owner: NativeRequestOwner,
) -> Result<(), String> {
    target
        .with_active(|| target.register_from_native_admitted(owner))
        .ok_or_else(|| "The synthetic invocation was revoked.".to_owned())?
}

#[test]
fn headless_cleanup_retains_only_the_original_reservation_after_cancellation() {
    let cancel = CancelToken::default();
    let cleanup_shutdown = CancelToken::default();
    let (operation, target, reservation, owner, cleanup) =
        headless_cleanup_fixture(99, cancel.clone(), cleanup_shutdown.clone());
    let (_other_issuer, other, other_owner) =
        NativeClosureIssuer::new_with_owner(ViewId(100), RendererGeneration::new());
    assert!(
        NativeHeadlessCleanup::capture(&target, &other, &other_owner, cleanup_shutdown).is_err()
    );
    cancel.cancel();
    operation.finish();
    assert!(
        NativeHeadlessCleanup::capture(&target, &reservation, &owner, CancelToken::default())
            .is_err()
    );
    let claim = cleanup
        .claim_close(|transition| {
            assert!(transition.matches_owner(&owner));
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        claim,
        crate::ipc::NativeBrowserCloseClaim::Won { .. }
    ));
    assert!(cleanup.claim_close(|_| Ok(())).is_err());
}

#[test]
fn headless_cleanup_stops_at_process_cleanup_shutdown() {
    let shutdown = CancelToken::default();
    let (_, _, _, _, cleanup) =
        headless_cleanup_fixture(101, CancelToken::default(), shutdown.clone());
    shutdown.cancel();
    let mut called = false;
    assert!(
        cleanup
            .claim_close(|_| {
                called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!called);
}

#[test]
fn headless_cleanup_reports_only_the_actual_successor() {
    let (_, _, reservation, owner, cleanup) =
        headless_cleanup_fixture(102, CancelToken::default(), CancelToken::default());
    reservation.with_initial_owner(&owner, |_| Ok(())).unwrap();
    let (successor, _, ()) = reservation
        .prepare_replacement(&owner)
        .unwrap()
        .commit(|_, _| Ok(()))
        .unwrap();
    let mut retired = false;
    let result = cleanup
        .claim_close(|_| {
            retired = true;
            Ok(())
        })
        .unwrap();
    match result {
        crate::ipc::NativeBrowserCloseClaim::Superseded(proof) => {
            assert!(proof.matches(&reservation, &owner));
            assert!(proof.successor_matches(&successor));
        }
        crate::ipc::NativeBrowserCloseClaim::Won { .. } => {
            panic!("replacement browser was claimed")
        }
    }
    assert!(!retired);
}

#[test]
fn existing_save_binds_exact_document_without_a_constructor() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let renderer = RendererGeneration::new();
    let document = RendererGeneration::new();
    let mut owner = synthetic_owner(ViewId(31), &renderer);
    owner.context = owner.context.with_document_lease(document.clone());
    let exact = NativeSaveSelection::ExactPath("a.docx".into());
    assert!(
        issuer
            .issue_existing_document_save(
                Surface::Docs,
                ViewId(32),
                exact.clone(),
                owner.clone(),
                CancelToken::default()
            )
            .is_err()
    );
    assert!(
        issuer
            .issue_existing_document_save(
                Surface::Docs,
                ViewId(31),
                exact.clone(),
                synthetic_owner(ViewId(31), &renderer),
                CancelToken::default()
            )
            .is_err()
    );
    let binding = save_binding(&issuer, Surface::Docs, ViewId(31), exact.clone(), owner);
    assert_eq!(
        binding.operation().selection(),
        &NativeInvocationSelection::NativeCommand(NativeEditorCommand::SaveDocument {
            surface: Surface::Docs,
            view: ViewId(31),
            selection: exact,
        })
    );
    assert!(
        binding
            .owner()
            .context
            .renderer()
            .unwrap()
            .same_generation(&renderer)
    );
    assert!(
        binding
            .owner()
            .context
            .document_lease()
            .unwrap()
            .same_generation(&document)
    );
    let destination = NativeSaveDestination::from_exact_selection(binding.clone()).unwrap();
    assert!(destination.matches_binding(&binding));
    assert_eq!(destination.path(), std::path::Path::new("a.docx"));
    assert!(
        NativeSaveDestination::from_native_save_dialog(binding.clone(), "other.docx".into())
            .is_err()
    );
    assert!(
        binding
            .operation()
            .reserve_target(ViewId(31), renderer)
            .is_err()
    );
}

#[test]
fn native_save_revision_successor_retires_every_view_and_preserves_selection() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let (old, next) = (PdfDocumentLease::new(), PdfDocumentLease::new());
    let (other_old, other_next) = (PdfDocumentLease::new(), PdfDocumentLease::new());
    let renderer = RendererGeneration::new();
    let mut owner = leased_owner(ViewId(71), &renderer);
    owner.context = owner
        .context
        .with_pdf_document(PdfDocumentLease::new())
        .with_pdf_revision(old.clone());
    let binding = save_binding(
        &issuer,
        Surface::Pdf,
        owner.view,
        NativeSaveSelection::ExactPath("saved.pdf".into()),
        owner.clone(),
    );
    let selection = NativeSaveDestination::from_exact_selection(binding).unwrap();
    let callback = owner.clone();
    let authority = NativeSaveRevisionAuthority::new(selection, vec![]);
    let old_snapshot = authority.snapshot().unwrap();
    let mut prepared = old_snapshot
        .prepare_with_request_aliases(
            vec![
                (old.clone(), next.clone()),
                (other_old.clone(), other_next.clone()),
            ],
            std::slice::from_ref(&callback),
        )
        .unwrap();
    assert!(prepared.renewed_request_owner(&callback).is_none());
    assert!(prepared.receipt().is_none());
    let mut gate = crate::ipc::PdfDocumentGatePlan::new(&[&old, &next, &other_old, &other_next]);
    let mut retirement = gate
        .prepare_revision_set(&[(&old, &next), (&other_old, &other_next)])
        .unwrap();
    let result = gate
        .with_live_revision_set(&mut retirement, |permit| prepared.commit(permit))
        .unwrap()
        .unwrap();
    assert!(!old.is_live() && !other_old.is_live());
    assert!(next.is_live() && other_next.is_live());
    assert!(!old.loss_token().is_cancelled() && !old_snapshot.loss_token().is_cancelled());
    assert_eq!(result.selection().path(), std::path::Path::new("saved.pdf"));
    let assert_next = |candidate: &NativeRequestOwner| {
        assert!(candidate.pdf_revision().unwrap().same_document(&next));
    };
    assert_next(result.selection().binding().owner());
    assert!(result.aliases().is_empty());
    assert_next(prepared.renewed_request_owner(&callback).unwrap());
    let receipt = prepared.receipt().unwrap();
    assert!(receipt.succeeds(&old_snapshot));
    assert!(!receipt.succeeds(&result));
    assert!(receipt.snapshot().same_snapshot(&result));
    assert!(receipt.snapshot().with_current(|| ()).is_some());
    assert_next(receipt.renewed_request_owner(&callback).unwrap());
    assert_next(receipt.renewed_owner(&owner).unwrap());
    let foreign = synthetic_owner(ViewId(71), &renderer);
    assert!(receipt.renewed_request_owner(&foreign).is_none());
    prepared.notify_replaced();
    drop(retirement);
    let mut selection_change = receipt
        .snapshot()
        .prepare_selection(receipt.snapshot().selection().clone())
        .unwrap();
    let permit = selection_change.admit();
    selection_change.commit(&permit).unwrap();
    assert!(receipt.snapshot().with_current(|| ()).is_none());
    assert_next(receipt.renewed_request_owner(&callback).unwrap());
    selection_change.notify_replaced();
    assert!(old.loss_token().is_cancelled() && old_snapshot.loss_token().is_cancelled());
}

#[test]
fn native_reload_receipt_requires_the_exact_accepted_lineage() {
    use crate::hosts::{AcceptedPdfReload, CommittedPdfReload, NativeSaveReloadHandoff};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let dir = std::env::temp_dir().join(format!(
        "native-reload-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    {
        let view = ViewId(42);
        let mut predecessor = leased_owner(view, &RendererGeneration::new());
        predecessor.context = predecessor
            .context
            .with_pdf_document(PdfDocumentLease::new())
            .with_pdf_revision(PdfDocumentLease::new());
        let (input, saved_path) =
            direct_publication_fixture(&dir, view, &predecessor, "out.pdf", b"synthetic pdf");
        let reserved = RendererGeneration::new();
        let make_marker = || {
            AcceptedPdfReload::from_native_admission(
                predecessor.clone(),
                reserved.clone(),
                CancelToken::default(),
                CancelToken::default(),
                Arc::new(|_| true),
            )
        };
        let (marker, foreign) = (make_marker(), make_marker());
        let handoff = || {
            NativeSaveReloadHandoff::from_native_admission(
                input.clone(),
                saved_path.clone(),
                marker.clone(),
                vec![predecessor.clone()],
                CancelToken::default(),
                CancelToken::default(),
                vec![],
            )
            .unwrap()
        };
        let mut successor = synthetic_owner(view, &reserved);
        successor.context = successor
            .context
            .with_pdf_document(PdfDocumentLease::new())
            .with_pdf_revision(PdfDocumentLease::new());
        let wrong =
            CommittedPdfReload::from_completed_native_load(successor.clone(), foreign).unwrap();
        assert!(handoff().complete(wrong).is_err());
        assert!(
            handoff()
                .completion_participants(&synthetic_owner(view, &RendererGeneration::new()))
                .is_err()
        );
        let without_gate =
            CommittedPdfReload::from_completed_native_load(successor.clone(), marker.clone())
                .unwrap();
        assert!(handoff().complete(without_gate).is_err());
        let accepted = handoff();
        let mut gate = crate::ipc::PdfDocumentGatePlan::new(&[
            predecessor.pdf_document().unwrap(),
            predecessor.pdf_revision().unwrap(),
            successor.pdf_document().unwrap(),
            successor.pdf_revision().unwrap(),
        ]);
        let mut retirement = gate
            .prepare_reload_retirement(&predecessor, &successor)
            .unwrap();
        gate.with_live_reloading(&mut retirement, |permit| {
            permit.retire().unwrap();
            accepted
                .record_completion_admitted(&successor, permit)
                .unwrap();
        })
        .unwrap();
        drop(retirement);
        let completed =
            CommittedPdfReload::from_completed_native_load(successor.clone(), marker).unwrap();
        let receipt = accepted.complete(completed).unwrap();
        assert!(
            receipt
                .successor()
                .context
                .renderer()
                .unwrap()
                .same_generation(&reserved)
        );
        assert!(
            receipt.participants().iter().all(|owner| owner
                .context
                .renderer()
                .unwrap()
                .same_generation(&reserved))
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_save_normalization_is_one_hop_and_surface_bound() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let make = |surface, name: &str| {
        let owner = leased_owner(ViewId(31), &RendererGeneration::new());
        let binding = save_binding(
            &issuer,
            surface,
            ViewId(31),
            NativeSaveSelection::Mode(crate::editors::SaveMode::SaveAs),
            owner,
        );
        NativeSaveDestination::from_native_save_dialog(binding, name.into()).unwrap()
    };
    let normalize = |surface, name: &str, format| {
        make(surface, name)
            .normalize_dialog_format(format)
            .unwrap()
            .path()
            .to_owned()
    };
    let path = std::path::PathBuf::from;
    let html = make(Surface::Html, "folder/page")
        .normalize_dialog_format(NativeSaveFormat::Html)
        .unwrap();
    assert_eq!(html.raw_path(), std::path::Path::new("folder/page"));
    assert_eq!(html.path(), std::path::Path::new("folder/page.html"));
    assert!(
        html.clone()
            .normalize_dialog_format(NativeSaveFormat::Html)
            .is_err()
    );
    assert!(
        make(Surface::Html, "page")
            .normalize_dialog_format(NativeSaveFormat::Markdown)
            .is_err()
    );
    for (surface, input, format, expected) in [
        (Surface::Html, "page.", NativeSaveFormat::Html, "page."),
        (
            Surface::Diagram,
            "diagram.SVG",
            NativeSaveFormat::DiagramSvg,
            "diagram.drawio.svg",
        ),
        (
            Surface::Diagram,
            "diagram.DIO",
            NativeSaveFormat::DiagramSvg,
            "diagram.DIO",
        ),
        (
            Surface::Mindmap,
            "map.PDF",
            NativeSaveFormat::Mindmap,
            "map.PDF",
        ),
        (
            Surface::Epub,
            "book.txt",
            NativeSaveFormat::Epub,
            "book.txt.epub",
        ),
        (Surface::Epub, ".epub", NativeSaveFormat::Epub, ".epub.epub"),
    ] {
        assert_eq!(normalize(surface, input, format), path(expected));
    }
    let slides = make(Surface::Slides, "slides.PNG")
        .normalize_dialog_format(NativeSaveFormat::Slides)
        .unwrap();
    assert_eq!(
        slides.numbered_png_page(1, 0).unwrap().path(),
        std::path::Path::new("slides.PNG")
    );
    assert_eq!(
        slides.numbered_png_page(12, 0).unwrap().path(),
        std::path::Path::new("slides-01.PNG")
    );
    assert_eq!(
        slides.numbered_png_page(100, 99).unwrap().path(),
        std::path::Path::new("slides-100.PNG")
    );
    assert!(slides.numbered_png_page(2, 2).is_err());
    let sheets = |name: &str, macro_enabled, offer_copies| {
        normalize(
            Surface::Sheets,
            name,
            NativeSaveFormat::Sheets {
                macro_enabled,
                offer_copies,
            },
        )
    };
    for (input, macro_enabled, offer_copies, expected) in [
        ("dir/report.v2", false, true, "dir/report.v2.xlsx"),
        ("dir/book", false, false, "dir/book.xlsx"),
        ("dir/book", false, true, "dir/book"),
        ("book.XLSX", false, true, "book.XLSX"),
        ("book.xlsx", true, true, "book.xlsx.xlsm"),
        ("book.csv", false, false, "book.csv"),
        ("book.csv", true, false, "book.csv.xlsm"),
        ("book.PDF", false, true, "book.PDF"),
        ("book.pdf", false, false, "book.pdf.xlsx"),
    ] {
        assert_eq!(sheets(input, macro_enabled, offer_copies), path(expected));
    }
    assert!(
        make(Surface::Docs, "book")
            .normalize_dialog_format(NativeSaveFormat::Sheets {
                macro_enabled: false,
                offer_copies: false,
            })
            .is_err()
    );
    let hwp = |name: &str, fallback_hwpx, offer_pdf| {
        normalize(
            Surface::Hwp,
            name,
            NativeSaveFormat::Hwp {
                fallback_hwpx,
                offer_pdf,
            },
        )
    };
    for (input, fallback_hwpx, offer_pdf, expected) in [
        ("dir/letter", false, true, "dir/letter.hwp"),
        ("dir/letter", true, false, "dir/letter.hwpx"),
        ("letter.HWPX", false, true, "letter.HWPX"),
        ("letter.pdf", false, true, "letter.pdf"),
        ("letter.pdf", false, false, "letter.pdf.hwp"),
    ] {
        assert_eq!(hwp(input, fallback_hwpx, offer_pdf), path(expected));
    }
    assert!(
        make(Surface::Docs, "letter")
            .normalize_dialog_format(NativeSaveFormat::Hwp {
                fallback_hwpx: false,
                offer_pdf: false,
            })
            .is_err()
    );
}

#[test]
fn project_document_destination_names_only_a_plain_save() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = |mode| {
        let owner = leased_owner(ViewId(32), &RendererGeneration::new());
        save_binding(
            &issuer,
            Surface::Docs,
            ViewId(32),
            NativeSaveSelection::Mode(mode),
            owner,
        )
    };
    let saved = NativeSaveDestination::from_project_document(
        binding(crate::editors::SaveMode::Save),
        "project/new.docx".into(),
    )
    .unwrap();
    assert_eq!(saved.path(), std::path::Path::new("project/new.docx"));
    assert!(
        NativeSaveDestination::from_project_document(
            binding(crate::editors::SaveMode::SaveAs),
            "project/new.docx".into(),
        )
        .is_err()
    );
    assert!(
        NativeSaveDestination::from_project_document(
            binding(crate::editors::SaveMode::Save),
            "".into(),
        )
        .is_err()
    );
}

#[test]
fn startup_command_recovery_issuer_seals_all_three_selections() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let (owner, startup, command, child) =
        startup_command_fixture(&issuer, 1, "selected.docx", "Recovery");
    let other = issuer.issue_startup(vec![], false, owner, CancelToken::default());
    let selection = recovery_blank(Surface::Docs, "Recovery");
    assert!(command.is_child_of(&startup));
    assert!(child.is_child_of(&command));
    assert_eq!(child.selection(), &selection);
    assert!(
        issuer
            .issue_command_recovery_child(&command, selection.clone(), CancelToken::default())
            .is_err()
    );
    assert!(
        issuer
            .issue_startup_command_recovery_child(
                &other,
                &command,
                selection,
                CancelToken::default()
            )
            .is_err()
    );
    assert!(
        issuer
            .issue_startup_command_recovery_child(
                &startup,
                &command,
                recovery_blank(Surface::Sheets, "Recovery"),
                CancelToken::default(),
            )
            .is_err()
    );
}

#[test]
fn one_operation_cannot_reserve_a_second_constructor() {
    let operation = operation(CancelToken::default(), CancelToken::default());
    let first = RendererGeneration::new();
    operation.reserve_target(ViewId(1), first.clone()).unwrap();
    assert!(
        operation
            .reserve_target(ViewId(2), RendererGeneration::new())
            .is_err()
    );
    assert!(operation.reserved_target(ViewId(2)).is_err());
    assert!(
        operation
            .reserved_target(ViewId(1))
            .unwrap()
            .created()
            .same_generation(&first)
    );
}

#[test]
fn recycled_view_id_cannot_replace_the_reserved_generation() {
    let operation = operation(CancelToken::default(), CancelToken::default());
    let first = RendererGeneration::new();
    let target = operation.reserve_target(ViewId(7), first.clone()).unwrap();
    assert!(
        register_synthetic_state(
            &target,
            synthetic_owner(ViewId(7), &RendererGeneration::new())
        )
        .is_err()
    );
    assert!(target.registered_document().is_err());
    register_synthetic_state(&target, synthetic_owner(ViewId(7), &first)).unwrap();
    assert!(register_synthetic_state(&target, synthetic_owner(ViewId(7), &first)).is_err());
}

#[test]
fn reading_the_registered_document_does_not_consume_its_lifetime() {
    let operation = operation(CancelToken::default(), CancelToken::default());
    let created = RendererGeneration::new();
    let target = operation
        .reserve_target(ViewId(8), created.clone())
        .unwrap();
    let owner = synthetic_owner(ViewId(8), &created);
    register_synthetic_state(&target, owner.clone()).unwrap();
    let first = target.registered_document().unwrap();
    let second = target.registered_document().unwrap();
    assert!(Arc::ptr_eq(
        &first.owner().context.as_arc(),
        &owner.context.as_arc()
    ));
    assert!(Arc::ptr_eq(
        &second.owner().context.as_arc(),
        &owner.context.as_arc()
    ));
    assert_eq!(
        first.target().with_active(|| first.owner().view),
        Some(ViewId(8))
    );
    operation.finish();
    assert!(first.operation().loss_token().is_cancelled());
    assert!(first.target().with_active(|| ()).is_none());
    assert!(second.target().registered_document().is_err());
}

#[test]
fn cancelling_either_native_input_or_shutdown_refuses_new_work() {
    for cancel_input in [true, false] {
        let cancel = CancelToken::default();
        let shutdown = CancelToken::default();
        let operation = operation(cancel.clone(), shutdown.clone());
        let target = operation
            .reserve_target(ViewId(9), RendererGeneration::new())
            .unwrap();
        if cancel_input {
            cancel.cancel();
        } else {
            shutdown.cancel();
        }
        assert!(operation.with_active(|| ()).is_none());
        assert!(target.with_active(|| ()).is_none());
        assert!(operation.reserved_target(ViewId(9)).is_err());
    }
}

#[test]
fn finish_revokes_only_its_invocation_not_shared_input_tokens() {
    let cancel = CancelToken::default();
    let shutdown = CancelToken::default();
    let first = operation(cancel.clone(), shutdown.clone());
    let second = operation(cancel.clone(), shutdown.clone());
    first.finish();
    assert!(!cancel.is_cancelled());
    assert!(!shutdown.is_cancelled());
    assert!(first.with_active(|| ()).is_none());
    assert_eq!(second.with_active(|| 1), Some(1));
}

#[test]
fn accepted_constructor_work_runs_after_its_admission_has_ended() {
    let operation = operation(CancelToken::default(), CancelToken::default());
    let selected = operation.with_active(|| || 42).unwrap();
    operation.finish();
    assert_eq!(selected(), 42);
    assert!(operation.with_active(|| || 43).is_none());
}

fn recovery_target(view: u32) -> RecoveryOpenTarget {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let operation = issuer.issue(
        recovery_blank(Surface::Docs, "Recovered"),
        CancelToken::default(),
    );
    let created = RendererGeneration::new();
    let (_, closure, owner) = NativeClosureIssuer::new_with_owner(ViewId(view), created.clone());
    RecoveryOpenTarget::bind(
        RecoveryOpenContext::NativeStartup(operation),
        ViewId(view),
        created,
        closure,
        owner,
    )
    .unwrap()
}

#[test]
fn recovery_seed_receipt_requires_successful_enqueue_and_exact_binding() {
    let target = recovery_target(10);
    assert!(
        target
            .commit_seed_from_admitted(|| Err("queue rejected".into()))
            .is_err()
    );
    assert!(target.committed_seed().is_none());
    let receipt = target.commit_seed_from_admitted(|| Ok(())).unwrap();
    assert!(receipt.matches(&target));
    assert!(!receipt.matches(&recovery_target(10)));
    let mut enqueued_again = false;
    assert!(
        target
            .commit_seed_from_admitted(|| {
                enqueued_again = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!enqueued_again);
}

#[test]
fn poisoned_recovery_state_does_not_grant_unregistered_or_committed_status() {
    let target = recovery_target(11);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _registered = target.0.registered.lock().unwrap();
        let _seed = target.0.seed_committed.lock().unwrap();
        panic!("state mutation failed");
    }));
    assert!(!target.is_unregistered());
    assert!(!target.is_seed_committed());
    assert!(target.commit_seed_from_admitted(|| Ok(())).is_err());
}

#[test]
fn recovery_settlement_notifies_once_only_after_explicit_gate_exit() {
    let target = recovery_target(12);
    let receipt = target.commit_seed_from_admitted(|| Ok(())).unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let sink = received.clone();
    let bound = target.clone();
    let _subscription = receipt.on_settled(move |result| {
        assert!(bound.committed_seed().is_some());
        sink.lock().unwrap().push(result);
    });
    let deferred = receipt.settle_from_admitted(Ok(())).unwrap();
    assert!(receipt.settlement().is_none());
    assert!(received.lock().unwrap().is_empty());
    deferred.notify();
    assert_eq!(*received.lock().unwrap(), vec![Ok(())]);
    assert!(receipt.fail_after_loss("late loss".into()).is_err());
    let late = Arc::new(Mutex::new(None));
    let sink = late.clone();
    let _late_subscription = receipt.on_settled(move |result| *sink.lock().unwrap() = Some(result));
    assert_eq!(*late.lock().unwrap(), Some(Ok(())));
}

#[test]
fn recovery_loss_settlement_cannot_be_replaced_by_late_success() {
    let receipt = recovery_target(13)
        .commit_seed_from_admitted(|| Ok(()))
        .unwrap();
    let deferred = receipt.fail_after_loss("target closed".into()).unwrap();
    assert!(receipt.settle_from_admitted(Ok(())).is_err());
    deferred.notify();
    assert_eq!(receipt.settlement(), Some(Err("target closed".into())));
}

#[test]
fn recovery_drain_waits_for_worker_and_core_continuation_without_inline_callbacks() {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Default)]
    struct Core(Mutex<VecDeque<Box<dyn FnOnce() + Send>>>);
    impl crate::runtime::Thread for Core {
        fn post(&self, job: Box<dyn FnOnce() + Send>) {
            self.0.lock().unwrap().push_back(job);
        }
        fn is_current(&self) -> bool {
            true
        }
    }
    let target = recovery_target(18);
    let preparation = target.begin_preparation_work().unwrap();
    let receipt = target.commit_seed_from_admitted(|| Ok(())).unwrap();
    let worker = receipt.begin_work().unwrap();
    let continuation = worker.clone();
    let second_worker = receipt.begin_work().unwrap();
    let core = Arc::new(Core::default());
    let fired = Arc::new(AtomicUsize::new(0));
    let observed = fired.clone();
    let reentrant = receipt.clone();
    target
        .drain_work(
            core.clone(),
            Box::new(move || {
                assert!(reentrant.begin_work().is_err());
                observed.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .unwrap();
    assert!(receipt.begin_work().is_err());
    assert!(target.begin_preparation_work().is_err());
    drop((worker, second_worker, preparation));
    assert!(core.0.lock().unwrap().is_empty());
    drop(continuation);
    assert_eq!(fired.load(Ordering::SeqCst), 0);
    core.0.lock().unwrap().pop_front().unwrap()();
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    assert!(core.0.lock().unwrap().is_empty());
}

#[test]
fn recovery_child_lineage_cannot_be_substituted_by_an_identically_selected_startup() {
    let shutdown = CancelToken::default();
    let issuer = NativeInvocationIssuer::new(shutdown.clone());
    let owner = synthetic_owner(ViewId(19), &RendererGeneration::new());
    let root = issuer.issue_startup(Vec::new(), false, owner.clone(), CancelToken::default());
    let other = issuer.issue_startup(Vec::new(), false, owner, CancelToken::default());
    let selection = recovery_blank(Surface::Docs, "Draft");
    let child = issuer
        .issue_recovery_child(&root, selection.clone(), CancelToken::default())
        .unwrap();
    assert!(child.is_child_of(&root.clone()));
    assert!(!child.is_child_of(&other));
    assert!(
        NativeInvocationIssuer::new(CancelToken::default())
            .issue_recovery_child(&root, selection, CancelToken::default())
            .is_err()
    );
    root.finish();
    assert!(child.with_active(|| ()).is_some());
    shutdown.cancel();
    assert!(child.with_active(|| ()).is_none());
}

#[test]
fn remembered_command_requires_the_exact_startup_and_issuer() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let owner = synthetic_owner(ViewId(20), &RendererGeneration::new());
    let root = issuer.issue_startup(Vec::new(), false, owner.clone(), CancelToken::default());
    let other = issuer.issue_startup(Vec::new(), false, owner, CancelToken::default());
    let command = open_file(Surface::Docs, "remembered.docx");
    let child = issuer
        .issue_command_child(&root, command.clone(), CancelToken::default())
        .unwrap();
    assert!(child.is_native_command());
    assert!(!child.is_root_native_command());
    assert!(
        issuer
            .issue_command(NativeEditorCommand::OpenHome, CancelToken::default())
            .is_root_native_command()
    );
    assert_eq!(
        child.selection(),
        &NativeInvocationSelection::NativeCommand(command.clone())
    );
    assert!(child.is_child_of(&root));
    assert!(!child.is_child_of(&other));
    assert!(
        NativeInvocationIssuer::new(CancelToken::default())
            .issue_command_child(&root, command.clone(), CancelToken::default())
            .is_err()
    );
    let unowned = issuer.issue(
        NativeInvocationSelection::StartupLaunch {
            paths: Vec::new(),
            reopened_by_installer: false,
        },
        CancelToken::default(),
    );
    assert!(
        issuer
            .issue_command_child(&unowned, command.clone(), CancelToken::default())
            .is_err()
    );
    assert!(
        issuer
            .issue_command_child(&child, command, CancelToken::default())
            .is_err()
    );
}

#[test]
fn native_recovery_activation_retains_its_exact_command_root() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let root = issuer.issue_command(
        open_file(Surface::Docs, "cached.docx"),
        CancelToken::default(),
    );
    let selection = recovery_blank(Surface::Docs, "Cached");
    let child = issuer
        .issue_command_recovery_child(&root, selection.clone(), CancelToken::default())
        .unwrap();
    let context = RecoveryOpenContext::NativeStartup(child.clone());
    let created = RendererGeneration::new();
    let (_, closure, owner) = NativeClosureIssuer::new_with_owner(ViewId(21), created.clone());
    assert!(
        RecoveryOpenTarget::bind(
            context.clone(),
            ViewId(21),
            created.clone(),
            closure.clone(),
            owner.clone(),
        )
        .is_err()
    );
    let other = issuer.issue_command(NativeEditorCommand::OpenHome, CancelToken::default());
    let bind_cmd = |cmd| {
        RecoveryOpenTarget::bind_command(
            context.clone(),
            ViewId(21),
            created.clone(),
            closure.clone(),
            owner.clone(),
            command_constraint(cmd),
        )
    };
    assert!(bind_cmd(other).is_err());
    let target = bind_cmd(root.clone()).unwrap();
    assert!(child.is_child_of(&target.command_constraint().unwrap().command));
    assert!(
        NativeInvocationIssuer::new(CancelToken::default())
            .issue_command_recovery_child(&root, selection, CancelToken::default())
            .is_err()
    );
}

/// A restored tab is unloaded until something needs its view. A native load of it (the launch
/// bringing the front tab back, a menu, a service) runs under a tab command. The issuer admits
/// a recovery child only under a root load command of its own process lifetime that names the
/// tab; whose selection it is, the caller's registry decides.
#[test]
fn a_recovery_child_is_issued_only_under_a_root_load_command_that_names_the_tab() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let selection = recovery_blank(Surface::Docs, "Cached");
    let issue = |root: &NativeInvocationOperation, tab: &str| {
        issuer.issue_tab_recovery_child(root, tab, selection.clone(), CancelToken::default())
    };
    let named = |tab_id: &str| {
        [
            NativeEditorCommand::HydrateTab {
                tab_id: tab_id.into(),
            },
            NativeEditorCommand::ActivateTab {
                tab_id: tab_id.into(),
            },
        ]
    };
    for command in named("tab-1") {
        let root = issuer.issue_command(command, CancelToken::default());
        let child = issue(&root, "tab-1").unwrap();
        assert!(child.is_child_of(&root));
        assert_eq!(child.selection(), &selection);
        assert!(issue(&root, "tab-2").is_err());
        // The open-file issuer stays closed to a tab command.
        assert!(
            issuer
                .issue_command_recovery_child(&root, selection.clone(), CancelToken::default())
                .is_err()
        );
        // Another process lifetime.
        assert!(
            NativeInvocationIssuer::new(CancelToken::default())
                .issue_tab_recovery_child(&root, "tab-1", selection.clone(), CancelToken::default())
                .is_err()
        );
        // Only a recovery selection.
        let not_recovery = NativeInvocationSelection::NativeCommand(NativeEditorCommand::OpenHome);
        assert!(
            issuer
                .issue_tab_recovery_child(&root, "tab-1", not_recovery, CancelToken::default())
                .is_err()
        );
    }
    for command in [
        NativeEditorCommand::OpenHome,
        open_file(Surface::Docs, "cached.docx"),
    ] {
        let root = issuer.issue_command(command, CancelToken::default());
        assert!(issue(&root, "tab-1").is_err());
    }
    // A load command remembered under a startup is not a root command.
    let owner = synthetic_owner(ViewId(1), &RendererGeneration::new());
    let startup = issuer.issue_startup(Vec::new(), false, owner, CancelToken::default());
    for command in named("tab-1") {
        let remembered = issuer
            .issue_command_child(&startup, command, CancelToken::default())
            .unwrap();
        assert!(!remembered.is_root_native_command());
        assert!(issue(&remembered, "tab-1").is_err());
    }
    // The child binds to its view under the tab command, as one of a native open does.
    let [hydrate, _] = named("tab-1");
    let root = issuer.issue_command(hydrate, CancelToken::default());
    let child = issue(&root, "tab-1").unwrap();
    let created = RendererGeneration::new();
    let (_, closure, owner) = NativeClosureIssuer::new_with_owner(ViewId(22), created.clone());
    let target = RecoveryOpenTarget::bind_command(
        RecoveryOpenContext::NativeStartup(child.clone()),
        ViewId(22),
        created,
        closure,
        owner,
        command_constraint(root),
    )
    .unwrap();
    assert!(child.is_child_of(&target.command_constraint().unwrap().command));
}

#[test]
fn triple_recovery_binding_keeps_exact_lineage_and_browser_owner() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let (shell, root, command, child) =
        startup_command_fixture(&issuer, 80, "cached.docx", "Cached");
    let other_root = issuer.issue_startup(vec![], false, shell.clone(), CancelToken::default());
    let startup = |operation| StartupRecoveryConstraint {
        startup: operation,
        shell: shell.clone(),
        participants: vec![],
        cancel: CancelToken::default(),
        pending: CancelToken::default(),
    };
    let constraint = command_constraint(command);
    let created = RendererGeneration::new();
    let (_, closure, browser_owner) =
        NativeClosureIssuer::new_with_owner(ViewId(81), created.clone());
    let (_, _, foreign) = NativeClosureIssuer::new_with_owner(ViewId(81), created.clone());
    let context = RecoveryOpenContext::NativeStartup(child.clone());
    let bind_triple = |owner, root_op| {
        RecoveryOpenTarget::bind_startup_command(
            context.clone(),
            ViewId(81),
            created.clone(),
            closure.clone(),
            owner,
            startup(root_op),
            constraint.clone(),
            None,
        )
    };
    assert!(bind_triple(foreign, root.clone()).is_err());
    assert!(bind_triple(browser_owner.clone(), other_root).is_err());
    assert!(
        RecoveryOpenTarget::bind_command(
            context.clone(),
            ViewId(81),
            created.clone(),
            closure.clone(),
            browser_owner.clone(),
            constraint.clone(),
        )
        .is_err()
    );
    let target = bind_triple(browser_owner.clone(), root.clone()).unwrap();
    let snapshot = target.authority_snapshot().unwrap();
    assert!(target.browser_owner().same_owner(&browser_owner));
    assert!(
        snapshot
            .command
            .as_ref()
            .unwrap()
            .command
            .is_child_of(&root)
    );
    assert!(child.is_child_of(&snapshot.command.as_ref().unwrap().command));
}

#[test]
fn tab_commands_are_root_native_commands_of_the_shell_surface() {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let activate = NativeEditorCommand::ActivateTab {
        tab_id: "tab-1".into(),
    };
    let hydrate = NativeEditorCommand::HydrateTab {
        tab_id: "tab-1".into(),
    };
    for command in [activate.clone(), hydrate.clone()] {
        let operation = issuer.issue_command(command.clone(), CancelToken::default());
        assert!(operation.is_root_native_command());
        assert_eq!(operation.purpose(), NativeInvocationPurpose::NativeCommand);
        assert_eq!(operation.selection().surface(), Surface::Shell);
        assert_eq!(
            operation.selection(),
            &NativeInvocationSelection::NativeCommand(command)
        );
    }
    assert_ne!(activate, hydrate);
}
