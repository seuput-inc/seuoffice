use super::super::engine::{PreparedOpen, RenderOwner};
use super::super::state::{App, DeckHandle, SlideSession, StagedBinding};
use crate::owned_recovery::{self, RecoveryApplying, RecoveryOpenPolicy};
use crate::value::{obj, thrown};
use main_core::packages::electron_utils::atomic_write::owned::{Admission, admitted, write_json};
use main_core::packages::electron_utils::recovery_contract::{
    RecoveryOpenDecision, RecoveryOpenDone, RecoveryOpenFileRequest, RecoveryOpenUntitledRequest,
};
use main_core::packages::electron_utils::recovery_store::{
    RecoveryAdoptOptions, RecoveryAdoptPlan, RecoveryCopyState, RecoveryIdentity,
    RecoveryPinnedRead, RecoveryPinnedSnapshot, recovery_copy_path,
};
use main_core::packages::electron_utils::save_conflict::{SaveDiskState, record_disk_state};
use main_core::shell::renderer_disposal::Failure;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{CallContext, RecoveryOpenTarget};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

const POLICY: RecoveryOpenPolicy = RecoveryOpenPolicy {
    view_mismatch: "The recovery target does not match the presentation",
    with_browser_owner: false,
    reject_if_active: None,
    replaced_on_finish: "The recovery request was replaced",
    consumed_on_finish: "The recovery seed was consumed",
    seed_released: "The recovery seed was released",
    target_released: "The presentation recovery target was released",
    view_closed: "The presentation view was closed",
    watch_seed_losses: false,
    remove_seed_on_finish_err: true,
};

pub(crate) enum PreparedRecovery {
    File {
        path: String,
        bytes: Vec<u8>,
        password: Option<String>,
        disk: Option<SaveDiskState>,
        recovered: bool,
        snapshot: Option<Box<RecoveryPinnedSnapshot>>,
    },
    Untitled {
        bytes: Vec<u8>,
        identity: RecoveryIdentity,
        password: Option<String>,
        suggested: String,
    },
}

pub(crate) fn initialized(
    app: &App,
    cx: &CallContext,
    args: crate::value::Args,
) -> Result<IpcValue, IpcError> {
    if let Some(result) = super::super::saved_load::initialized(app, cx, &args) {
        return result;
    }
    let (token, ok, error) = owned_recovery::parse_initialized_args(
        &args,
        "The recovery acknowledgement token is required",
        "The presentation could not be initialized",
    )?;
    let owner = super::super::session::render_owner(cx)?;
    let effects = owned_recovery::effects(&app.services).map_err(thrown)?;
    let book = app.state.borrow().recovery_open.clone();
    let receipt = book
        .with_applying(cx.sender.view, |p| p.receipt.clone())
        .ok_or_else(|| thrown("No presentation recovery is awaiting initialization"))?;
    let authority_snapshot = receipt.target().authority_snapshot().map_err(thrown)?;
    let mut document = None;
    effects
        .with_recovery_open_snapshot(
            &receipt,
            &authority_snapshot,
            &owner,
            &[],
            &cx.cancel,
            &cx.cancel,
            &mut || {
                let state = app.state.borrow();
                let doc = book
                    .with_applying(cx.sender.view, |current| -> Result<_, String> {
                        if current.token != token
                            || !state
                                .session(cx.sender.view)
                                .is_some_and(|session| session.id == current.meta)
                            || !state
                                .save_lifetime(cx.sender.view)
                                .is_some_and(|doc| doc.same_generation(&current.document))
                        {
                            return Err(
                                "The recovery acknowledgement belongs to another presentation"
                                    .into(),
                            );
                        }
                        Ok(current.document.clone())
                    })
                    .ok_or("No presentation recovery is awaiting initialization")??;
                document = Some(doc);
                Ok(())
            },
        )
        .map_err(thrown)?;
    let document = document.ok_or_else(|| thrown("The presentation document was released"))?;
    owned_recovery::settle_recovery_initialized(
        &app.services,
        &receipt,
        Some(&authority_snapshot),
        owner,
        document,
        &cx.cancel,
        ok,
        error,
    )?;
    book.clear_applying_if(cx.sender.view, token);
    Ok(IpcValue::Null)
}

pub(crate) fn abandon(app: &App, view: ViewId) {
    let book = app.state.borrow().recovery_open.clone();
    book.cancel(view, POLICY);
}

fn start(
    app: &App,
    view: ViewId,
    target: &RecoveryOpenTarget,
    snapshot: shell_contract::ipc::RecoveryAuthoritySnapshot,
    done: RecoveryOpenDone,
) -> Option<(u64, Admission)> {
    let index = app.registry_index;
    let book = app.state.borrow().recovery_open.clone();
    book.begin(
        &app.services,
        view,
        target,
        snapshot,
        done,
        POLICY,
        || {
            let mut state = app.state.borrow_mut();
            state.next_ticket = state
                .next_ticket
                .checked_add(1)
                .ok_or("The recovery request sequence is exhausted")?;
            Ok(state.next_ticket)
        },
        move |ticket| {
            super::super::with_app(index, |app| {
                finish(
                    app,
                    view,
                    ticket,
                    Err("The recovery operation was released".into()),
                );
            });
        },
    )
}

fn current(app: &App, view: ViewId, ticket: u64) -> Option<RecoveryOpenTarget> {
    app.state
        .borrow()
        .recovery_open
        .preparing_target(view, ticket)
}

fn finish(app: &App, view: ViewId, ticket: u64, result: Result<PreparedRecovery, String>) {
    let book = app.state.borrow().recovery_open.clone();
    book.finish(&app.services, view, ticket, result, POLICY, |_| Ok(()));
}

fn copy_state(
    directory: &str,
    identity: &RecoveryIdentity,
    state: RecoveryCopyState,
    admission: &Admission,
) -> Result<(), String> {
    let copy = recovery_copy_path(directory, identity).map_err(|error| error.message)?;
    owned_recovery::set_copy_state_admitted(identity, &copy, state, admission)
}

#[allow(clippy::too_many_arguments)]
fn repair_failed_copy(
    app: &App,
    effects: OwnedEffectsHost,
    receipt: shell_contract::ipc::RecoverySeedReceipt,
    authority_snapshot: shell_contract::ipc::RecoveryAuthoritySnapshot,
    owner: RenderOwner,
    cancel: shell_contract::runtime::CancelToken,
    snapshot: RecoveryPinnedSnapshot,
    error: IpcError,
    responder: shell_contract::ipc::Responder,
) {
    let admission_effects = effects.clone();
    let admission_receipt = receipt.clone();
    let admission_authority = authority_snapshot.clone();
    let admission_owner = owner.clone();
    let admission_cancel = cancel.clone();
    let admission: Admission = std::sync::Arc::new(move |effect| {
        let mut effect = Some(effect);
        let mut value = None;
        admission_effects
            .with_recovery_open_snapshot(
                &admission_receipt,
                &admission_authority,
                &admission_owner,
                &[],
                &admission_cancel,
                &admission_cancel,
                &mut || {
                    value = Some(effect
                        .take()
                        .ok_or("The recovery effect was already consumed")?(
                    ));
                    Ok(())
                },
            )
            .map_err(|message| main_core::node_fs::NodeError {
                code: None,
                message,
            })?;
        value.ok_or_else(|| main_core::node_fs::NodeError {
            code: None,
            message: "The recovery effect was not admitted".into(),
        })
    });
    let services = app.services.clone();
    let index = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let outcome = match snapshot.prepare_copy_state(RecoveryCopyState::Later) {
            Some(plan) => plan.write_via(&mut |path, metadata| {
                write_json(path, metadata, admission.clone()).map(|()| true)
            }),
            None => Ok(false),
        };
        super::super::post_to(&services, index, move |app| {
            match outcome {
                Ok(true) => {}
                Ok(false) => eprintln!(
                    "[slides] could not mark the recovery copy as later: metadata is unavailable"
                ),
                Err(failure) => eprintln!(
                    "[slides] could not mark the recovery copy as later: {}",
                    failure.message
                ),
            }
            owned_recovery::settle_or_fail_receipt(
                &effects,
                &receipt,
                Some(&authority_snapshot),
                &owner,
                &cancel,
                &error.message,
            );
            responder.reply(Err(error));
            app.pump();
        });
    }));
}

fn prepare_file(
    app: &App,
    view: ViewId,
    ticket: u64,
    request: RecoveryOpenFileRequest,
    prepared: Result<PreparedOpen, String>,
    admission: Admission,
) {
    if current(app, view, ticket).is_none() {
        return;
    }
    let prepared = match prepared {
        Ok(PreparedOpen::Rejected) => {
            return finish(app, view, ticket, Err("Recovery was cancelled.".into()));
        }
        Ok(prepared) => prepared,
        Err(error) => return finish(app, view, ticket, Err(error)),
    };
    let engine = app.engine.clone();
    let shared = app.recovery_state.clone();
    let directory = crate::host::path_string(
        app.services
            .paths
            .path(shell_contract::runtime::PathName::UserData),
    );
    let services = app.services.clone();
    let index = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let result = (|| {
            admitted(&admission, || ()).map_err(|error| error.message)?;
            let (path, raw, password) = match prepared {
                PreparedOpen::Plain(path) => {
                    let bytes =
                        super::super::lifecycle::read_file(&path).map_err(|error| error.message)?;
                    (path, bytes, None)
                }
                PreparedOpen::Unlocked {
                    path,
                    bytes,
                    password,
                } => (path, bytes, Some(password)),
                PreparedOpen::Rejected => return Err("Recovery was cancelled.".into()),
            };
            let disk = record_disk_state(&path);
            let original = if raw.is_empty() {
                engine.create_blank_pptx().map_err(|error| error.0)?
            } else {
                raw
            };
            let identity = super::file_recovery_id(&path);
            let mut recovered = false;
            let mut retained_snapshot = None;
            let bytes = if request.decision == RecoveryOpenDecision::Restore {
                let pinned_directory = directory.clone();
                let pinned_identity = identity.clone();
                let pinned = admitted(&admission, move || {
                    RecoveryPinnedRead::open(&pinned_directory, &pinned_identity)
                })
                .map_err(|error| error.message)?;
                match pinned {
                    Ok(pinned) => {
                        let mut snapshot = pinned.read().map_err(|error| error.message)?;
                        let copy = std::mem::take(&mut snapshot.bytes);
                        crate::owned_recovery::mark_loaded(
                            &shared, &directory, &identity, &admission,
                        )
                        .map_err(|error| error.message)?;
                        retained_snapshot = Some(Box::new(snapshot));
                        if engine.is_encrypted_ooxml(&copy).map_err(|error| error.0)? {
                            match password.as_deref().and_then(|password| {
                                engine.decrypt_office_file(&copy, password).ok()
                            }) {
                                Some(bytes) => {
                                    recovered = true;
                                    bytes
                                }
                                None => {
                                    copy_state(
                                        &directory,
                                        &identity,
                                        RecoveryCopyState::Later,
                                        &admission,
                                    )?;
                                    original
                                }
                            }
                        } else {
                            recovered = true;
                            copy
                        }
                    }
                    Err(error) if error.code == Some("ENOENT") => original,
                    Err(error) => return Err(error.message),
                }
            } else {
                original
            };
            admitted(&admission, || ()).map_err(|error| error.message)?;
            Ok(PreparedRecovery::File {
                path,
                bytes,
                password,
                disk,
                recovered,
                snapshot: if recovered { retained_snapshot } else { None },
            })
        })();
        super::super::post_to(&services, index, move |app| {
            finish(app, view, ticket, result)
        });
    }));
}

#[allow(clippy::type_complexity)]
fn restore_unlocked(
    app: &App,
    view: ViewId,
    ticket: u64,
    request: RecoveryOpenUntitledRequest,
    admission: Admission,
    unlocked: Result<Option<(Vec<u8>, Option<String>)>, String>,
) {
    if current(app, view, ticket).is_none() {
        return;
    }
    let (bytes, password) = match unlocked {
        Ok(Some(value)) => value,
        Ok(None) => return finish(app, view, ticket, Err("Recovery was cancelled.".into())),
        Err(error) => return finish(app, view, ticket, Err(error)),
    };
    let title = request
        .title
        .strip_suffix(".pptx")
        .or_else(|| request.title.strip_suffix(".PPTX"))
        .unwrap_or(&request.title)
        .to_owned();
    let title = if title.is_empty() {
        app.tm("untitledDeck", &[])
    } else {
        title
    };
    let suggested = request
        .save_as_default_path
        .clone()
        .unwrap_or_else(|| format!("{title}.pptx"));
    let directory = crate::host::path_string(
        app.services
            .paths
            .path(shell_contract::runtime::PathName::UserData),
    );
    let shell = app.shell.clone();
    let services = app.services.clone();
    let index = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let result = (|| {
            let identity = match request.copy {
                RecoveryIdentity::Untitled(identity) => RecoveryIdentity::Untitled(identity),
                RecoveryIdentity::File(file) => {
                    let source =
                        recovery_copy_path(&directory, &RecoveryIdentity::File(file.clone()))
                            .map_err(|error| error.message)?;
                    let plan = RecoveryAdoptPlan::prepare(
                        &directory,
                        "slides",
                        &source,
                        &RecoveryAdoptOptions {
                            title,
                            ext: ".pptx".into(),
                            state: Some(RecoveryCopyState::Undecided),
                            original_path: Some(
                                request.save_as_default_path.unwrap_or(file.file_path),
                            ),
                        },
                        &|| shell.random_uuid(),
                        &super::now_ms,
                    )
                    .map_err(|error| error.message)?
                    .ok_or("Recovery copy not found.")?;
                    let identity = plan
                        .publish_via_owned(
                            &mut |effect| admitted(&admission, effect),
                            &mut |path, json| {
                                write_json(path, json, admission.clone()).map(|()| true)
                            },
                        )
                        .map_err(|error| error.message)?
                        .ok_or("The recovery copy could not be adopted")?;
                    RecoveryIdentity::Untitled(identity)
                }
            };
            admitted(&admission, || ()).map_err(|error| error.message)?;
            Ok(PreparedRecovery::Untitled {
                bytes,
                identity,
                password,
                suggested,
            })
        })();
        super::super::post_to(&services, index, move |app| {
            finish(app, view, ticket, result)
        });
    }));
}

impl
    main_core::packages::electron_utils::recovery_contract::RecoveryEditorContract<
        ViewId,
        RecoveryOpenTarget,
    > for super::super::SlidesViews
{
    fn kind(&self) -> &str {
        "slides"
    }
    fn write_copies_now(&self, done: Box<dyn FnOnce(Result<(), Failure>)>) {
        done(self.0.run_recovery_pass(true).map_err(Failure));
    }
    fn open_file_with_decision(
        &self,
        view: &ViewId,
        request: &RecoveryOpenFileRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        let snapshot = match owned_recovery::validate_open_file(target, Surface::Slides, request) {
            Ok(snapshot) => snapshot,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = start(&self.0, *view, target, snapshot.clone(), done)
        else {
            return;
        };
        let view = *view;
        let request = request.clone();
        let services = self.0.services.clone();
        let index = self.0.registry_index;
        self.0.shell.prepare_for_recovery_open(
            target.clone(),
            snapshot,
            request.file_path.clone(),
            Box::new(move |result| {
                super::super::post_to(&services, index, move |app| {
                    prepare_file(app, view, ticket, request, result, admission)
                });
            }),
        );
    }
    fn open_untitled_copy(
        &self,
        view: &ViewId,
        request: &RecoveryOpenUntitledRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        let snapshot = match owned_recovery::validate_open_copy(target, Surface::Slides, request) {
            Ok(snapshot) => snapshot,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = start(&self.0, *view, target, snapshot.clone(), done)
        else {
            return;
        };
        let view = *view;
        let request = request.clone();
        let target = target.clone();
        let directory = crate::host::path_string(
            self.0
                .services
                .paths
                .path(shell_contract::runtime::PathName::UserData),
        );
        let engine = self.0.engine.clone();
        let services = self.0.services.clone();
        let index = self.0.registry_index;
        self.0.services.workers.spawn(Box::new(move || {
            let result = (|| {
                admitted(&admission, || ()).map_err(|error| error.message)?;
                let path =
                    recovery_copy_path(&directory, &request.copy).map_err(|error| error.message)?;
                let bytes = std::fs::read(&path).map_err(|error| {
                    main_core::node_fs::node_error(&error, "read", &path).message
                })?;
                let encrypted = engine.is_encrypted_ooxml(&bytes).map_err(|error| error.0)?;
                admitted(&admission, || ()).map_err(|error| error.message)?;
                Ok((bytes, encrypted))
            })();
            super::super::post_to(&services, index, move |app| {
                if current(app, view, ticket).is_none() {
                    return;
                }
                match result {
                    Err(error) => finish(app, view, ticket, Err(error)),
                    Ok((bytes, false)) => restore_unlocked(
                        app,
                        view,
                        ticket,
                        request,
                        admission,
                        Ok(Some((bytes, None))),
                    ),
                    Ok((bytes, true)) => {
                        let services = app.services.clone();
                        let index = app.registry_index;
                        app.shell.unlock_recovery_copy_prepared(
                            target,
                            snapshot,
                            request.title.clone(),
                            bytes,
                            Box::new(move |result| {
                                super::super::post_to(&services, index, move |app| {
                                    restore_unlocked(
                                        app,
                                        view,
                                        ticket,
                                        request,
                                        admission,
                                        result.map(|value| {
                                            value.map(|(bytes, password)| (bytes, Some(password)))
                                        }),
                                    )
                                });
                            }),
                        );
                    }
                }
            });
        }));
    }
    fn is_unprotectable(&self, _view: &ViewId) -> bool {
        false
    }
}

pub(crate) fn consume(
    app: &App,
    cx: &CallContext,
    fit: f64,
    responder: &mut Option<shell_contract::ipc::Responder>,
) -> Result<Option<IpcValue>, IpcError> {
    let view = cx.sender.view;
    let owner = super::super::session::render_owner(cx)?;
    let book = app.state.borrow().recovery_open.clone();
    let queued = match book.with_seed(view, |s| (s.target.clone(), s.receipt.clone())) {
        Some(pair) => pair,
        None if book.is_preparing(view) => {
            return Err(thrown("The recovery input has not finished preparing"));
        }
        None => return Ok(None),
    };
    let (target, receipt) = queued;
    let receipt = receipt.ok_or_else(|| thrown("The recovery queue has not committed"))?;
    let authority_snapshot = target.authority_snapshot().map_err(thrown)?;
    let effects = owned_recovery::effects(&app.services).map_err(thrown)?;
    let mut prepared = None;
    effects
        .with_recovery_open_snapshot(
            &receipt,
            &authority_snapshot,
            &owner,
            &[],
            &cx.cancel,
            &cx.cancel,
            &mut || {
                if !owner
                    .context
                    .renderer()
                    .is_some_and(|renderer| renderer.same_generation(target.created()))
                {
                    return Err("The recovery renderer was replaced".into());
                }
                if !book
                    .with_seed(view, |seed| seed.target.same_binding(&target))
                    .unwrap_or(false)
                {
                    return Err("The recovery seed was already consumed".into());
                }
                prepared = book.take_seed(view).map(|seed| seed.prepared);
                Ok(())
            },
        )
        .map_err(thrown)?;
    let prepared = prepared.ok_or_else(|| thrown("The recovery seed was already consumed"))?;
    let mut failed_snapshot = None;
    let opened = (|| -> Result<IpcValue, IpcError> {
        let authority =
            super::super::open_authority::OpenAuthority::capture(app, &owner, cx.cancel.clone())?;
        let (path, bytes, password, disk, identity, suggested, dirty, snapshot) = match prepared {
            PreparedRecovery::File {
                path,
                bytes,
                password,
                disk,
                recovered,
                snapshot,
            } => (path, bytes, password, disk, None, None, recovered, snapshot),
            PreparedRecovery::Untitled {
                bytes,
                identity,
                password,
                suggested,
            } => (
                String::new(),
                bytes,
                password,
                None,
                Some(identity),
                Some(suggested),
                true,
                None,
            ),
        };
        let deck = match app.engine.open(&bytes) {
            Ok(deck) => deck,
            Err(error) => {
                failed_snapshot = snapshot;
                return Err(thrown(error.0));
            }
        };
        let mut session = SlideSession::new(&path, DeckHandle::new(deck, app.engine.clone()), fit);
        let session_id = session.id;
        let staged = StagedBinding::new(app.engine.clone(), deck, &owner)
            .map_err(|error| thrown(error.0))?;
        app.engine
            .adopt_embedded_fonts(deck, &owner)
            .map_err(|error| thrown(error.0))?;
        session.password = password;
        session.disk_state = disk;
        session.recovery_id = identity;
        session.ask_path_on_first_save = suggested.is_some();
        session.first_save_name = suggested;
        if dirty {
            session.core.mark_meta_dirty();
        }
        session.core.schedule_history_notify();
        let slides = app.render_all(&session, &owner)?;
        let payload = obj([
            ("slides", slides.clone()),
            (
                "size",
                app.size_value(app.engine.size(deck).map_err(|error| thrown(error.0))?),
            ),
        ]);
        let mut result = app.open_result(&session, slides)?;
        let owner: RenderOwner = authority.commit(app, &owner, None, Some(session), staged)?;
        if !path.is_empty() {
            app.push_recent(&path);
            app.shell.opened(view, &path);
        }
        if dirty {
            app.services
                .events
                .emit_to_owner_checked(&owner, "slides:deck-changed", vec![payload])
                .map_err(thrown)?;
        }
        let document = app
            .state
            .borrow()
            .save_lifetime(view)
            .cloned()
            .ok_or_else(|| thrown("The presentation document was released"))?;
        let token = app.shell.random_uuid();
        owned_recovery::attach_recovery_token(&mut result, &token)?;
        let loss = owned_recovery::watch_document_loss(
            &document,
            &receipt,
            "The presentation document was replaced",
        );
        book.set_applying(
            view,
            RecoveryApplying {
                token,
                receipt: receipt.clone(),
                document,
                meta: session_id,
                _losses: vec![loss],
            },
        );
        Ok(result)
    })();
    match opened {
        Ok(result) => Ok(Some(result)),
        Err(error) => {
            if let Some(snapshot) = failed_snapshot {
                let response = responder
                    .take()
                    .ok_or_else(|| thrown("The recovery response was released"))?;
                repair_failed_copy(
                    app,
                    effects,
                    receipt,
                    authority_snapshot,
                    owner,
                    cx.cancel.clone(),
                    *snapshot,
                    error,
                    response,
                );
                return Ok(None);
            }
            owned_recovery::settle_or_fail_receipt(
                &effects,
                &receipt,
                Some(&authority_snapshot),
                &owner,
                &cx.cancel,
                &error.message,
            );
            Err(error)
        }
    }
}
