use super::app::{MindmapApp, Seed, Unopened};
use super::hosts::OpenStatus;
use crate::owned_recovery::{self, RecoveryApplying, RecoveryOpenPolicy};
use crate::value::{buffer, obj, string, thrown};
use main_core::packages::electron_utils::atomic_write::owned::{Admission, admitted};
use main_core::packages::electron_utils::recovery_contract::{
    RecoveryOpenDecision, RecoveryOpenDone, RecoveryOpenFileRequest, RecoveryOpenUntitledRequest,
};
use main_core::packages::electron_utils::recovery_store::{RecoveryIdentity, recovery_copy_path};
use main_core::packages::electron_utils::save_conflict::{SaveDiskState, record_disk_state};
use main_core::shell::renderer_disposal::Failure;
use shell_contract::ipc::{CallContext, RecoveryOpenTarget, RecoverySeedReceipt};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};
use std::collections::HashSet;

const POLICY: RecoveryOpenPolicy = RecoveryOpenPolicy {
    view_mismatch: "The recovery target does not match the map",
    with_browser_owner: true,
    reject_if_active: None,
    replaced_on_finish: "The recovery request was replaced",
    consumed_on_finish: "The recovery seed was consumed",
    seed_released: "The recovery seed was released",
    target_released: "The map recovery target was released",
    view_closed: "The mindmap view was closed",
    watch_seed_losses: false,
    remove_seed_on_finish_err: true,
};

pub(super) enum PreparedRecovery {
    File {
        path: String,
        response: IpcValue,
        save_path: bool,
        disk: Option<SaveDiskState>,
        owned: Option<(String, RecoveryIdentity)>,
        restored_untitled: bool,
        imported: Option<String>,
    },
    Untitled {
        bytes: Vec<u8>,
        request: RecoveryOpenUntitledRequest,
        copy_path: String,
    },
}

pub(super) fn initialized(
    app: &MindmapApp,
    cx: &CallContext,
    args: crate::value::Args,
) -> Result<IpcValue, IpcError> {
    let (token, ok, error) = owned_recovery::parse_initialized_args(
        &args,
        "The recovery acknowledgement token is required",
        "The map could not be initialized",
    )?;
    if super::saved_open::initialized(app, cx, token, ok, &error)? {
        return Ok(IpcValue::Null);
    }
    let owner = super::owned_save::native_owner(cx)?;
    let effects = owned_recovery::effects(&app.0.services).map_err(thrown)?;
    let book = app.0.state.borrow().recovery_open.clone();
    let receipt = book
        .with_applying(cx.sender.view, |p| p.receipt.clone())
        .ok_or_else(|| thrown("No map recovery is awaiting initialization"))?;
    let mut document = None;
    effects
        .with_recovery_open_effect(&receipt, &owner, &cx.cancel, &mut || {
            let state = app.0.state.borrow();
            let doc = book
                .with_applying(cx.sender.view, |pending| -> Result<_, String> {
                    if pending.token != token
                        || !state
                            .documents
                            .get(&cx.sender.view)
                            .is_some_and(|doc| doc.same_generation(&pending.document))
                        || state
                            .revisions
                            .get(&cx.sender.view)
                            .copied()
                            .unwrap_or_default()
                            != pending.meta
                    {
                        return Err("The recovery acknowledgement belongs to another map".into());
                    }
                    Ok(pending.document.clone())
                })
                .ok_or("No map recovery is awaiting initialization")??;
            document = Some(doc);
            Ok(())
        })
        .map_err(thrown)?;
    let document = document.ok_or_else(|| thrown("The map document was released"))?;
    owned_recovery::settle_recovery_initialized(
        &app.0.services,
        &receipt,
        None,
        owner,
        document,
        &cx.cancel,
        ok,
        error,
    )?;
    book.clear_applying_if(cx.sender.view, token);
    Ok(IpcValue::Null)
}

fn retain_applying(
    app: &MindmapApp,
    view: ViewId,
    receipt: RecoverySeedReceipt,
    result: &mut IpcValue,
) -> Result<(), IpcError> {
    let token = jscompat::random_uuid();
    let (book, document, revision) = {
        let state = app.0.state.borrow();
        (
            state.recovery_open.clone(),
            state
                .documents
                .get(&view)
                .cloned()
                .ok_or_else(|| thrown("The map document was released"))?,
            state.revisions.get(&view).copied().unwrap_or_default(),
        )
    };
    owned_recovery::attach_recovery_token(result, &token)?;
    let loss =
        owned_recovery::watch_document_loss(&document, &receipt, "The map document was replaced");
    book.set_applying(
        view,
        RecoveryApplying {
            token,
            receipt,
            document,
            meta: revision,
            _losses: vec![loss],
        },
    );
    Ok(())
}

impl MindmapApp {
    fn recovery_book(&self) -> owned_recovery::RecoveryOpenBook<PreparedRecovery, u64> {
        self.0.state.borrow().recovery_open.clone()
    }

    fn begin_recovery(
        &self,
        view: ViewId,
        target: &RecoveryOpenTarget,
        authority: shell_contract::ipc::RecoveryAuthoritySnapshot,
        done: RecoveryOpenDone,
    ) -> Option<(u64, Admission)> {
        self.recovery_book().begin(
            &self.0.services,
            view,
            target,
            authority,
            done,
            POLICY,
            || {
                let mut state = self.0.state.borrow_mut();
                state.next_gen = state
                    .next_gen
                    .checked_add(1)
                    .ok_or("The recovery request sequence is exhausted")?;
                Ok(state.next_gen)
            },
            move |ticket| {
                super::with_app(|app| {
                    app.finish_recovery(
                        view,
                        ticket,
                        Err("The recovery operation was released".into()),
                    );
                });
            },
        )
    }

    fn finish_recovery(&self, view: ViewId, ticket: u64, result: Result<PreparedRecovery, String>) {
        self.recovery_book()
            .finish(&self.0.services, view, ticket, result, POLICY, |prepared| {
                let mut state = self.0.state.borrow_mut();
                if let PreparedRecovery::File { path, .. } = prepared {
                    state.open_path.insert(view, path.clone());
                    state.allowed.insert(view, HashSet::from([path.clone()]));
                    state.unopened.insert(view, Unopened::Pending);
                } else {
                    state.open_path.remove(&view);
                    state.save_path.remove(&view);
                }
                Ok(())
            });
    }

    pub(super) fn cancel_recovery_open(&self, view: ViewId) {
        self.recovery_book().cancel(view, POLICY);
    }

    pub fn open_file_with_decision(
        &self,
        view: ViewId,
        request: &RecoveryOpenFileRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        let authority = match owned_recovery::validate_open_file(target, Surface::Mindmap, request)
        {
            Ok(value) => value,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = self.begin_recovery(view, target, authority, done) else {
            return;
        };
        let directory = self.user_data_dir();
        let identity = super::recovery::file_identity(&request.file_path);
        let copy_path = match recovery_copy_path(&directory, &identity) {
            Ok(path) => path,
            Err(error) => return self.finish_recovery(view, ticket, Err(error.message)),
        };
        let held_elsewhere = self
            .0
            .state
            .borrow()
            .recovery
            .iter()
            .any(|(other, recovery)| {
                *other != view
                    && !recovery.crashed
                    && recovery.owned.iter().any(|(key, _)| key == &copy_path)
            });
        let shared = self.0.recovery_state.clone();
        let engine = self.0.engine.clone();
        let request = request.clone();
        self.offload(
            move || {
                admitted(&admission, || ()).map_err(|error| error.message)?;
                let path = request.file_path;
                if path.to_lowercase().ends_with(".mm") {
                    let metadata = std::fs::metadata(&path).map_err(|error| {
                        main_core::node_fs::node_error(&error, "stat", &path).message
                    })?;
                    if metadata.len() > 32 * 1024 * 1024 {
                        return Err("The FreeMind file exceeds the import limit".into());
                    }
                    let bytes = std::fs::read(&path).map_err(|error| {
                        main_core::node_fs::node_error(&error, "read", &path).message
                    })?;
                    let name = jscompat::node_path::host::basename(&path, None);
                    let title = name[..name.len() - 3].to_owned();
                    admitted(&admission, || ()).map_err(|error| error.message)?;
                    return Ok(PreparedRecovery::File {
                        path,
                        response: obj([
                            ("status", string("import")),
                            ("importer", string("freemind")),
                            ("bytes", buffer(bytes)),
                            ("title", string(title.clone())),
                        ]),
                        save_path: false,
                        disk: None,
                        owned: None,
                        restored_untitled: false,
                        imported: Some(title),
                    });
                }
                let original = std::fs::read(&path);
                if request.decision == RecoveryOpenDecision::Restore && !held_elsewhere {
                    match std::fs::read(&copy_path) {
                        Ok(restored) => {
                            crate::owned_recovery::mark_loaded(
                                &shared, &directory, &identity, &admission,
                            )
                            .map_err(|error| error.message)?;
                            if engine.open_xmind(&restored)?.status == OpenStatus::Ok {
                                let original_opens = match original.as_ref() {
                                    Ok(bytes) => engine.open_xmind(bytes)?.status == OpenStatus::Ok,
                                    Err(_) => false,
                                };
                                let disk =
                                    original_opens.then(|| record_disk_state(&path)).flatten();
                                admitted(&admission, || ()).map_err(|error| error.message)?;
                                return Ok(PreparedRecovery::File {
                                    path,
                                    response: obj([
                                        ("status", string("ok")),
                                        ("bytes", buffer(restored)),
                                        (
                                            "restored",
                                            string(if original_opens {
                                                "file"
                                            } else {
                                                "untitled"
                                            }),
                                        ),
                                    ]),
                                    save_path: original_opens,
                                    disk,
                                    owned: Some((copy_path, identity)),
                                    restored_untitled: !original_opens,
                                    imported: None,
                                });
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(
                                main_core::node_fs::node_error(&error, "read", &copy_path).message
                            );
                        }
                    }
                }
                let bytes = original.map_err(|error| {
                    main_core::node_fs::node_error(&error, "read", &path).message
                })?;
                let opened = engine.open_xmind(&bytes)?;
                let save_path = opened.status == OpenStatus::Ok;
                let disk = save_path.then(|| record_disk_state(&path)).flatten();
                let response = if save_path {
                    obj([("status", string("ok")), ("bytes", buffer(bytes))])
                } else {
                    obj([("status", string(opened.status.as_str()))])
                };
                admitted(&admission, || ()).map_err(|error| error.message)?;
                Ok(PreparedRecovery::File {
                    path,
                    response,
                    save_path,
                    disk,
                    owned: None,
                    restored_untitled: false,
                    imported: None,
                })
            },
            move |app, result| app.finish_recovery(view, ticket, result),
        );
    }

    pub fn open_untitled_copy(
        &self,
        view: ViewId,
        request: &RecoveryOpenUntitledRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        let authority = match owned_recovery::validate_open_copy(target, Surface::Mindmap, request)
        {
            Ok(value) => value,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = self.begin_recovery(view, target, authority, done) else {
            return;
        };
        let directory = self.user_data_dir();
        let shared = self.0.recovery_state.clone();
        let request = request.clone();
        self.offload(
            move || {
                admitted(&admission, || ()).map_err(|error| error.message)?;
                let copy_path =
                    recovery_copy_path(&directory, &request.copy).map_err(|error| error.message)?;
                let bytes = std::fs::read(&copy_path).map_err(|error| {
                    main_core::node_fs::node_error(&error, "read", &copy_path).message
                })?;
                crate::owned_recovery::mark_loaded(&shared, &directory, &request.copy, &admission)
                    .map_err(|error| error.message)?;
                admitted(&admission, || ()).map_err(|error| error.message)?;
                Ok(PreparedRecovery::Untitled {
                    bytes,
                    request,
                    copy_path,
                })
            },
            move |app, result| app.finish_recovery(view, ticket, result),
        );
    }

    fn recovery_receipt(&self, cx: &CallContext) -> Result<Option<RecoverySeedReceipt>, IpcError> {
        self.recovery_book().receipt(
            cx.sender.view,
            "The recovery input has not finished preparing",
            None,
            "The recovery queue has not committed",
        )
    }

    pub(super) fn recovery_pending_path(
        &self,
        cx: &CallContext,
    ) -> Result<Option<IpcValue>, IpcError> {
        let Some(receipt) = self.recovery_receipt(cx)? else {
            return Ok(None);
        };
        let owner = super::owned_save::native_owner(cx)?;
        let book = self.recovery_book();
        let mut result = None;
        owned_recovery::effects(&self.0.services)
            .map_err(thrown)?
            .with_recovery_open_effect(&receipt, &owner, &cx.cancel, &mut || {
                result = Some(
                    book.with_seed(cx.sender.view, |seed| {
                        receipt
                            .target()
                            .same_binding(&seed.target)
                            .then(|| match &seed.prepared {
                                PreparedRecovery::File { path, .. } => string(path.clone()),
                                PreparedRecovery::Untitled { .. } => IpcValue::Null,
                            })
                    })
                    .flatten()
                    .ok_or("The recovery seed was released")?,
                );
                Ok(())
            })
            .map_err(thrown)?;
        Ok(result)
    }

    fn take_recovery(
        &self,
        cx: &CallContext,
        path: Option<&str>,
    ) -> Result<Option<(PreparedRecovery, RecoverySeedReceipt)>, IpcError> {
        let Some(receipt) = self.recovery_receipt(cx)? else {
            return Ok(None);
        };
        let owner = super::owned_save::native_owner(cx)?;
        let book = self.recovery_book();
        let mut prepared = None;
        owned_recovery::effects(&self.0.services)
            .map_err(thrown)?
            .with_recovery_open_effect(&receipt, &owner, &cx.cancel, &mut || {
                book.with_seed(cx.sender.view, |seed| -> Result<(), String> {
                    if !receipt.target().same_binding(&seed.target) {
                        return Err("The recovery seed was released".into());
                    }
                    match (&seed.prepared, path) {
                        (PreparedRecovery::File { path: selected, .. }, Some(path))
                            if selected == path =>
                        {
                            Ok(())
                        }
                        (PreparedRecovery::Untitled { .. }, None) => Ok(()),
                        _ => Err("The recovery request does not match the prepared input".into()),
                    }
                })
                .ok_or("The recovery seed was released")??;
                prepared = book.take_seed(cx.sender.view).map(|seed| seed.prepared);
                Ok(())
            })
            .map_err(thrown)?;
        Ok(prepared.map(|prepared| (prepared, receipt)))
    }

    pub(super) fn open_recovery_file(
        &self,
        cx: &CallContext,
        path: &str,
    ) -> Result<Option<IpcValue>, IpcError> {
        let Some((prepared, receipt)) = self.take_recovery(cx, Some(path))? else {
            return Ok(None);
        };
        let mut error_owner = super::owned_save::native_owner(cx)?;
        let opened = (|| -> Result<IpcValue, IpcError> {
            let PreparedRecovery::File {
                path,
                response,
                save_path,
                disk,
                owned,
                restored_untitled,
                imported,
            } = prepared
            else {
                return Err(thrown("The prepared recovery input is not a file"));
            };
            let owner = self.replace_save_document(cx)?;
            error_owner = owner.clone();
            let effects = owned_recovery::effects(&self.0.services).map_err(thrown)?;
            let view = cx.sender.view;
            let mut response = Some(response);
            let mut result = None;
            effects
                .with_owned_effect(&owner, &owner, &cx.cancel, &cx.cancel, &mut || {
                    let mut state = self.0.state.borrow_mut();
                    if save_path || restored_untitled || imported.is_some() {
                        state.unopened.remove(&view);
                    } else {
                        state.unopened.insert(view, Unopened::Failed);
                    }
                    if save_path {
                        state.save_path.insert(view, path.clone());
                    } else {
                        state.save_path.remove(&view);
                    }
                    if let Some(disk) = disk.clone() {
                        state
                            .disk_states
                            .entry(view)
                            .or_default()
                            .insert(path.clone(), disk);
                    }
                    if let Some(title) = imported.clone() {
                        state.imported.insert(view, (path.clone(), title));
                    }
                    if let Some((copy_path, identity)) = owned.clone() {
                        let recovery = state.recovery.entry(view).or_default();
                        recovery.owned.push((copy_path, identity.clone()));
                        if restored_untitled {
                            recovery.untitled_copy = Some(identity);
                            recovery.save_as_default = Some(path.clone());
                        }
                    }
                    result = response.take();
                    Ok(())
                })
                .map_err(thrown)?;
            let mut result =
                result.ok_or_else(|| thrown("The recovery file response was not admitted"))?;
            retain_applying(self, view, receipt.clone(), &mut result)?;
            Ok(result)
        })();
        match opened {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let effects = owned_recovery::effects(&self.0.services).map_err(thrown)?;
                owned_recovery::settle_or_fail_receipt(
                    &effects,
                    &receipt,
                    None,
                    &error_owner,
                    &cx.cancel,
                    &error.message,
                );
                Err(error)
            }
        }
    }

    pub(super) fn take_recovery_seed(
        &self,
        cx: &CallContext,
    ) -> Result<Option<IpcValue>, IpcError> {
        let Some((prepared, receipt)) = self.take_recovery(cx, None)? else {
            return Ok(None);
        };
        let owner = super::owned_save::native_owner(cx)?;
        let opened = (|| -> Result<IpcValue, IpcError> {
            let PreparedRecovery::Untitled {
                bytes,
                request,
                copy_path,
            } = prepared
            else {
                return Err(thrown(
                    "The prepared recovery input is not an untitled copy",
                ));
            };
            let effects = owned_recovery::effects(&self.0.services).map_err(thrown)?;
            let mut seed = Some(Seed::Copy(bytes));
            let mut result = None;
            effects
                .with_owned_effect(&owner, &owner, &cx.cancel, &cx.cancel, &mut || {
                    let mut state = self.0.state.borrow_mut();
                    let recovery = state.recovery.entry(cx.sender.view).or_default();
                    recovery.untitled_copy = Some(request.copy.clone());
                    recovery
                        .owned
                        .push((copy_path.clone(), request.copy.clone()));
                    recovery.title = Some(request.title.clone());
                    recovery.save_as_default = request
                        .save_as_default_path
                        .clone()
                        .filter(|path| !path.is_empty());
                    result = seed.take();
                    Ok(())
                })
                .map_err(thrown)?;
            let seed = result.ok_or_else(|| thrown("The recovery seed was not admitted"))?;
            let mut result = seed.to_value();
            retain_applying(self, cx.sender.view, receipt.clone(), &mut result)?;
            Ok(result)
        })();
        match opened {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let effects = owned_recovery::effects(&self.0.services).map_err(thrown)?;
                owned_recovery::settle_or_fail_receipt(
                    &effects,
                    &receipt,
                    None,
                    &owner,
                    &cx.cancel,
                    &error.message,
                );
                Err(error)
            }
        }
    }
}
