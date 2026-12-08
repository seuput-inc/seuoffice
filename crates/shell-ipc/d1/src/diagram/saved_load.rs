//! Diagram saved-document load barrier over [`crate::saved_actor`].

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use shell_contract::editors::{PreparedSavedDocument, SavedDocumentLoadOutcome, Then};
use shell_contract::ipc::{CallContext, NativeSavedDocument, NativeSavedTarget, Responder};
use shell_contract::runtime::{CancelSubscription, CancelToken, RendererGeneration};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use super::DiagramViews;
use crate::saved_actor::{self, Phase, SavedActor};
use crate::value::{Args, string, thrown};

pub(super) struct SavedLoad {
    pub target: NativeSavedTarget,
    pub document: Option<NativeSavedDocument>,
    pub response: Option<IpcValue>,
    pub waiting: Option<(CallContext, Responder)>,
    pub pending_path: Option<(CallContext, Responder)>,
    pub done: Option<Then<SavedDocumentLoadOutcome>>,
    pub token: String,
    pub delivered: bool,
    pub failure: Option<String>,
    pub controls: Vec<CancelToken>,
    pub subscriptions: Vec<CancelSubscription>,
}

struct DiagramSavedActor {
    views: DiagramViews,
    identity: Rc<()>,
}

impl DiagramSavedActor {
    fn drain_closed(&self, target: &NativeSavedTarget, phase: &Cell<Phase>, then: Then<()>) {
        phase.set(Phase::Draining);
        let detached = self.views.with_state(|state| {
            let entry = state
                .views
                .get_mut(&target.view())
                .ok_or_else(|| thrown("The saved diagram actor disappeared"))?;
            if !entry
                .saved_actor_identity
                .as_ref()
                .is_some_and(|id| Rc::ptr_eq(id, &self.identity))
            {
                return Err(thrown("The saved diagram actor was replaced"));
            }
            Ok((
                entry.saved_load.take(),
                entry.document.take(),
                std::mem::take(&mut entry.owned_saves),
                std::mem::take(&mut entry.first_save_queue),
                std::mem::take(&mut entry.owned_closes),
                std::mem::take(&mut entry.owned_publications),
                std::mem::take(&mut entry.owned_renames),
                entry.copy_now.take(),
                entry.close_save.take(),
                entry.save.take(),
            ))
        });
        let (slot, document, saves, queue, closes, publications, renames, copy, close_save, save) =
            match detached {
                Ok(detached) => detached,
                Err(error) => {
                    phase.set(Phase::Closed);
                    return then(Err(error));
                }
            };
        if let Some(mut slot) = slot {
            fail_slot(&mut slot, "The diagram view was closed");
        }
        if let Some(document) = document {
            document.revoke();
        }
        for (_, pending) in saves {
            pending.cancel_and_finish();
        }
        for (_, _, reply) in queue {
            reply.reply(Err(thrown("The diagram view was closed")));
        }
        for (_, pending) in closes {
            pending.cancel_and_finish();
        }
        for (_, pending) in publications {
            pending.cancel_and_finish();
        }
        for (_, done) in renames {
            done(Err(thrown("The diagram view was closed")));
        }
        if let Some(copy) = copy {
            (copy.finish)(Err(main_core::shell::renderer_disposal::Failure(
                "The diagram view was closed".into(),
            )));
        }
        if let Some(waiter) = close_save {
            (waiter.resume)(super::state::WaitEnd::Answer(false));
        }
        if let Some(waiter) = save {
            (waiter.resume)(super::state::WaitEnd::Answer(false));
        }
        phase.set(Phase::Closed);
        then(Err(thrown("The saved diagram cleanup has not settled")));
    }
}

impl SavedActor for DiagramSavedActor {
    type Staged = super::state::ViewState;

    fn validate_and_commit(
        &self,
        staged: &mut Option<Self::Staged>,
        target: &NativeSavedTarget,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        if staged
            .as_ref()
            .and_then(|entry| entry.saved_load.as_ref())
            .is_some_and(|slot| slot.controls.iter().any(CancelToken::is_cancelled))
        {
            return Err(thrown("The saved diagram authority was released"));
        }
        self.views.with_state(|state| {
            if state.views.contains_key(&target.view()) {
                return Err(thrown("The reserved diagram view already has an actor"));
            }
            if state.views.capacity() == state.views.len() {
                return Err(thrown("The reserved diagram actor capacity was consumed"));
            }
            let entry = staged
                .take()
                .ok_or_else(|| thrown("The saved diagram actor was consumed"))?;
            if let Err(error) = next() {
                *staged = Some(entry);
                return Err(error);
            }
            state.views.insert(target.view(), entry);
            Ok(())
        })
    }

    fn on_retire_closed(
        &self,
        target: &NativeSavedTarget,
        _first_close: bool,
        phase: &Cell<Phase>,
        then: Then<()>,
    ) {
        self.drain_closed(target, phase, then);
    }

    fn on_retire_superseded(
        &self,
        target: &NativeSavedTarget,
        phase: &Cell<Phase>,
        then: Then<()>,
    ) {
        let still_current = self.views.with_state(|state| {
            state
                .views
                .get(&target.view())
                .and_then(|entry| entry.saved_actor_identity.as_ref())
                .is_some_and(|id| Rc::ptr_eq(id, &self.identity))
        });
        if still_current {
            return then(Err(thrown("The saved diagram actor was not superseded")));
        }
        phase.set(Phase::Superseded);
        then(Ok(()));
    }

    fn on_rollback_closed(&self, target: &NativeSavedTarget, phase: &Cell<Phase>, then: Then<()>) {
        self.drain_closed(target, phase, then);
    }
}

fn fail_slot(slot: &mut SavedLoad, message: &str) {
    if let Some((_, reply)) = slot.pending_path.take() {
        reply.reply(Err(thrown(message)));
    }
    if let Some((_, reply)) = slot.waiting.take() {
        reply.reply(Err(thrown(message)));
    }
    if let Some(done) = slot.done.take() {
        done(Err(thrown(message)));
    }
}

pub(super) fn prepare(
    views: DiagramViews,
    target: NativeSavedTarget,
) -> Result<Box<dyn PreparedSavedDocument>, IpcError> {
    if target.surface() != Surface::Diagram {
        return Err(thrown("The saved target is not a diagram"));
    }
    let path = target
        .path()
        .path()
        .to_str()
        .ok_or_else(|| thrown("The diagram path is not valid Unicode"))?;
    if path.is_empty() {
        return Err(thrown("The diagram path is empty"));
    }
    views.with_state(|state| {
        if state.views.contains_key(&target.view()) {
            return Err(thrown("The reserved diagram view already has an actor"));
        }
        state
            .views
            .try_reserve(1)
            .map_err(|error| thrown(error.to_string()))
    })?;
    let controls = saved_actor::target_controls(&target, true)?;
    let loss_target = target.clone();
    let instance = views.0.id;
    let subscriptions = saved_actor::watch_controls(&views.0.services, &controls, move || {
        if let Some(views) = super::lookup(instance) {
            fail(
                &views,
                &loss_target,
                "The saved diagram authority was released".into(),
            );
        }
    })?;
    let identity = Rc::new(());
    let staged = super::state::ViewState {
        tracked: true,
        save_revision: Some(0),
        saved_load: Some(SavedLoad {
            target: target.clone(),
            document: None,
            response: None,
            waiting: None,
            pending_path: None,
            done: None,
            token: jscompat::random_uuid(),
            delivered: false,
            failure: None,
            controls,
            subscriptions,
        }),
        saved_actor_identity: Some(identity.clone()),
        ..Default::default()
    };
    Ok(saved_actor::prepared(
        DiagramSavedActor { views, identity },
        target,
        staged,
    ))
}

pub(super) fn load(
    views: &DiagramViews,
    document: NativeSavedDocument,
    then: Then<SavedDocumentLoadOutcome>,
) {
    let target = document.target().clone();
    let view = target.view();
    let host = match saved_actor::effects(&views.0.services) {
        Ok(host) => host,
        Err(error) => return then(Err(thrown(error))),
    };
    let Some(owner_loss) = document.owner().loss_token() else {
        return then(Err(thrown("The saved diagram frame is unavailable")));
    };
    let loss_target = target.clone();
    let core = views.0.services.core.clone();
    let instance = views.0.id;
    let mut owner_subscription = Some(owner_loss.on_cancel(move || {
        core.post(Box::new(move || {
            if let Some(views) = super::lookup(instance) {
                fail(
                    &views,
                    &loss_target,
                    "The saved diagram frame was released".into(),
                );
            }
        }))
    }));
    let mut completion = Some(then);
    let gate = host.with_native_saved_document_input(
        &document,
        &[],
        target.cancel(),
        target.pending(),
        &[],
        &mut |_| {
            views.with_state(|state| {
                let slot = state
                    .views
                    .get_mut(&view)
                    .and_then(|entry| entry.saved_load.as_mut())
                    .ok_or("The saved diagram barrier is unavailable")?;
                if !slot.target.same_target(&target)
                    || slot.document.is_some()
                    || slot.failure.is_some()
                {
                    return Err("The saved diagram barrier was replaced".into());
                }
                slot.subscriptions.push(
                    owner_subscription
                        .take()
                        .ok_or("The saved diagram owner lifetime was consumed")?,
                );
                slot.document = Some(document.clone());
                slot.done = completion.take();
                Ok(())
            })
        },
    );
    if let Err(error) = gate {
        if let Some(done) = completion {
            done(Err(thrown(error)));
        } else {
            fail(views, &target, error);
        }
        return;
    }
    if let Some(done) = completion {
        done(Err(thrown("The saved diagram load was not admitted")));
        return;
    }
    let Some(name) = target
        .path()
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
    else {
        return fail(
            views,
            &target,
            "The saved diagram name is not valid Unicode".into(),
        );
    };
    let engine = views.0.engine.clone();
    let core = views.0.services.core.clone();
    let instance = views.0.id;
    views.0.services.workers.spawn(Box::new(move || {
        let result = engine
            .open_diagram(&name, target.input().bytes())
            .and_then(|result| result.map_err(|failure| failure.message));
        core.post(Box::new(move || {
            if let Some(views) = super::lookup(instance) {
                finish(&views, &document, result);
            }
        }));
    }));
    flush(views, view);
}

fn finish(
    views: &DiagramViews,
    document: &NativeSavedDocument,
    parsed: Result<super::DiagramFile, String>,
) {
    let target = document.target();
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(error) => return fail(views, target, error),
    };
    let Some(path) = target.path().path().to_str().map(str::to_owned) else {
        return fail(
            views,
            target,
            "The saved diagram path is not valid Unicode".into(),
        );
    };
    let Some((token, previous)) = views.with_state(|state| {
        let entry = state.views.get(&target.view())?;
        let slot = entry
            .saved_load
            .as_ref()
            .filter(|slot| slot.target.same_target(target))?;
        Some((slot.token.clone(), entry.document.clone()))
    }) else {
        return;
    };
    let mut value = super::recovery_open::file_response(parsed, None);
    if let IpcValue::Object(fields) = &mut value {
        fields.push(("recoveryToken".into(), string(token)));
    }
    let mut response = Some(value);
    let mut path_slot = Some(path);
    let mut new_document = Some(RendererGeneration::new());
    let mut actual = document.owner().clone();
    if let Some(previous) = &previous {
        actual.context = actual.context.with_document_lease(previous.clone());
    }
    let mut queued = None;
    let host = match saved_actor::effects(&views.0.services) {
        Ok(host) => host,
        Err(error) => return fail(views, target, error),
    };
    let result = host.with_native_saved_document_transition(
        document,
        &actual,
        target.cancel(),
        &[],
        target.cancel(),
        target.pending(),
        &[],
        &mut |_, retirement| {
            views.with_state(|state| {
                let entry = state
                    .views
                    .get_mut(&target.view())
                    .ok_or("The diagram view was released")?;
                let slot = entry
                    .saved_load
                    .as_mut()
                    .filter(|slot| slot.target.same_target(target))
                    .ok_or("The saved diagram barrier was replaced")?;
                let value = response
                    .take()
                    .ok_or("The saved diagram response was consumed")?;
                let successor = new_document
                    .take()
                    .ok_or("The saved diagram successor was consumed")?;
                let path = path_slot
                    .take()
                    .ok_or("The saved diagram path was consumed")?;
                match (&entry.document, &previous) {
                    (None, None) => {}
                    (Some(current), Some(previous)) if current.same_generation(previous) => {
                        retirement.retire(previous)?
                    }
                    _ => return Err("The staged diagram document was replaced".into()),
                }
                slot.response = Some(value);
                entry.tracked = true;
                entry.document = Some(successor);
                entry.first_save_running = false;
                queued = Some(std::mem::take(&mut entry.first_save_queue));
                entry.open_path = Some(path.clone());
                entry.allowed = Some(HashSet::from([path.clone()]));
                entry.unopened = None;
                entry.save_path = Some(path.clone());
                entry.clean_path = Some(path);
                entry.advance_save_revision();
                Ok(())
            })
        },
    );
    let Some(queued) = queued else {
        return fail(
            views,
            target,
            result
                .err()
                .unwrap_or_else(|| "The saved diagram publication was not admitted".into()),
        );
    };
    for (_, _, reply) in queued {
        reply.reply(Err(thrown("The diagram document was replaced")));
    }
    flush(views, target.view());
}

fn fail(views: &DiagramViews, target: &NativeSavedTarget, error: String) {
    let (pending, waiting, done) = views.with_state(|state| {
        let Some(slot) = state
            .views
            .get_mut(&target.view())
            .and_then(|entry| entry.saved_load.as_mut())
            .filter(|slot| slot.target.same_target(target))
        else {
            return (None, None, None);
        };
        slot.failure = Some(error.clone());
        (
            slot.pending_path.take(),
            slot.waiting.take(),
            slot.done.take(),
        )
    });
    if let Some((_, reply)) = pending {
        reply.reply(Err(thrown(error.clone())));
    }
    if let Some((_, reply)) = waiting {
        reply.reply(Err(thrown(error.clone())));
    }
    if let Some(done) = done {
        done(Err(thrown(error)));
    }
}

fn flush(views: &DiagramViews, view: ViewId) {
    let document = views.with_state(|state| {
        state
            .views
            .get(&view)
            .and_then(|entry| entry.saved_load.as_ref())
            .and_then(|slot| slot.document.clone())
    });
    let Some(document) = document else {
        return;
    };
    let target = document.target();
    for is_path in [true, false] {
        let cx = views.with_state(|state| {
            let slot = state.views.get(&view)?.saved_load.as_ref()?;
            if !slot.target.same_target(target) {
                return None;
            }
            if is_path {
                slot.pending_path.as_ref().map(|(cx, _)| cx.clone())
            } else if slot.response.is_some() {
                slot.waiting.as_ref().map(|(cx, _)| cx.clone())
            } else {
                None
            }
        });
        let Some(cx) = cx else {
            continue;
        };
        let mut path_value = is_path
            .then(|| target.path().path().to_str().map(string))
            .flatten();
        let mut delivered = None;
        let result =
            saved_actor::with_same_origin(&views.0.services, &document, &cx, &[], &mut || {
                views.with_state(|state| {
                    let slot = state
                        .views
                        .get_mut(&view)
                        .and_then(|entry| entry.saved_load.as_mut())
                        .filter(|slot| slot.target.same_target(target))
                        .ok_or("The saved diagram barrier was replaced")?;
                    if is_path {
                        let value = path_value
                            .take()
                            .ok_or("The saved diagram path is not valid Unicode")?;
                        let (_, reply) = slot
                            .pending_path
                            .take()
                            .ok_or("The saved diagram path request was released")?;
                        delivered = Some((reply, value));
                    } else {
                        let (_, reply) = slot
                            .waiting
                            .take()
                            .ok_or("The saved diagram request was released")?;
                        let response = slot
                            .response
                            .take()
                            .ok_or("The saved diagram response was released")?;
                        slot.delivered = true;
                        delivered = Some((reply, response));
                    }
                    Ok(())
                })
            });
        if let Some((reply, response)) = delivered {
            reply.reply(Ok(response));
        } else {
            let error = result
                .err()
                .unwrap_or_else(|| "The saved diagram response was not admitted".into());
            let reply = views.with_state(|state| {
                let slot = state
                    .views
                    .get_mut(&view)?
                    .saved_load
                    .as_mut()
                    .filter(|slot| slot.target.same_target(target))?;
                if is_path {
                    slot.pending_path.take()
                } else {
                    slot.waiting.take()
                }
            });
            if let Some((_, reply)) = reply {
                reply.reply(Err(thrown(error)));
            }
        }
    }
}

fn enqueue_request(
    views: &DiagramViews,
    cx: &CallContext,
    reply: Responder,
    requested_path: Option<Option<String>>,
    fallback: impl FnOnce(Responder),
) {
    let present = views.with_state(|state| {
        state
            .views
            .get(&cx.sender.view)
            .is_some_and(|entry| entry.saved_load.is_some())
    });
    if !present {
        return fallback(reply);
    }
    let mut reply = Some(reply);
    let result = views.with_state(|state| {
        let slot = state
            .views
            .get_mut(&cx.sender.view)
            .and_then(|entry| entry.saved_load.as_mut())
            .ok_or("The saved diagram barrier was released")?;
        if let Some(error) = &slot.failure {
            return Err(error.clone());
        }
        match requested_path {
            None => {
                if slot.pending_path.is_some() {
                    return Err("A saved diagram path request is already pending".into());
                }
                slot.pending_path = Some((
                    cx.clone(),
                    reply.take().ok_or("The saved diagram reply was consumed")?,
                ));
            }
            Some(requested) => {
                if requested.as_deref() != slot.target.path().path().to_str() {
                    return Err("The saved diagram path does not match".into());
                }
                if slot.waiting.is_some() || slot.delivered {
                    return Err("The saved diagram input was already requested".into());
                }
                slot.waiting = Some((
                    cx.clone(),
                    reply.take().ok_or("The saved diagram reply was consumed")?,
                ));
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        if let Some(reply) = reply {
            reply.reply(Err(thrown(error)));
        }
        return;
    }
    flush(views, cx.sender.view);
}

pub(super) fn consume_pending(
    views: &DiagramViews,
    cx: &CallContext,
    args: Args,
    reply: Responder,
) {
    enqueue_request(views, cx, reply, None, |r| {
        r.reply(views.consume_pending(cx, args))
    });
}

pub(super) fn open_file(views: &DiagramViews, cx: &CallContext, args: Args, reply: Responder) {
    let requested = args.str(0).map(str::to_owned);
    enqueue_request(views, cx, reply, Some(requested), |r| {
        r.reply(views.open_file(cx, args))
    });
}

pub(super) fn acknowledge(
    views: &DiagramViews,
    cx: &CallContext,
    token: &str,
    ok: bool,
    error: &str,
) -> Result<bool, IpcError> {
    let document = views.with_state(|state| {
        state
            .views
            .get(&cx.sender.view)
            .and_then(|entry| entry.saved_load.as_ref())
            .filter(|slot| slot.token == token)
            .and_then(|slot| slot.document.clone())
    });
    let Some(document) = document else {
        return Ok(false);
    };
    let target = document.target();
    let mut completed = None;
    let result = saved_actor::with_same_origin(&views.0.services, &document, cx, &[], &mut || {
        views.with_state(|state| {
            let entry = state
                .views
                .get_mut(&cx.sender.view)
                .ok_or("The diagram view was released")?;
            let slot = entry
                .saved_load
                .as_ref()
                .filter(|slot| {
                    slot.target.same_target(target) && slot.token == token && slot.delivered
                })
                .ok_or("The saved diagram acknowledgement does not match")?;
            if slot.failure.is_some() {
                return Err("The saved diagram load already failed".into());
            }
            completed = entry.saved_load.take();
            Ok(())
        })
    });
    let Some(mut slot) = completed else {
        return Err(thrown(result.err().unwrap_or_else(|| {
            "The saved diagram acknowledgement was not admitted".into()
        })));
    };
    if let Some(done) = slot.done.take() {
        done(if ok {
            Ok(SavedDocumentLoadOutcome::Applied)
        } else {
            Err(thrown(error))
        });
    }
    Ok(true)
}

pub(super) fn cancel(views: &DiagramViews, view: ViewId) {
    let target = views.with_state(|state| {
        state
            .views
            .get(&view)
            .and_then(|entry| entry.saved_load.as_ref())
            .map(|slot| slot.target.clone())
    });
    if let Some(target) = target {
        fail(views, &target, "The diagram view was closed".into());
    }
}
