//! Shared owned-close guard helpers (loss subscriptions, unsaved-changes dialog,
//! and UI/dialog prompt dispatch) for Diagram, Mindmap, Sheets, and Slides.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use shell_contract::editors::Then;
use shell_contract::hosts::MessageBox;
use shell_contract::runtime::{CancelSubscription, CancelToken};
use shell_contract::{DialogsHost, IpcError, WindowId};

use crate::owned_save::OwnedSave;
use crate::value::thrown;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseChoice {
    Save,
    DontSave,
    Cancel,
}

impl CloseChoice {
    pub(crate) fn from_response(response: usize) -> Self {
        match response {
            2 => Self::Cancel,
            1 => Self::DontSave,
            _ => Self::Save,
        }
    }
}

/// Pending close waiter storing its scope, completion callback, and loss subscriptions.
pub(crate) struct OwnedCloseEntry<S = OwnedSave> {
    pub scope: S,
    pub done: Then<bool>,
    _losses: Vec<CancelSubscription>,
}

impl<S> OwnedCloseEntry<S> {
    pub(crate) fn new(scope: S, done: Then<bool>, losses: Vec<CancelSubscription>) -> Self {
        Self {
            scope,
            done,
            _losses: losses,
        }
    }
}

impl OwnedCloseEntry<OwnedSave> {
    pub(crate) fn cancel_and_finish(self, message: &str) {
        self.scope.pending.cancel();
        (self.done)(Err(thrown(message)));
    }
}

/// Subscribe to authority, destination, cancel, and (optionally) document loss tokens.
/// On loss, cancels `request.pending` and invokes `on_loss`.
pub(crate) fn watch_losses(
    request: &OwnedSave,
    include_document: bool,
    on_loss: impl Fn() + Send + Sync + 'static,
) -> Vec<CancelSubscription> {
    let on_loss = Arc::new(on_loss);
    let mut tokens: Vec<CancelToken> = [
        request.authority.loss_token(),
        request.destination.loss_token(),
        Some(request.cancel.clone()),
        include_document.then(|| request.document.loss_token()),
    ]
    .into_iter()
    .flatten()
    .collect();
    tokens
        .drain(..)
        .map(|loss| {
            let pending = request.pending.clone();
            let on_loss = on_loss.clone();
            loss.on_cancel(move || {
                pending.cancel();
                on_loss();
            })
        })
        .collect()
}

/// Standard 3-button unsaved-changes confirmation dialog.
pub(crate) fn unsaved_dialog(
    message: String,
    detail: String,
    save: String,
    dont_save: String,
    cancel: String,
) -> MessageBox {
    MessageBox {
        kind: Some("warning".into()),
        message,
        detail: Some(detail),
        buttons: vec![save, dont_save, cancel],
        default_id: Some(0),
        cancel_id: Some(2),
        ..Default::default()
    }
}

/// Prompt via `OwnedSave::message_dialog` (Mindmap, Sheets, Slides).
pub(crate) fn prompt_dialog(
    request: &OwnedSave,
    dialogs: &DialogsHost,
    parent: Option<WindowId>,
    options: MessageBox,
    done: Box<dyn FnOnce(Result<CloseChoice, IpcError>) + Send>,
) {
    request.message_dialog(
        dialogs,
        parent,
        options,
        Box::new(move |answer| {
            done(
                answer
                    .map(|a| CloseChoice::from_response(a.response))
                    .map_err(thrown),
            )
        }),
    );
}

/// Prompt via `OwnedEffects::post_ui_owned` (Diagram).
pub(crate) fn prompt_via_ui(
    request: &OwnedSave,
    dialogs: DialogsHost,
    parent: Option<WindowId>,
    options: MessageBox,
    done: Box<dyn FnOnce(Result<CloseChoice, IpcError>) + Send>,
) {
    let origin = match request.authority.renderer() {
        Ok(origin) => origin.clone(),
        Err(error) => return done(Err(error)),
    };
    let choice = Arc::new(AtomicUsize::new(2));
    let selected = choice.clone();
    request.effects.post_ui_owned(
        origin,
        request.destination.clone(),
        request.cancel.clone(),
        request.pending.clone(),
        Box::new(move || {
            selected.store(dialogs.message(parent, &options).response, Ordering::SeqCst);
            Ok(())
        }),
        Box::new(move |result| {
            done(
                result
                    .map(|()| CloseChoice::from_response(choice.load(Ordering::SeqCst)))
                    .map_err(thrown),
            )
        }),
    );
}
