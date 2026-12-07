use super::super::owned_save::{SaveRevision, SaveScope};
use super::*;
use crate::staged::StagedOutput;
use file_commit::PublicationMode;
use std::path::{Path, PathBuf};

struct Staging(PathBuf);
impl Staging {
    fn create(id: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("seuoffice-slides-pdf-{id}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(in crate::slides) fn export_pdf(app: &App, cx: &CallContext, args: Args, responder: Responder) {
    let mut op = args.get(0).clone();
    let path = match as_str(field(&op, "filePath")) {
        Some(path) => path.to_owned(),
        None => return responder.reply(Err(thrown("The PDF destination is required"))),
    };
    eprintln!(
        "[slides] view {}: export-pdf asked for {path}",
        cx.sender.view.0
    );
    let save_id = as_str(field(&op, "saveRequestId")).map(str::to_owned);
    let scope = match app.export_scope(cx, as_str(field(&op, "saveRequestId")), "pdf", &path) {
        Ok(scope) => scope,
        Err(error) => {
            eprintln!("[slides] export-pdf scope refused: {}", error.message);
            return responder.reply(Err(error));
        }
    };
    let revision = match scope.revision(app) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("[slides] export-pdf revision refused: {}", error.message);
            return responder.reply(Err(error));
        }
    };
    let id = app.shell.random_uuid();
    let shell = app.shell.clone();
    let request = scope.request.clone();
    let invocation = scope.invocation.clone();
    let destination = scope.native_destination.clone();
    let services = app.services.clone();
    let index = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let result = stage_and_write(
            &*shell,
            &mut op,
            &path,
            &id,
            &request,
            invocation,
            destination,
        );
        super::super::post_to(&services, index, move |app| {
            app.pdf_export_written(scope, revision, save_id, path, result, responder)
        });
    }));
}

fn stage_and_write(
    shell: &dyn super::super::engine::SlidesShell,
    op: &mut IpcValue,
    path: &str,
    id: &str,
    request: &crate::owned_save::OwnedSave,
    invocation: Option<shell_contract::ipc::NativeInvocationDocument>,
    destination: Option<shell_contract::ipc::NativeSaveDestination>,
) -> Result<StagedOutput, String> {
    let staging = Staging::create(id)?;
    let staged = staging.0.join("presentation.pdf");
    let staged = staged
        .to_str()
        .ok_or("The PDF staging path is not Unicode")?;
    let IpcValue::Object(entries) = op else {
        return Err("The PDF export request must be an object".into());
    };
    let entry = entries
        .iter_mut()
        .find(|(key, _)| key == "filePath")
        .ok_or("The PDF destination is required")?;
    entry.1 = string(staged);
    let participants = request.participants(&[]);
    let result = match (&request.authority, invocation, destination.as_ref()) {
        (crate::owned_save::SaveAuthority::Renderer(origin), Some(document), None) => shell
            .export_pdf_native_invocation(
                op,
                &document,
                origin,
                &request.destination,
                &request.cancel,
                &request.pending,
                &participants,
                &request.additional,
                &request.effects,
            ),
        (crate::owned_save::SaveAuthority::Renderer(origin), None, None) => shell.export_pdf_owned(
            op,
            origin,
            &request.destination,
            &request.cancel,
            &request.pending,
            &participants,
            &request.additional,
            &request.effects,
        ),
        (crate::owned_save::SaveAuthority::Native(_), None, Some(destination)) => shell
            .export_pdf_existing_document(
                op,
                destination,
                &participants,
                &request.cancel,
                &request.pending,
                &request.additional,
                &request.effects,
            ),
        _ => return Err("The PDF save authority does not match its destination".into()),
    };
    eprintln!(
        "[slides] the PDF renderer answered ok={} error={:?}",
        result.ok, result.error
    );
    if !result.ok {
        return Err(result
            .error
            .unwrap_or_else(|| "The PDF renderer did not complete".into()));
    }
    if result.path.as_deref() != Some(staged) {
        return Err("The PDF renderer returned another staging path".into());
    }
    let bytes = std::fs::read(staged).map_err(|error| error.to_string())?;
    StagedOutput::prepare(Path::new(path), bytes, PublicationMode::Replace)
}

use crate::generated_pub::{GeneratedComplete, GeneratedResult};

pub(in crate::slides) fn wake_generated_publications(app: &App) {
    app.state.borrow().generated_publications.clone().wake_all();
}

impl App {
    fn pdf_export_written(
        &self,
        scope: SaveScope,
        revision: SaveRevision,
        save_id: Option<String>,
        path: String,
        result: Result<StagedOutput, String>,
        responder: Responder,
    ) {
        let published = match result.map_err(thrown).and_then(|mut staged| {
            if scope.invocation.is_some() {
                // the headless invocation has no staged-publication service, so
                // the rename itself runs inside the invocation's own admission
                return scope
                    .effect_at_revision(self, &revision, || staged.publish_in_gate())
                    .and_then(|published| published)
                    .map(|()| None);
            }
            let mut validate = || {
                scope
                    .check_revision_state(self, &revision)
                    .map_err(|error| error.message)
            };
            scope
                .request
                .publish_staged(scope.native_destination.as_ref(), staged, &mut validate)
                .map(Some)
        }) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("[slides] the PDF was not published: {}", error.message);
                return responder.reply(Err(error));
            }
        };
        eprintln!(
            "[slides] the PDF is published: {}",
            if published.is_some() {
                "yes"
            } else {
                "no (headless)"
            }
        );
        if self.shell.is_headless() {
            return responder.reply(Ok(obj([
                ("ok", IpcValue::Bool(true)),
                ("path", string(path)),
            ])));
        }
        let Some((output, input)) = published else {
            return responder.reply(Err(thrown("The PDF output was not published")));
        };
        let request = scope.request.clone();
        let reply_path = path.clone();
        let accepted = scope.reload_losses.clone().unwrap_or_else(|| {
            std::sync::Arc::new(std::sync::Mutex::new(
                super::super::owned_save::ReloadLossWatch::default(),
            ))
        });
        let accepted_callback = accepted.clone();
        let pending = request.pending.clone();
        let origin = match &request.authority {
            crate::owned_save::SaveAuthority::Renderer(origin) => Some(origin.clone()),
            crate::owned_save::SaveAuthority::Native(_) => None,
        };
        let cancel = request.cancel.clone();
        let callback_core = self.services.core.clone();
        let callback_index = self.registry_index;
        let callback_id = save_id.clone();
        let on_accepted = Box::new(move |marker: shell_contract::hosts::AcceptedPdfReload| {
            let bundle =
                if let Some(origin) = origin.as_ref().filter(|origin| marker.retires(origin)) {
                    match origin.accepted_reload_losses(&marker, &cancel, &pending) {
                        Ok(bundle) => Some(bundle),
                        Err(error) => {
                            if let Ok(mut watch) = accepted_callback.lock() {
                                watch.failure = Some(error);
                            }
                            pending.cancel();
                            return;
                        }
                    }
                } else {
                    None
                };
            let tokens = bundle.as_ref().map_or_else(
                || {
                    vec![
                        marker.browser_loss().clone(),
                        marker.reservation_loss().clone(),
                    ]
                },
                |bundle| bundle.tokens().cloned().collect(),
            );
            let mut subscriptions = Vec::with_capacity(tokens.len());
            for loss in tokens {
                let pending = pending.clone();
                let core = callback_core.clone();
                let id = callback_id.clone();
                subscriptions.push(loss.on_cancel(move || {
                    pending.cancel();
                    if let Some(id) = &id {
                        let id = id.clone();
                        core.post(Box::new(move || {
                            crate::slides::with_app(callback_index, |app| {
                                app.finish_owned_save(
                                    &id,
                                    Err(thrown("The PDF reload operation was released")),
                                )
                            });
                        }));
                    }
                }));
            }
            match accepted_callback.lock() {
                Ok(mut watch) => {
                    watch.marker = Some(marker);
                    watch.bundle = bundle;
                    watch.subscriptions = subscriptions;
                }
                Err(_) => pending.cancel(),
            }
        });
        let app_handle = self.clone();
        let complete: GeneratedComplete = Box::new(move |answer: &GeneratedResult, finish| {
            let app = &app_handle;
            let result = answer
                .as_ref()
                .map_err(|error| thrown(error.clone()))
                .and_then(|outcome| {
                    match outcome {
                        shell_contract::hosts::GeneratedPathOutcome::NotOpened => {
                            scope.effect_at_revision(app, &revision, || ())?
                        }
                        shell_contract::hosts::GeneratedPathOutcome::Opened(receipt) => {
                            {
                                let watch = accepted.lock().map_err(|_| {
                                    thrown("The PDF reload operation state is unavailable")
                                })?;
                                if let Some(error) = &watch.failure {
                                    return Err(thrown(error.clone()));
                                }
                                if watch.marker.as_ref().is_some_and(|marker| {
                                    marker.browser_loss().is_cancelled()
                                        || marker.reservation_loss().is_cancelled()
                                }) || watch.bundle.as_ref().is_some_and(|bundle| {
                                    bundle
                                        .tokens()
                                        .any(shell_contract::runtime::CancelToken::is_cancelled)
                                }) {
                                    return Err(thrown("The PDF reload reservation was released"));
                                }
                            }
                            receipt
                                .with_terminal_commit(&mut || {
                                    scope
                                        .check_revision_state(app, &revision)
                                        .map_err(|error| error.message)
                                })
                                .map_err(thrown)?;
                            if let Some(id) = &save_id {
                                let mut state = app.state.borrow_mut();
                                let save = state
                                    .owned_saves
                                    .get_mut(id)
                                    .filter(|save| {
                                        save.scope
                                            .request
                                            .pending
                                            .same_token(&scope.request.pending)
                                    })
                                    .ok_or_else(|| thrown("The save copy request was released"))?;
                                save.copy_completion = Some((revision.clone(), receipt.clone()));
                            }
                        }
                        shell_contract::hosts::GeneratedPathOutcome::CleanupPending(_) => {
                            return Err(thrown("The PDF cleanup did not reach a terminal result"));
                        }
                    }
                    Ok(obj([
                        ("ok", IpcValue::Bool(true)),
                        ("path", string(reply_path)),
                    ]))
                });
            responder.reply(result);
            finish();
        });
        let pubs = self.state.borrow().generated_publications.clone();
        let id = self.shell.random_uuid();
        let core_wake = self.services.core.clone();
        let core_finish = self.services.core.clone();
        let index = self.registry_index;
        let wake = match pubs.reserve(
            id.clone(),
            move |id| {
                core_wake.post(Box::new(move || {
                    super::super::with_app(index, |app| {
                        app.state.borrow().generated_publications.clone().wake(&id)
                    });
                }));
            },
            move |id| {
                core_finish.post(Box::new(move || {
                    super::super::with_app(index, |app| {
                        app.state
                            .borrow()
                            .generated_publications
                            .clone()
                            .finish(&id)
                    });
                }));
            },
            complete,
        ) {
            Ok(wake) => wake,
            Err(complete) => {
                complete(
                    &Err("The PDF completion could not be reserved".into()),
                    Box::new(|| {}),
                );
                return;
            }
        };
        match self.shell.prepare_reveal_export(
            output,
            Some(input),
            request.participants(&[]),
            request.cancel.clone(),
            request.pending.clone(),
            request.additional.clone(),
            request.effects.clone(),
            on_accepted,
            wake.clone(),
        ) {
            Ok(prepared) => {
                let _ = pubs.install(&id, prepared, wake);
            }
            Err(error) => pubs.fail(&id, error),
        }
    }
}
