//! Slides saved-document load barrier over [`crate::saved_actor`].

use std::cell::Cell;
use std::sync::Arc;

use shell_contract::editors::{PreparedSavedDocument, SavedDocumentLoadOutcome, Then};
use shell_contract::ipc::{
    CallContext, NativeRequestOwner, NativeSavedDocument, NativeSavedTarget, Responder,
};
use shell_contract::runtime::{CancelSubscription, RendererGeneration};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use super::state::App;
use crate::saved_actor::{self, Phase, SavedActor};
use crate::value::thrown;

pub(super) struct SavedLoad {
    pub target: NativeSavedTarget,
    pub identity: Arc<()>,
    pub initial_document: RendererGeneration,
    pub document: Option<NativeSavedDocument>,
    pub waiter: Option<(CallContext, f64, Responder)>,
    pub done: Option<Then<SavedDocumentLoadOutcome>>,
    pub started: bool,
    pub applying: Option<Applying>,
    pub _losses: Vec<CancelSubscription>,
}

pub(super) struct Applying {
    token: String,
    session: u64,
    document: RendererGeneration,
    owner: NativeRequestOwner,
    _loss: CancelSubscription,
}

struct SlidesSavedActor {
    app: App,
    identity: Arc<()>,
}

impl SavedActor for SlidesSavedActor {
    type Staged = SavedLoad;

    fn validate_and_commit(
        &self,
        staged: &mut Option<Self::Staged>,
        target: &NativeSavedTarget,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let mut state = self.app.state.borrow_mut();
        if state.saved_loads.contains_key(&target.view()) {
            return Err(thrown(
                "A saved presentation is already pending for this view",
            ));
        }
        let pending = staged
            .take()
            .ok_or_else(|| thrown("The saved presentation barrier was already committed"))?;
        if let Err(error) = next() {
            *staged = Some(pending);
            return Err(error);
        }
        state.saved_loads.insert(target.view(), pending);
        Ok(())
    }

    fn on_drop_uncommitted(&self, staged: Self::Staged) {
        staged.initial_document.revoke();
    }

    fn on_retire_closed(
        &self,
        target: &NativeSavedTarget,
        first_close: bool,
        phase: &Cell<Phase>,
        then: Then<()>,
    ) {
        fail(
            &self.app,
            target.view(),
            &self.identity,
            "The presentation view was closed",
        );
        phase.set(Phase::Closed);
        if first_close {
            release_closed_actor(&self.app, target.view());
        }
        then(Ok(()));
    }

    fn on_retire_superseded(
        &self,
        target: &NativeSavedTarget,
        phase: &Cell<Phase>,
        then: Then<()>,
    ) {
        fail(
            &self.app,
            target.view(),
            &self.identity,
            "The saved presentation browser was replaced",
        );
        phase.set(Phase::Superseded);
        then(Ok(()));
    }
}

/// Releases what an exactly closed native actor left behind: its owner entry, its
/// attached session and its queued seed. The drops run after the state borrow ends.
pub(super) fn release_closed_actor(app: &App, view: ViewId) {
    let released = {
        let mut state = app.state.borrow_mut();
        state.native_actor_owners.remove(&view);
        if state.active_view == Some(view) {
            state.active_view = None;
        }
        state.pending_by_view.remove(&view);
        let binding = state.detach_view_retiring(view);
        let seed = state.owned_seeds.detach_unreferenced(view);
        (binding, seed)
    };
    drop(released);
}

pub(super) fn prepare(
    app: &App,
    target: NativeSavedTarget,
) -> Result<Box<dyn PreparedSavedDocument>, IpcError> {
    if target.surface() != Surface::Slides {
        return Err(thrown("The saved document is not a presentation"));
    }
    app.state
        .borrow_mut()
        .saved_loads
        .try_reserve(1)
        .map_err(|_| thrown("The presentation barrier could not be allocated"))?;
    let view = target.view();
    let identity = Arc::new(());
    let controls = saved_actor::target_controls(&target, false)?;
    let registry = app.registry_index;
    let loss_id = identity.clone();
    let losses = saved_actor::watch_controls(&app.services, &controls, move || {
        super::with_app(registry, |app| {
            fail_before_publication(app, view, &loss_id, "The saved presentation was released")
        });
    })?;
    Ok(saved_actor::prepared(
        SlidesSavedActor {
            app: app.clone(),
            identity: identity.clone(),
        },
        target.clone(),
        SavedLoad {
            target,
            identity,
            initial_document: RendererGeneration::new(),
            document: None,
            waiter: None,
            done: None,
            started: false,
            applying: None,
            _losses: losses,
        },
    ))
}

pub(super) fn fail(app: &App, view: ViewId, identity: &Arc<()>, message: &str) {
    let slot = {
        let mut state = app.state.borrow_mut();
        if !state
            .saved_loads
            .get(&view)
            .is_some_and(|slot| Arc::ptr_eq(&slot.identity, identity))
        {
            return;
        }
        state.saved_loads.remove(&view)
    };
    if let Some(slot) = slot {
        finish_detached(slot, message);
    }
}

pub(super) fn finish_detached(mut slot: SavedLoad, message: &str) {
    if slot.applying.is_none() {
        slot.initial_document.revoke();
    }
    if let Some((_, _, waiter)) = slot.waiter.take() {
        waiter.reply(Err(thrown(message)));
    }
    if let Some(done) = slot.done.take() {
        done(Err(thrown(message)));
    }
}

fn fail_before_publication(app: &App, view: ViewId, identity: &Arc<()>, message: &str) {
    let pending = app
        .state
        .borrow()
        .saved_loads
        .get(&view)
        .is_some_and(|slot| Arc::ptr_eq(&slot.identity, identity) && slot.applying.is_none());
    if pending {
        fail(app, view, identity, message);
    }
}

pub(super) fn abandon(app: &App, view: ViewId) {
    let identity = app
        .state
        .borrow()
        .saved_loads
        .get(&view)
        .map(|slot| slot.identity.clone());
    if let Some(identity) = identity {
        fail(app, view, &identity, "The presentation view was closed");
    }
}

pub(super) fn load(app: &App, document: NativeSavedDocument, done: Then<SavedDocumentLoadOutcome>) {
    let view = document.target().view();
    let (identity, occupied) = {
        let state = app.state.borrow();
        match state
            .saved_loads
            .get(&view)
            .filter(|slot| slot.target.same_target(document.target()))
        {
            Some(slot) => (
                Some(slot.identity.clone()),
                slot.document.is_some() || slot.done.is_some(),
            ),
            None => (None, false),
        }
    };
    if occupied {
        return done(Err(thrown("The saved presentation is already loading")));
    }
    let fail_early = |msg: String, done: Then<SavedDocumentLoadOutcome>| {
        if let Some(id) = &identity {
            fail(app, view, id, &msg);
        }
        done(Err(thrown(msg)));
    };
    let effects = match saved_actor::effects(&app.services) {
        Ok(effects) => effects,
        Err(error) => return fail_early(error, done),
    };
    let target = document.target();
    let extra = target.additional().iter().collect::<Vec<_>>();
    let mut queued = false;
    let result = effects.with_native_saved_document_input(
        &document,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| {
            let mut state = app.state.borrow_mut();
            let slot = state
                .saved_loads
                .get_mut(&view)
                .ok_or("The saved presentation barrier is unavailable")?;
            if !slot.target.same_target(target)
                || !document
                    .owner()
                    .context
                    .document_lease()
                    .is_some_and(|lease| lease.same_generation(&slot.initial_document))
                || slot.document.is_some()
                || slot.done.is_some()
            {
                return Err("The saved presentation barrier belongs to another load".into());
            }
            slot.document = Some(document.clone());
            queued = true;
            Ok(())
        },
    );
    if let Err(error) = result {
        return fail_early(error, done);
    }
    if !queued {
        return fail_early("The saved presentation was not admitted".into(), done);
    }
    let mut done = Some(done);
    let installed = {
        let mut state = app.state.borrow_mut();
        if let Some(slot) = state
            .saved_loads
            .get_mut(&view)
            .filter(|slot| slot.target.same_target(target))
        {
            slot.done = done.take();
            true
        } else {
            false
        }
    };
    if !installed {
        if let Some(done) = done {
            done(Err(thrown("The saved presentation barrier was released")));
        }
        return;
    }
    start_if_ready(app, view);
}

pub(super) fn consume(app: &App, cx: &CallContext, fit: f64, responder: Responder) {
    let view = cx.sender.view;
    let Some((target, identity)) = app
        .state
        .borrow()
        .saved_loads
        .get(&view)
        .map(|slot| (slot.target.clone(), slot.identity.clone()))
    else {
        return responder.reply(Err(thrown("The saved presentation barrier was released")));
    };
    if cx.sender.surface != Surface::Slides
        || !cx
            .native
            .as_ref()
            .and_then(|native| native.renderer())
            .is_some_and(|renderer| renderer.same_generation(target.created()))
    {
        return responder.reply(Err(thrown(
            "The saved presentation request belongs to another renderer",
        )));
    }
    let effects = match saved_actor::effects(&app.services) {
        Ok(effects) => effects,
        Err(error) => return responder.reply(Err(thrown(error))),
    };
    let mut extra = target.additional().iter().collect::<Vec<_>>();
    extra.push(&cx.cancel);
    let core = app.services.core.clone();
    let registry = app.registry_index;
    let mut loss = Some(cx.cancel.on_cancel(move || {
        core.post(Box::new(move || {
            super::with_app(registry, |app| {
                fail_before_publication(
                    app,
                    view,
                    &identity,
                    "The saved presentation request was released",
                )
            });
        }))
    }));
    let mut responder = Some(responder);
    let result = effects.with_native_saved_target_seed(
        &target,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| {
            let mut state = app.state.borrow_mut();
            let slot = state
                .saved_loads
                .get_mut(&view)
                .filter(|slot| slot.target.same_target(&target))
                .ok_or("The saved presentation barrier was released")?;
            if slot.waiter.is_some() || slot.started {
                return Err("The saved presentation is already opening".into());
            }
            let loss = loss
                .take()
                .ok_or("The saved presentation lifetime was already consumed")?;
            let responder = responder
                .take()
                .ok_or("The saved presentation request was already consumed")?;
            slot._losses.push(loss);
            slot.waiter = Some((cx.clone(), fit, responder));
            Ok(())
        },
    );
    if let Err(error) = result {
        if let Some(responder) = responder {
            responder.reply(Err(thrown(error)));
        }
        return;
    }
    start_if_ready(app, view);
}

fn start_if_ready(app: &App, view: ViewId) {
    let (document, cx, identity) = {
        let state = app.state.borrow();
        let Some(slot) = state.saved_loads.get(&view) else {
            return;
        };
        if slot.started || slot.done.is_none() {
            return;
        }
        let (Some(document), Some((cx, _, _))) = (&slot.document, &slot.waiter) else {
            return;
        };
        (document.clone(), cx.clone(), slot.identity.clone())
    };
    let actual = match super::session::render_owner(&cx) {
        Ok(owner) => owner,
        Err(error) => return fail(app, view, &identity, &error.message),
    };
    let effects = match saved_actor::effects(&app.services) {
        Ok(effects) => effects,
        Err(error) => return fail(app, view, &identity, &error),
    };
    let target = document.target();
    let extra = target.additional().iter().collect::<Vec<_>>();
    let result = effects.with_native_saved_document_same_origin(
        &document,
        &actual,
        &cx.cancel,
        &[],
        target.cancel(),
        target.pending(),
        &extra,
        &mut |_| {
            let mut state = app.state.borrow_mut();
            let slot = state
                .saved_loads
                .get_mut(&view)
                .filter(|slot| Arc::ptr_eq(&slot.identity, &identity))
                .ok_or("The saved presentation barrier was released")?;
            if slot.started {
                return Err("The saved presentation is already opening".into());
            }
            slot.started = true;
            Ok(())
        },
    );
    if let Err(error) = result {
        return fail(app, view, &identity, &error);
    }
    let engine = app.engine.clone();
    let services = app.services.clone();
    let registry = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let encrypted = engine
            .is_encrypted_ooxml(document.target().input().bytes())
            .map_err(|error| error.0);
        super::post_to(&services, registry, move |app| match encrypted {
            Err(error) => fail(app, view, &identity, &error),
            Ok(false) => parse(app, view, identity, document, None),
            Ok(true) => {
                let title = document
                    .target()
                    .path()
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let services = app.services.clone();
                let registry = app.registry_index;
                let saved = document.clone();
                app.shell.unlock_saved_document(
                    document,
                    title,
                    Box::new(move |result| {
                        super::post_to(&services, registry, move |app| match result {
                            Ok(Some((bytes, password))) => {
                                parse(app, view, identity, saved, Some((bytes, password)))
                            }
                            Ok(None) => fail(
                                app,
                                view,
                                &identity,
                                "The presentation password request was cancelled",
                            ),
                            Err(error) => fail(app, view, &identity, &error),
                        })
                    }),
                );
            }
        });
    }));
}

fn parse(
    app: &App,
    view: ViewId,
    identity: Arc<()>,
    document: NativeSavedDocument,
    unlocked: Option<(Vec<u8>, String)>,
) {
    let engine = app.engine.clone();
    let services = app.services.clone();
    let registry = app.registry_index;
    app.services.workers.spawn(Box::new(move || {
        let input = document.target().input();
        let disk = match input.source_commit().metadata() {
            Ok(metadata) => main_core::packages::electron_utils::save_conflict::record_observation(
                &metadata,
                input.bytes(),
            ),
            Err(error) => {
                super::post_to(&services, registry, move |app| {
                    fail(app, view, &identity, &error.to_string())
                });
                return;
            }
        };
        let password = unlocked.as_ref().map(|(_, password)| password.clone());
        let bytes = unlocked
            .as_ref()
            .map_or_else(|| input.bytes(), |(bytes, _)| bytes.as_slice());
        let deck = if bytes.is_empty() {
            engine
                .create_blank_pptx()
                .and_then(|bytes| engine.open(&bytes))
        } else {
            engine.open(bytes)
        }
        .map(|deck| super::state::DeckHandle::new(deck, engine.clone()));
        super::post_to(&services, registry, move |app| match deck {
            Ok(deck) => publish(app, view, identity, document, deck, password, disk),
            Err(error) => fail(app, view, &identity, &error.0),
        });
    }));
}

fn publish(
    app: &App,
    view: ViewId,
    identity: Arc<()>,
    document: NativeSavedDocument,
    deck: super::state::DeckHandle,
    password: Option<String>,
    disk: main_core::packages::electron_utils::save_conflict::SaveDiskState,
) {
    let Some((cx, fit)) = app
        .state
        .borrow()
        .saved_loads
        .get(&view)
        .filter(|slot| Arc::ptr_eq(&slot.identity, &identity))
        .and_then(|slot| slot.waiter.as_ref().map(|(cx, fit, _)| (cx.clone(), *fit)))
    else {
        return fail(
            app,
            view,
            &identity,
            "The saved presentation renderer was released",
        );
    };
    let result = (|| -> Result<(IpcValue, super::engine::RenderOwner, u64, String), IpcError> {
        let owner = super::session::render_owner(&cx)?;
        let effects = saved_actor::effects(&app.services).map_err(thrown)?;
        let target = document.target();
        let extra = target.additional().iter().collect::<Vec<_>>();
        effects
            .with_native_saved_document_same_origin(
                &document,
                &owner,
                &cx.cancel,
                &[],
                target.cancel(),
                target.pending(),
                &extra,
                &mut |_| Ok(()),
            )
            .map_err(thrown)?;
        let authority = if app.state.borrow().has_session(view) {
            super::open_authority::OpenAuthority::capture(app, &owner, cx.cancel.clone())?
        } else {
            super::open_authority::OpenAuthority {
                source: document.owner().clone(),
                cancel: cx.cancel.clone(),
            }
        };
        let path = target.path().path().to_string_lossy().into_owned();
        let mut session = super::state::SlideSession::new(&path, deck, fit);
        session.password = password;
        session.disk_state = Some(disk);
        session.core.schedule_history_notify();
        let session_id = session.id;
        let staged =
            super::state::StagedBinding::new(app.engine.clone(), session.deck(), &authority.source)
                .map_err(|error| thrown(error.0))?;
        app.engine
            .adopt_embedded_fonts(session.deck(), &authority.source)
            .map_err(|error| thrown(error.0))?;
        let slides = app.render_all(&session, &authority.source)?;
        let mut result = app.open_result(&session, slides)?;
        let token = app.shell.random_uuid();
        let IpcValue::Object(fields) = &mut result else {
            return Err(thrown("The presentation open result is invalid"));
        };
        fields.push(("recoveryToken".into(), IpcValue::String(token.clone())));
        let owner = authority.commit_saved(app, &owner, &document, session, staged)?;
        Ok((result, owner, session_id, token))
    })();
    let (result, owner, session, token) = match result {
        Ok(result) => result,
        Err(error) => return fail(app, view, &identity, &error.message),
    };
    let Some(lease) = owner.context.document_lease().cloned() else {
        return fail(
            app,
            view,
            &identity,
            "The presentation document was released",
        );
    };
    let core = app.services.core.clone();
    let registry = app.registry_index;
    let loss_identity = identity.clone();
    let loss = lease.loss_token().on_cancel(move || {
        core.post(Box::new(move || {
            super::with_app(registry, |app| {
                fail(
                    app,
                    view,
                    &loss_identity,
                    "The presentation document was replaced",
                )
            });
        }))
    });
    let waiter = {
        let mut state = app.state.borrow_mut();
        let Some(slot) = state
            .saved_loads
            .get_mut(&view)
            .filter(|slot| Arc::ptr_eq(&slot.identity, &identity))
        else {
            return;
        };
        slot.applying = Some(Applying {
            token,
            session,
            document: lease,
            owner,
            _loss: loss,
        });
        slot._losses.clear();
        slot.waiter.take().map(|(_, _, waiter)| waiter)
    };
    if let Some(waiter) = waiter {
        waiter.reply(Ok(result));
    } else {
        fail(
            app,
            view,
            &identity,
            "The saved presentation renderer was released",
        );
    }
}

pub(super) fn initialized(
    app: &App,
    cx: &CallContext,
    args: &crate::value::Args,
) -> Option<Result<IpcValue, IpcError>> {
    let token = args.str(0)?;
    let (identity, owner, document, session) = {
        let state = app.state.borrow();
        let slot = state.saved_loads.get(&cx.sender.view)?;
        let applying = slot.applying.as_ref()?;
        if applying.token != token {
            return None;
        }
        (
            slot.identity.clone(),
            applying.owner.clone(),
            applying.document.clone(),
            applying.session,
        )
    };
    let actual = match super::session::render_owner(cx) {
        Ok(owner) => owner,
        Err(error) => return Some(Err(error)),
    };
    let effects = match saved_actor::effects(&app.services) {
        Ok(effects) => effects,
        Err(error) => return Some(Err(thrown(error))),
    };
    let mut completed = None;
    if let Err(error) = effects
        .with_same_native_origin_effect(
            &owner,
            &actual,
            &[],
            &cx.cancel,
            &cx.cancel,
            &[],
            &mut || {
                let mut state = app.state.borrow_mut();
                let current = state
                    .saved_loads
                    .get(&cx.sender.view)
                    .filter(|slot| Arc::ptr_eq(&slot.identity, &identity))
                    .and_then(|slot| slot.applying.as_ref())
                    .ok_or("The saved presentation acknowledgement was released")?;
                if current.token != token
                    || !state
                        .session(cx.sender.view)
                        .is_some_and(|value| value.id == session)
                    || !state
                        .save_lifetime(cx.sender.view)
                        .is_some_and(|value| value.same_generation(&document))
                {
                    return Err(
                        "The saved presentation acknowledgement belongs to another document".into(),
                    );
                }
                completed = state.saved_loads.remove(&cx.sender.view);
                Ok(())
            },
        )
        .map_err(thrown)
    {
        return Some(Err(error));
    }
    let ok = matches!(args.get(1), IpcValue::Bool(true));
    if let Some(mut slot) = completed
        && let Some(done) = slot.done.take()
    {
        done(if ok {
            Ok(SavedDocumentLoadOutcome::Applied)
        } else {
            Err(thrown(
                args.str(2)
                    .unwrap_or("The presentation could not be initialized"),
            ))
        });
    }
    Some(Ok(IpcValue::Null))
}
