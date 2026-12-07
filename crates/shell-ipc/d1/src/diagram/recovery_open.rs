use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use main_core::packages::electron_utils::atomic_write::owned::Admission;
use main_core::packages::electron_utils::recovery_contract::{
    RecoveryOpenDone, RecoveryOpenFileRequest, RecoveryOpenUntitledRequest,
};
use main_core::packages::electron_utils::recovery_store::{RecoveryIdentity, recovery_copy_path};
use main_core::packages::electron_utils::save_conflict::SaveDiskState;
use main_core::shell::renderer_disposal::Failure;
use shell_contract::ipc::{
    CallContext, NativeRequestOwner, RecoveryOpenTarget, RecoverySeedReceipt,
};
use shell_contract::runtime::RendererGeneration;
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use super::formats::is_compressed_file;
use super::state::{Import, Unopened};
use super::{DiagramFile, DiagramViews, lookup};
use crate::owned_recovery::{self, RecoveryApplying, RecoveryOpenPolicy};
use crate::value::{Args, obj, string, thrown};

static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

const POLICY: RecoveryOpenPolicy = RecoveryOpenPolicy {
    view_mismatch: "The recovery target belongs to another view",
    with_browser_owner: true,
    reject_if_active: Some("The diagram view already has a recovery operation"),
    replaced_on_finish: "The diagram recovery operation was replaced",
    consumed_on_finish: "The diagram recovery input was consumed",
    seed_released: "The diagram recovery seed was released",
    target_released: "The diagram recovery target was released",
    view_closed: "The diagram view was closed",
    watch_seed_losses: true,
    remove_seed_on_finish_err: false,
};

pub(super) enum Prepared {
    File {
        path: String,
        response: IpcValue,
        save_path: bool,
        clean: bool,
        disk: Option<SaveDiskState>,
        owned: Option<(String, RecoveryIdentity)>,
        restored_untitled: bool,
        imported: Option<String>,
        blocked: bool,
    },
    Untitled {
        xml: String,
        request: RecoveryOpenUntitledRequest,
        copy_path: String,
    },
}

fn owner(cx: &CallContext) -> Result<NativeRequestOwner, IpcError> {
    Ok(NativeRequestOwner {
        view: cx.sender.view,
        context: cx
            .native
            .clone()
            .ok_or_else(|| thrown("The recovery renderer has no native owner"))?,
    })
}

pub(super) fn file_response(file: DiagramFile, restored: Option<&str>) -> IpcValue {
    let compressed = is_compressed_file(&file.root, file.any_page_compressed, &file.xml);
    let mut fields = vec![
        ("status", string("ok")),
        ("xml", string(file.xml)),
        ("format", string(file.format.as_str())),
        ("compressed", IpcValue::Bool(compressed)),
    ];
    if let Some(restored) = restored {
        fields.push(("restored", string(restored)));
    }
    IpcValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

impl DiagramViews {
    fn recovery_book(&self) -> owned_recovery::RecoveryOpenBook<Prepared, bool> {
        self.with_state(|state| state.recovery_open.clone())
    }

    fn begin_recovery(
        &self,
        view: ViewId,
        target: &RecoveryOpenTarget,
        authority: shell_contract::ipc::RecoveryAuthoritySnapshot,
        done: RecoveryOpenDone,
    ) -> Option<(u64, Admission)> {
        let instance = self.0.id;
        self.recovery_book().begin(
            &self.0.services,
            view,
            target,
            authority,
            done,
            POLICY,
            || {
                self.with_state(|state| {
                    state.view(view);
                });
                Ok(NEXT_TICKET.fetch_add(1, Ordering::Relaxed))
            },
            move |ticket| {
                if let Some(views) = lookup(instance) {
                    views.finish_recovery(
                        view,
                        ticket,
                        Err("The recovery operation was released".into()),
                    );
                }
            },
        )
    }

    fn finish_recovery(&self, view: ViewId, ticket: u64, result: Result<Prepared, String>) {
        self.recovery_book()
            .finish(&self.0.services, view, ticket, result, POLICY, |prepared| {
                self.with_state(|state| {
                    let entry = state
                        .views
                        .get_mut(&view)
                        .ok_or("The diagram view was released")?;
                    entry.tracked = true;
                    match prepared {
                        Prepared::File { path, .. } => {
                            entry.open_path = Some(path.clone());
                            entry.allowed = Some(HashSet::from([path.clone()]));
                            entry.unopened = Some(Unopened::Pending);
                        }
                        Prepared::Untitled { .. } => {
                            entry.open_path = None;
                            entry.allowed = None;
                            entry.save_path = None;
                        }
                    }
                    Ok(())
                })
            });
    }

    pub(super) fn prepare_recovery_file(
        &self,
        view: ViewId,
        request: &RecoveryOpenFileRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        let authority = match owned_recovery::validate_open_file(target, Surface::Diagram, request)
        {
            Ok(value) => value,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = self.begin_recovery(view, target, authority, done) else {
            return;
        };
        let directory = self.user_data_dir();
        let identity = super::recovery::file_identity(&request.file_path);
        let copy = match recovery_copy_path(&directory, &identity) {
            Ok(copy) => copy,
            Err(error) => return self.finish_recovery(view, ticket, Err(error.message)),
        };
        let held = self.with_state(|state| {
            state.recovery.iter().any(|(other, recovery)| {
                *other != view && !recovery.crashed && recovery.owned.contains_key(&copy)
            })
        });
        let request = request.clone();
        let engine = self.0.engine.clone();
        let shared = self.0.recovery_state.clone();
        let headless = self.0.shell.is_headless();
        let core = self.0.services.core.clone();
        let instance = self.0.id;
        self.0.services.workers.spawn(Box::new(move || {
            let result = super::recovery_prepare::file(
                engine, shared, directory, request, headless, held, admission,
            );
            core.post(Box::new(move || {
                if let Some(views) = lookup(instance) {
                    views.finish_recovery(view, ticket, result);
                }
            }));
        }));
    }

    pub(super) fn prepare_recovery_copy(
        &self,
        view: ViewId,
        request: &RecoveryOpenUntitledRequest,
        target: &RecoveryOpenTarget,
        done: RecoveryOpenDone,
    ) {
        if request.copy.kind() != "diagram" {
            return done(Err(Failure("The recovery copy is not a diagram".into())));
        }
        let authority = match owned_recovery::validate_open_copy(target, Surface::Diagram, request)
        {
            Ok(value) => value,
            Err(error) => return done(Err(Failure(error))),
        };
        let Some((ticket, admission)) = self.begin_recovery(view, target, authority, done) else {
            return;
        };
        let directory = self.user_data_dir();
        let request = request.clone();
        let engine = self.0.engine.clone();
        let shared = self.0.recovery_state.clone();
        let core = self.0.services.core.clone();
        let instance = self.0.id;
        self.0.services.workers.spawn(Box::new(move || {
            let result =
                super::recovery_prepare::untitled(engine, shared, directory, request, admission);
            core.post(Box::new(move || {
                if let Some(views) = lookup(instance) {
                    views.finish_recovery(view, ticket, result);
                }
            }));
        }));
    }

    fn recovery_receipt(&self, view: ViewId) -> Result<Option<RecoverySeedReceipt>, IpcError> {
        self.recovery_book().receipt(
            view,
            "The diagram recovery input is still preparing",
            Some("The diagram recovery input is already being applied"),
            "The diagram recovery seed is not committed",
        )
    }

    pub(super) fn recovery_pending_path(
        &self,
        cx: &CallContext,
    ) -> Result<Option<IpcValue>, IpcError> {
        let Some(receipt) = self.recovery_receipt(cx.sender.view)? else {
            return Ok(None);
        };
        let receiver = owner(cx)?;
        let book = self.recovery_book();
        let mut answer = None;
        owned_recovery::effects(&self.0.services)
            .map_err(thrown)?
            .with_recovery_open_effect(&receipt, &receiver, &cx.cancel, &mut || {
                answer = Some(
                    book.with_seed(cx.sender.view, |seed| {
                        seed.target
                            .same_binding(receipt.target())
                            .then(|| match &seed.prepared {
                                Prepared::File { path, .. } => string(path.clone()),
                                Prepared::Untitled { .. } => IpcValue::Null,
                            })
                    })
                    .flatten()
                    .ok_or("The diagram recovery seed was released")?,
                );
                Ok(())
            })
            .map_err(thrown)?;
        Ok(answer)
    }

    pub(super) fn take_recovery_input(
        &self,
        cx: &CallContext,
        path: Option<&str>,
    ) -> Result<Option<IpcValue>, IpcError> {
        let view = cx.sender.view;
        let Some(receipt) = self.recovery_receipt(view)? else {
            return Ok(None);
        };
        let receiver = owner(cx)?;
        let document = RendererGeneration::new();
        let token = jscompat::random_uuid();
        let mut loss = Some(owned_recovery::watch_document_loss(
            &document,
            &receipt,
            "The recovered diagram was replaced",
        ));
        let mut previous = None;
        let mut cancelled = None;
        let mut answer = None;
        let effect_host = owned_recovery::effects(&self.0.services).map_err(thrown)?;
        let book = self.recovery_book();
        let mut admitted = false;
        let consumed =
            effect_host.with_recovery_open_effect(&receipt, &receiver, &cx.cancel, &mut || {
                admitted = true;
                let check: Option<String> = book
                    .with_seed(view, |seed| -> Result<Option<String>, String> {
                        if !seed.target.same_binding(receipt.target()) {
                            return Err("The diagram recovery seed was released".into());
                        }
                        match (&seed.prepared, path) {
                            (Prepared::File { path: selected, .. }, Some(path))
                                if selected == path => {}
                            (Prepared::Untitled { .. }, None) => {}
                            _ => return Err("The diagram recovery input does not match".into()),
                        }
                        Ok(match &seed.prepared {
                            Prepared::File {
                                owned: Some((copy, _)),
                                ..
                            } => Some(copy.clone()),
                            Prepared::Untitled { copy_path, .. } => Some(copy_path.clone()),
                            _ => None,
                        })
                    })
                    .ok_or("The diagram recovery seed was released")??;
                self.with_state(|state| {
                    if check.as_ref().is_some_and(|copy| {
                        state.recovery.iter().any(|(other, recovery)| {
                            *other != view && !recovery.crashed && recovery.owned.contains_key(copy)
                        })
                    }) {
                        return Err(
                            "The diagram recovery copy is already owned by another view".into()
                        );
                    }
                    let entry = state
                        .views
                        .get_mut(&view)
                        .ok_or("The diagram view was released")?;
                    let seed = book
                        .take_seed(view)
                        .ok_or("The diagram recovery seed was released")?;
                    let mut losses = seed.losses;
                    losses.push(
                        loss.take()
                            .ok_or("The diagram document lifetime was consumed")?,
                    );
                    previous = entry.document.replace(document.clone());
                    entry.first_save_running = false;
                    cancelled = Some(std::mem::take(&mut entry.first_save_queue));
                    let can_succeed = match &seed.prepared {
                        Prepared::File { response, .. } => matches!(
                            crate::value::field(response, "status"),
                            IpcValue::String(status) if status == "ok" || status == "import"
                        ),
                        Prepared::Untitled { .. } => true,
                    };
                    book.set_applying(
                        view,
                        RecoveryApplying {
                            receipt: receipt.clone(),
                            token: token.clone(),
                            document: document.clone(),
                            meta: can_succeed,
                            _losses: losses,
                        },
                    );
                    let result = match seed.prepared {
                        Prepared::File {
                            path,
                            mut response,
                            save_path,
                            clean,
                            disk,
                            owned,
                            restored_untitled,
                            imported,
                            blocked,
                        } => {
                            entry.unopened = if can_succeed {
                                None
                            } else {
                                Some(Unopened::Failed)
                            };
                            entry.save_path = save_path.then(|| path.clone());
                            entry.clean_path = clean.then(|| path.clone());
                            entry.advance_save_revision();
                            entry.import = imported.map(|title| Import {
                                path: path.clone(),
                                title,
                            });
                            if let Some(disk) = disk {
                                entry.disk_states.insert(path.clone(), disk);
                            }
                            let recovery = state.recovery_of(view);
                            recovery.blocked = blocked;
                            if let Some((copy, identity)) = owned {
                                recovery.owned.insert(copy, identity.clone());
                                if restored_untitled {
                                    recovery.untitled_copy = Some(identity);
                                    recovery.save_as_default = Some(path);
                                }
                            }
                            if let IpcValue::Object(fields) = &mut response {
                                fields.push(("recoveryToken".into(), string(token.clone())));
                            }
                            response
                        }
                        Prepared::Untitled {
                            xml,
                            request,
                            copy_path,
                        } => {
                            let recovery = state.recovery_of(view);
                            recovery.untitled_copy = Some(request.copy.clone());
                            recovery.owned.insert(copy_path, request.copy);
                            recovery.title = Some(request.title);
                            recovery.save_as_default =
                                request.save_as_default_path.filter(|path| !path.is_empty());
                            obj([
                                ("xml", string(xml)),
                                ("recoveryToken", string(token.clone())),
                            ])
                        }
                    };
                    answer = Some(result);
                    Ok(())
                })
            });
        if let Err(error) = consumed {
            if admitted {
                owned_recovery::settle_or_fail_receipt(
                    &effect_host,
                    &receipt,
                    None,
                    &receiver,
                    &cx.cancel,
                    &error,
                );
            }
            return Err(thrown(error));
        }
        if let Some(previous) = previous {
            previous.revoke();
        }
        if let Some(cancelled) = cancelled {
            for (_, _, reply) in cancelled {
                reply.reply(Err(thrown("The diagram document was replaced")));
            }
        }
        Ok(answer)
    }

    pub(super) fn recovery_initialized(
        &self,
        cx: &CallContext,
        args: Args,
    ) -> Result<IpcValue, IpcError> {
        let (token, ok, message) = owned_recovery::parse_initialized_args(
            &args,
            "The diagram recovery token is required",
            "The diagram could not be initialized",
        )?;
        if super::saved_load::acknowledge(self, cx, token, ok, &message)? {
            return Ok(IpcValue::Null);
        }
        let receiver = owner(cx)?;
        let book = self.recovery_book();
        let (receipt, document) = book
            .with_applying(cx.sender.view, |pending| {
                if pending.token != token || (ok && !pending.meta) {
                    return None;
                }
                let matches_doc = self.with_state(|state| {
                    state
                        .views
                        .get(&cx.sender.view)
                        .and_then(|e| e.document.as_ref())
                        .is_some_and(|current| current.same_generation(&pending.document))
                });
                matches_doc.then(|| (pending.receipt.clone(), pending.document.clone()))
            })
            .flatten()
            .ok_or_else(|| thrown("The diagram recovery acknowledgement does not match"))?;
        owned_recovery::settle_recovery_initialized(
            &self.0.services,
            &receipt,
            None,
            receiver,
            document,
            &cx.cancel,
            ok,
            message,
        )?;
        book.clear_applying_if(cx.sender.view, token);
        Ok(IpcValue::Null)
    }

    /// Finish the recovery work detached from an exact retired actor.
    pub(super) fn finish_detached_recovery_open(&self, detached: owned_recovery::DetachedRecovery) {
        owned_recovery::finish_cancel(detached, POLICY);
    }

    pub(super) fn cancel_recovery_open(&self, view: ViewId) {
        self.recovery_book().cancel(view, POLICY);
    }
}
