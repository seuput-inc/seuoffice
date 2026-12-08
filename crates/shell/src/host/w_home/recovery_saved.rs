//! Recovery file-open continuation, retaining the selected target through every stage.
use crate::host::menu::doc_links::SavedLinks;
use shell_contract::slides::{
    OwnedRecentMove, OwnedTemplateMove, SlidesRecentFiles, SlidesTemplateSelectionHooks,
};
use shell_contract::{
    hosts::{OwnedEffectsHost, SavedSessionReceipt},
    ipc::{NativeRequestOwner, RecoverySeedReceipt},
    runtime::{CancelToken, Services},
};
use shell_ipc_w::{
    home_files::{Home, PreparedMovedMetadata},
    tabs::{PendingDirSave, SavedContinuation, SavedTabAck},
};
use std::sync::Arc;

pub(crate) type AdmitFn =
    Arc<dyn Fn(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String> + Send + Sync>;
pub(crate) type RevisionObserver =
    std::rc::Rc<dyn Fn(&shell_contract::ipc::NativeSaveRevisionReceipt) -> Result<(), String>>;
pub(crate) type ProjectRenamedFn =
    Box<dyn FnOnce(String, String, Box<dyn FnOnce(Result<(), String>)>)>;
pub(crate) type SessionFn = Box<dyn FnOnce(SavedTabAck) -> Result<SavedSessionReceipt, String>>;
pub(crate) type FinishFn = Box<dyn FnOnce(Result<(String, SavedTabAck, SessionFn), String>)>;

pub(crate) struct PendingMovePlan {
    pub(crate) services: Services,
    pub(crate) admit: AdmitFn,
    pub(crate) project_renamed: ProjectRenamedFn,
    pub(crate) links: SavedLinks,
    pub(crate) metadata: PreparedMovedMetadata,
    pub(crate) recent: Option<OwnedRecentMove>,
    pub(crate) templates: Vec<OwnedTemplateMove>,
    pub(crate) on_revision: RevisionObserver,
    pub(crate) skip_pending: bool,
    pub(crate) rename_err: &'static str,
    pub(crate) continuation_kind: &'static str,
}

type Done = Box<dyn FnOnce(Result<(), String>)>;

type WorkerCallback<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

pub(super) struct WorkerDone<T: Send + 'static>(Option<WorkerCallback<T>>);
impl<T: Send + 'static> WorkerDone<T> {
    pub(super) fn new(done: Box<dyn FnOnce(Result<T, String>) + Send>) -> Self {
        Self(Some(done))
    }
    pub(super) fn finish(mut self, result: Result<T, String>) {
        if let Some(done) = self.0.take() {
            done(result);
        }
    }
}
impl<T: Send + 'static> Drop for WorkerDone<T> {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(Err("The file continuation worker was dropped".into()));
        }
    }
}

pub(crate) fn no_native_revision_observer() -> RevisionObserver {
    std::rc::Rc::new(|_: &shell_contract::ipc::NativeSaveRevisionReceipt| {
        Err("renderer saved-file publication cannot accept a native revision".into())
    })
}

pub(crate) fn docs_file_opened_recovery(
    path: String,
    receipt: RecoverySeedReceipt,
    receiver: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    effects: OwnedEffectsHost,
    done: Done,
) {
    let mut done = Some(done);
    let available = crate::host::w::on_core_services_local(|provided, services| {
        let Some(done) = done.take() else {
            return;
        };
        let prepared = (|| {
            effects.with_recovery_open_effect_many(
                &receipt,
                &receiver,
                &[],
                &cancel,
                &pending,
                &mut || Ok(()),
            )?;
            let tabs = provided
                .all::<shell_ipc_w::tabs::TabsState>()
                .into_iter()
                .next()
                .ok_or("tab services unavailable")?;
            let home = provided
                .all::<Home>()
                .into_iter()
                .next()
                .ok_or("home services unavailable")?;
            let metadata = home.prepare_moved_metadata_recovery(
                &receipt, &receiver, &cancel, &pending, &effects,
            )?;
            let mut templates = Vec::new();
            let recent = if path.to_ascii_lowercase().ends_with(".pptx") {
                let snapshot = receipt.target().authority_snapshot()?;
                for hooks in provided.all::<dyn SlidesTemplateSelectionHooks>() {
                    templates.push(hooks.prepare_moved_recovery(
                        &receipt,
                        &snapshot,
                        &receiver,
                        &receiver,
                        &[],
                        &cancel,
                        &pending,
                        &effects,
                    )?);
                }
                let recent = provided
                    .all::<dyn SlidesRecentFiles>()
                    .into_iter()
                    .next()
                    .ok_or("Slides recent-file service unavailable")?;
                Some(recent.prepare_moved_recovery(
                    &receipt,
                    &snapshot,
                    &receiver,
                    &receiver,
                    &[],
                    &cancel,
                    &pending,
                    &effects,
                )?)
            } else {
                None
            };
            let links = SavedLinks::capture_recovery(
                receipt.clone(),
                receiver.clone(),
                Vec::new(),
                cancel.clone(),
                pending.clone(),
                effects.clone(),
                services.clone(),
            )?;
            let (r, recv, c, p, e) = (
                receipt.clone(),
                receiver.clone(),
                cancel.clone(),
                pending.clone(),
                effects.clone(),
            );
            let admit: AdmitFn =
                Arc::new(move |f| e.with_recovery_open_effect_many(&r, &recv, &[], &c, &p, f));
            let (s2, r2, recv2, c2, p2, e2) = (
                services.clone(),
                receipt.clone(),
                receiver.clone(),
                cancel.clone(),
                pending.clone(),
                effects.clone(),
            );
            let project_renamed: ProjectRenamedFn = Box::new(move |old, new, done| {
                super::project_file_renamed_recovery(
                    s2,
                    r2,
                    recv2,
                    Vec::new(),
                    c2,
                    p2,
                    e2,
                    old,
                    new,
                    done,
                );
            });
            Ok::<_, String>((
                tabs,
                PendingMovePlan {
                    services: services.clone(),
                    admit,
                    project_renamed,
                    links,
                    metadata,
                    recent,
                    templates,
                    on_revision: no_native_revision_observer(),
                    skip_pending: false,
                    rename_err: "The recovery rename was not admitted",
                    continuation_kind: "file-open",
                },
            ))
        })();
        let (tabs, plan) = match prepared {
            Ok(value) => value,
            Err(error) => return done(Err(error)),
        };
        let original = path.clone();
        tabs.prepare_docs_file_opened_recovery(
            path,
            receipt,
            receiver,
            cancel,
            pending,
            effects,
            Box::new(move |result| match result {
                Ok(stage) => plan.apply_pending(
                    original,
                    stage,
                    Box::new(move |res| match res {
                        Ok((_, ack, session)) => match session(ack) {
                            Ok(receipt) => receipt.finalize(done),
                            Err(error) => done(Err(error)),
                        },
                        Err(error) => done(Err(error)),
                    }),
                ),
                Err(error) => done(Err(error)),
            }),
        );
    });
    if !available && let Some(done) = done {
        done(Err(
            "Recovery file publication requires the core thread".into()
        ));
    }
}

impl PendingMovePlan {
    pub(crate) fn apply_pending(self, path: String, stage: SavedContinuation, done: FinishFn) {
        if self.skip_pending {
            return done(Ok((path, stage.ack, stage.publication.session)));
        }
        let Some((dir, set_at)) = stage.pending.pending().cloned() else {
            return done(Ok((path, stage.ack, stage.publication.session)));
        };
        let now = main_core::packages::pdf_structure::files::system_now_ms();
        if now - set_at > 30.0 * 60.0 * 1000.0 {
            return match stage.pending.clear_if_current() {
                Ok(()) => done(Ok((path, stage.ack, stage.publication.session))),
                Err(error) => done(Err(error)),
            };
        }
        let services = self.services.clone();
        let admit = self.admit.clone();
        let workers = services.workers.clone();
        let input = path.clone();
        let complete = WorkerDone(Some(shell_ipc_w::home_files::back_to_core(
            services.core.clone(),
            move |eligible: Result<bool, String>| match eligible {
                Err(error) => done(Err(error)),
                Ok(false) => done(Ok((path, stage.ack, stage.publication.session))),
                Ok(true) => match stage.pending.clear_if_current() {
                    Err(error) => done(Err(error)),
                    Ok(()) => self.move_pending(path, dir, stage, done),
                },
            },
        )));
        workers.spawn(Box::new(move || {
            complete.finish(
                resolve_default_root(&services, &admit)
                    .map(|root| PendingDirSave::eligible_source(&input, &root, set_at)),
            )
        }));
    }

    fn move_pending(self, path: String, dir: String, stage: SavedContinuation, done: FinishFn) {
        let paths = stage.pending.matching_paths();
        let admit = self.admit.clone();
        let workers = self.services.workers.clone();
        let input = path.clone();
        let rename_err = self.rename_err;
        let complete = WorkerDone(Some(shell_ipc_w::home_files::back_to_core(
            self.services.core.clone(),
            move |result: Result<Option<(String, Vec<usize>)>, String>| match result {
                Err(error) => done(Err(error)),
                Ok(None) => done(Ok((path, stage.ack, stage.publication.session))),
                Ok(Some((new, matched))) => self.after_move(path, new, matched, stage, done),
            },
        )));
        workers.spawn(Box::new(move || {
            let result = (|| {
                if !std::path::Path::new(&dir).exists() {
                    return Ok(None);
                }
                let name = jscompat::node_path::host::basename(&input, None);
                let target =
                    main_core::shell::mcp::tools::document_tools::unique_path_in(&dir, &name);
                let mut renamed = None;
                admit(&mut || {
                    renamed = Some(std::fs::rename(&input, &target));
                    Ok(())
                })?;
                match renamed.ok_or(rename_err)? {
                    Ok(()) => Ok(Some((
                        target,
                        PendingDirSave::select_after_move(&input, &paths),
                    ))),
                    Err(error) => {
                        eprintln!("[shell] move new file into folder failed: {error}");
                        Ok(None)
                    }
                }
            })();
            complete.finish(result);
        }));
    }

    fn after_move(
        self,
        old: String,
        new: String,
        matched: Vec<usize>,
        stage: SavedContinuation,
        done: FinishFn,
    ) {
        let Self {
            services,
            project_renamed,
            metadata,
            links,
            recent,
            templates,
            on_revision,
            continuation_kind,
            ..
        } = self;
        let failed_path = new.clone();
        let done: FinishFn = Box::new(move |result| {
            done(result.map_err(|error| {
                format!(
                    "The file moved to {failed_path}, but its {continuation_kind} continuation failed: {error}"
                )
            }))
        });
        metadata.replace(
            old.clone(),
            new.clone(),
            Box::new(move |result| {
                if let Err(error) = result {
                    return done(Err(format!("{error:?}")));
                }
                project_renamed(
                    old.clone(),
                    new.clone(),
                    Box::new(move |result| {
                        if let Err(error) = result {
                            return done(Err(error));
                        }
                        let moved_old = old.clone();
                        let moved_new = new.clone();
                        links.moved(
                            old,
                            new,
                            Box::new(move |result| {
                                if let Err(error) = result {
                                    return done(Err(error));
                                }
                                if let Some(recent) = recent {
                                    recent(
                                        moved_old.clone(),
                                        moved_new.clone(),
                                        Box::new(|result| {
                                            if let Err(error) = result {
                                                eprintln!(
                                                    "[slides] moving recent file failed: {error}"
                                                );
                                            }
                                        }),
                                    );
                                }
                                run_templates(
                                    templates.into_iter(),
                                    moved_old.clone(),
                                    moved_new.clone(),
                                    services.core.clone(),
                                    Box::new(move |result| {
                                        if let Err(error) = result {
                                            return done(Err(error));
                                        }
                                        let moved = match stage.pending.acknowledge_move(
                                            moved_old,
                                            moved_new.clone(),
                                            matched,
                                        ) {
                                            Ok(moved) => moved,
                                            Err(error) => return done(Err(error)),
                                        };
                                        let ack = moved.ack;
                                        let session = stage.publication.session;
                                        (stage.publication.publish)(
                                            ack.clone(),
                                            Box::new(move |result| {
                                                if let Err(error) = result {
                                                    return done(Err(error));
                                                }
                                                (moved.notify)(
                                                    on_revision,
                                                    Box::new(move |result| match result {
                                                        Ok(()) => {
                                                            done(Ok((moved_new, ack, session)))
                                                        }
                                                        Err(error) => done(Err(error)),
                                                    }),
                                                );
                                            }),
                                        );
                                    }),
                                );
                            }),
                        );
                    }),
                );
            }),
        );
    }
}

fn run_templates(
    mut hooks: std::vec::IntoIter<OwnedTemplateMove>,
    old: String,
    new: String,
    core: Arc<dyn shell_contract::runtime::Thread>,
    done: Done,
) {
    let Some(hook) = hooks.next() else {
        return done(Ok(()));
    };
    let (hook_old, hook_new) = (old.clone(), new.clone());
    let completed =
        shell_ipc_w::home_files::back_to_core(core.clone(), move |result| match result {
            Ok(()) => run_templates(hooks, old, new, core, done),
            Err(error) => done(Err(error)),
        });
    hook(hook_old, hook_new, completed);
}

fn resolve_default_root(services: &Services, admit: &AdmitFn) -> Result<String, String> {
    use main_core::packages::electron_utils::default_save_dir::configured_default_save_dir_authorized;
    let shared = services
        .hosts
        .get::<shell_ipc_w::SharedSaveDirState>()
        .ok_or("save directory state unavailable")?
        .clone();
    let before = shared.lock().map_err(|error| error.to_string())?.clone();
    let mut resolved = before.clone();
    let mut refusal = None;
    let mut admit_fs = |effect: &mut dyn FnMut()| {
        admit(&mut || {
            effect();
            Ok(())
        })
        .map_err(|error| {
            refusal = Some(error.clone());
            main_core::node_fs::NodeError {
                code: None,
                message: error,
            }
        })
    };
    let root = configured_default_save_dir_authorized(
        &crate::paths::ShellPaths::new(),
        &mut resolved,
        main_core::packages::pdf_structure::files::system_now_ms(),
        &mut admit_fs,
    )
    .map_err(|error| error.0);
    if let Some(error) = refusal {
        return Err(error);
    }
    let root = root?;
    let mut resolved = Some(resolved);
    admit(&mut || {
        if let Ok(mut current) = shared.try_lock() {
            current.publish_resolution(
                &before,
                resolved
                    .take()
                    .ok_or("save directory cache publication was repeated")?,
            );
        }
        Ok(())
    })?;
    Ok(root)
}
