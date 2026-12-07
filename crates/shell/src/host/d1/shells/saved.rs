//! The owned form of index.ts2244–2345 and applyPendingDir1607–1633.
//! Sheets and EPUB skip placement. Slides' recent-file move is intentionally
//! launched without awaiting it, before template selection and editor notices.
//! afterFileMoved is outside the original rename catch, so a metadata/observer
//! error reports the actual moved path and never replays a published prefix.
//! The legacy String-returning W API still warns on that error; native saves
//! consume this Result continuation instead.
use crate::host::menu::doc_links::SavedLinks;
use crate::host::w_home::{
    AdmitFn, PendingMovePlan, ProjectRenamedFn, RevisionObserver, no_native_revision_observer,
};
use main_core::shell::tab_manager::TabKind;
use shell_contract::slides::{SlidesRecentFiles, SlidesTemplateSelectionHooks};
use shell_contract::{
    hosts::{OwnedEffectsHost, SavedFile},
    ipc::NativeRequestOwner,
    runtime::CancelToken,
};
use shell_ipc_w::{home_files::Home, tabs::SavedContinuation};
use std::path::PathBuf;
use std::sync::Arc;

type Done = Box<dyn FnOnce(Result<SavedFile<PathBuf>, String>)>;

/// Core-only entry and completion. No receipt or editor actor crosses a worker.
#[allow(clippy::too_many_arguments)]
pub(crate) fn file_saved_owned(
    origin: NativeRequestOwner,
    destination: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    effects: OwnedEffectsHost,
    path: PathBuf,
    document_links: bool,
    done: Done,
) {
    file_saved_many_owned_extra(
        origin,
        destination,
        Vec::new(),
        cancel,
        pending,
        Vec::new(),
        effects,
        path,
        document_links,
        done,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn file_saved_many_owned(
    origin: NativeRequestOwner,
    destination: NativeRequestOwner,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    effects: OwnedEffectsHost,
    path: PathBuf,
    document_links: bool,
    done: Done,
) {
    file_saved_many_owned_extra(
        origin,
        destination,
        participants,
        cancel,
        pending,
        Vec::new(),
        effects,
        path,
        document_links,
        done,
    );
}

#[allow(clippy::large_enum_variant)]
enum SavedMode {
    Owned {
        origin: NativeRequestOwner,
        destination: NativeRequestOwner,
    },
    Existing {
        revision: shell_contract::ipc::NativeSaveRevisionAuthority,
        snapshot: shell_contract::ipc::NativeSaveRevisionSnapshot,
        on_revision: RevisionObserver,
    },
}

#[allow(clippy::too_many_arguments)]
fn file_saved_with(
    mode: SavedMode,
    mut participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
    path: PathBuf,
    document_links: bool,
    done: Done,
) {
    let (origin, destination, existing, on_revision, core_err) = match &mode {
        SavedMode::Owned {
            origin,
            destination,
        } => (
            origin.clone(),
            destination.clone(),
            None,
            no_native_revision_observer(),
            "owned saved-file publication requires the registered core thread",
        ),
        SavedMode::Existing {
            snapshot,
            on_revision,
            ..
        } => {
            let owner = snapshot.selection().binding().owner().clone();
            (
                owner.clone(),
                owner,
                Some((snapshot.clone(), path.clone())),
                on_revision.clone(),
                "existing-document saved-file publication requires the registered core thread",
            )
        }
    };
    participants.push(destination.clone());
    let mut done = Some(done);
    let available = crate::host::w::on_core_services_local(|provided, services| {
        let Some(done) = done.take() else {
            return;
        };
        let prepared = (|| {
            let path_str = path
                .to_str()
                .ok_or("the saved file path is not Unicode")?
                .to_owned();
            let admit: AdmitFn = {
                let (o, p, c, d, a, e, ex) = (
                    origin.clone(),
                    participants.clone(),
                    cancel.clone(),
                    pending.clone(),
                    additional.clone(),
                    effects.clone(),
                    existing.clone(),
                );
                Arc::new(move |effect| {
                    let extra: Vec<_> = a.iter().collect();
                    if let Some((snapshot, expected)) = &ex {
                        e.with_native_save_revision_snapshot_effect(
                            snapshot,
                            &p,
                            &c,
                            &d,
                            &extra,
                            &mut || {
                                if snapshot.selection().path() != expected {
                                    return Err(
                                        "the saved destination changed after publication".into()
                                    );
                                }
                                effect()
                            },
                        )
                    } else {
                        e.with_owned_effect_many_extra(&o, &p, &c, &d, &extra, effect)
                    }
                })
            };
            admit(&mut || Ok(()))?;
            let tabs = provided
                .all::<shell_ipc_w::tabs::TabsState>()
                .into_iter()
                .next()
                .ok_or("tab services unavailable")?;
            let kind = tabs
                .details_of(destination.view)
                .ok_or("the saved document is no longer open")?
                .kind;
            let home = provided
                .all::<Home>()
                .into_iter()
                .next()
                .ok_or("home services unavailable")?;
            let is_pptx = path_str.to_ascii_lowercase().ends_with(".pptx");
            let mut templates = Vec::new();
            let (metadata, links, recent) = match &mode {
                SavedMode::Owned { .. } => {
                    let metadata = home.prepare_moved_metadata_many_owned_extra(
                        &origin,
                        &destination,
                        &participants,
                        &cancel,
                        &pending,
                        &additional,
                        &effects,
                    )?;
                    let links = SavedLinks::capture_many_extra(
                        origin.clone(),
                        destination.clone(),
                        participants.clone(),
                        cancel.clone(),
                        pending.clone(),
                        additional.clone(),
                        effects.clone(),
                        services.clone(),
                    )?;
                    let recent = if is_pptx {
                        for hooks in provided.all::<dyn SlidesTemplateSelectionHooks>() {
                            templates.push(hooks.prepare_moved_many_owned_extra(
                                &origin,
                                &destination,
                                &participants,
                                &cancel,
                                &pending,
                                &additional,
                                &effects,
                            )?);
                        }
                        let recent = provided
                            .all::<dyn SlidesRecentFiles>()
                            .into_iter()
                            .next()
                            .ok_or("Slides recent-file service unavailable")?;
                        Some(recent.prepare_moved_many_owned_extra(
                            &origin,
                            &destination,
                            &participants,
                            &cancel,
                            &pending,
                            &additional,
                            &effects,
                        )?)
                    } else {
                        None
                    };
                    (metadata, links, recent)
                }
                SavedMode::Existing { snapshot, .. } => {
                    let dest = snapshot.selection();
                    let metadata = home.prepare_moved_metadata_existing_document(
                        dest,
                        &participants,
                        &cancel,
                        &pending,
                        &additional,
                        &effects,
                    )?;
                    let links = SavedLinks::capture_existing_document(
                        dest.clone(),
                        participants.clone(),
                        cancel.clone(),
                        pending.clone(),
                        additional.clone(),
                        effects.clone(),
                        services.clone(),
                    )?;
                    let recent = if is_pptx {
                        for hooks in provided.all::<dyn SlidesTemplateSelectionHooks>() {
                            templates.push(hooks.prepare_moved_existing_document(
                                dest.binding(),
                                &participants,
                                &cancel,
                                &pending,
                                &additional,
                                &effects,
                            )?);
                        }
                        let recent = provided
                            .all::<dyn SlidesRecentFiles>()
                            .into_iter()
                            .next()
                            .ok_or("Slides recent-file service unavailable")?;
                        Some(recent.prepare_moved_existing_document(
                            dest.binding(),
                            &participants,
                            &cancel,
                            &pending,
                            &additional,
                            &effects,
                        )?)
                    } else {
                        None
                    };
                    (metadata, links, recent)
                }
            };
            let project_renamed: ProjectRenamedFn = {
                let (s, o, dst, p, c, d, a, e) = (
                    services.clone(),
                    origin.clone(),
                    destination.clone(),
                    participants.clone(),
                    cancel.clone(),
                    pending.clone(),
                    additional.clone(),
                    effects.clone(),
                );
                Box::new(move |old, new, done| {
                    if let Some((snapshot, _)) = existing {
                        crate::host::w_home::project_file_renamed_existing_document(
                            s,
                            snapshot.selection().clone(),
                            p,
                            c,
                            d,
                            a,
                            e,
                            old,
                            new,
                            done,
                        );
                    } else {
                        crate::host::w_home::project_file_renamed_owned_extra(
                            s, o, dst, p, c, d, a, e, old, new, done,
                        );
                    }
                })
            };
            let links_for_note = links.clone();
            let plan = PendingMovePlan {
                services: services.clone(),
                admit,
                project_renamed,
                links,
                metadata,
                recent,
                templates,
                on_revision,
                skip_pending: matches!(kind, TabKind::Sheets | TabKind::Epub),
                rename_err: "the pending save rename was not admitted",
                continuation_kind: "saved-file",
            };
            Ok::<_, String>((tabs, path_str, kind, links_for_note, plan))
        })();
        let (tabs, saved_path, kind, links, plan) = match prepared {
            Ok(value) => value,
            Err(error) => return done(Err(error)),
        };
        let after_path = saved_path.clone();
        let on_stage: Box<dyn FnOnce(Result<SavedContinuation, String>)> =
            Box::new(move |result| {
                let stage = match result {
                    Ok(stage) => stage,
                    Err(error) => return done(Err(error)),
                };
                let finish_move = |plan: PendingMovePlan,
                                   p: String,
                                   s: SavedContinuation,
                                   done: Box<dyn FnOnce(Result<SavedFile<PathBuf>, String>)>| {
                    plan.apply_pending(
                        p,
                        s,
                        Box::new(move |res| {
                            done(res.and_then(|(final_path, ack, session)| {
                                session(ack).map(|session| SavedFile {
                                    path: PathBuf::from(final_path),
                                    session,
                                })
                            }))
                        }),
                    );
                };
                if document_links {
                    let next_path = after_path.clone();
                    links.note_saved(
                        after_path,
                        kind == TabKind::Slides,
                        Box::new(move |result| match result {
                            Ok(()) => finish_move(plan, next_path, stage, done),
                            Err(error) => done(Err(error)),
                        }),
                    );
                } else {
                    finish_move(plan, after_path, stage, done);
                }
            });
        match mode {
            SavedMode::Owned { .. } => tabs.file_saved_many_owned_extra(
                saved_path,
                origin,
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
                on_stage,
            ),
            SavedMode::Existing { revision, .. } => tabs.file_saved_existing_document(
                revision,
                path,
                participants,
                cancel,
                pending,
                additional,
                effects,
                on_stage,
            ),
        }
    });
    if !available && let Some(done) = done {
        done(Err(core_err.into()));
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn file_saved_many_owned_extra(
    origin: NativeRequestOwner,
    destination: NativeRequestOwner,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
    path: PathBuf,
    document_links: bool,
    done: Done,
) {
    file_saved_with(
        SavedMode::Owned {
            origin,
            destination,
        },
        participants,
        cancel,
        pending,
        additional,
        effects,
        path,
        document_links,
        done,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn file_saved_existing_document(
    revision: shell_contract::ipc::NativeSaveRevisionAuthority,
    expected_path: PathBuf,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
    document_links: bool,
    on_revision: RevisionObserver,
    done: Done,
) {
    let snapshot = match revision.snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => return done(Err(error)),
    };
    file_saved_with(
        SavedMode::Existing {
            revision,
            snapshot,
            on_revision,
        },
        participants,
        cancel,
        pending,
        additional,
        effects,
        expected_path,
        document_links,
        done,
    );
}
