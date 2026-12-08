//! Mindmap saved-document load barrier delegated to [`shell_ipc_common::saved_slots::SavedSlots`].

use std::collections::HashSet;

use shell_contract::editors::{PreparedSavedDocument, SavedDocumentLoadOutcome, Then};
use shell_contract::ipc::{
    CallContext, NativeRequestOwner, NativeSavedDocument, NativeSavedTarget, Responder,
};
use shell_contract::runtime::{CancelToken, RendererGeneration, Services};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};
use shell_ipc_common::saved_slots::{self, Answer, SavedHost, SavedSlots};

use super::app::{Inner, MindmapApp, Unopened};
use super::hosts::OpenStatus;
use crate::value::{buffer, obj, string, thrown};

pub(super) enum WaitKind {
    Pending,
    Open(String),
}

impl SavedHost for Inner {
    type Lease = RendererGeneration;
    type Kind = WaitKind;
    type Data = Vec<u8>;

    fn surface() -> Surface {
        Surface::Mindmap
    }

    fn services(&self) -> &Services {
        &self.services
    }

    fn slots(&self) -> &SavedSlots<Self> {
        &self.saved
    }

    fn lease(&self, view: ViewId) -> Option<RendererGeneration> {
        self.state.borrow().documents.get(&view).cloned()
    }

    fn lease_current(&self, view: ViewId, lease: &RendererGeneration) -> bool {
        let state = self.state.borrow();
        state.live.contains(&view)
            && state
                .documents
                .get(&view)
                .is_some_and(|current| current.same_generation(lease))
    }

    fn lease_loss(lease: &RendererGeneration) -> CancelToken {
        lease.loss_token()
    }

    fn capture_owner(
        &self,
        view: ViewId,
        mut native: NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        let lease = self
            .state
            .borrow()
            .documents
            .get(&view)
            .cloned()
            .ok_or_else(|| thrown("The saved map document is unavailable"))?;
        if native
            .context
            .document_lease()
            .is_some_and(|existing| !existing.same_generation(&lease))
        {
            return Err(thrown("The saved map document was replaced"));
        }
        native.context = native.context.with_document_lease(lease);
        Ok(native)
    }

    fn answer(
        &self,
        _view: ViewId,
        kind: &WaitKind,
        answer: &Answer<'_, Vec<u8>>,
    ) -> Result<(IpcValue, bool), String> {
        match kind {
            WaitKind::Pending => Ok((string(answer.path), false)),
            WaitKind::Open(requested) => {
                if requested != answer.path || answer.applying {
                    return Err("The saved map open does not match its target".into());
                }
                Ok((
                    obj([
                        ("status", string("ok")),
                        ("bytes", buffer(answer.data.clone())),
                        ("recoveryToken", string(answer.token)),
                    ]),
                    true,
                ))
            }
        }
    }

    fn settled(&self, view: ViewId, ok: bool, _error: &str) {
        let mut state = self.state.borrow_mut();
        if ok {
            state.unopened.remove(&view);
            if let Some(path) = state.open_path.get(&view).cloned() {
                state.save_path.insert(view, path);
            }
        } else {
            state.unopened.insert(view, Unopened::Failed);
        }
    }
}

pub(super) fn prepare(
    app: &MindmapApp,
    target: NativeSavedTarget,
) -> Result<Box<dyn PreparedSavedDocument>, IpcError> {
    saved_slots::prepare(&app.0, target)
}

pub(super) fn load(
    app: &MindmapApp,
    document: NativeSavedDocument,
    done: Then<SavedDocumentLoadOutcome>,
) {
    let app_for_install = app.clone();
    saved_slots::load(
        &app.0,
        document,
        done,
        move |host, document, lease_owner| {
            let target = document.target().clone();
            let view = target.view();
            let input = target.input().clone();
            let engine = host.engine.clone();
            app_for_install.offload(
                move || {
                    let opened = engine.open_xmind(input.bytes())?;
                    if opened.status != OpenStatus::Ok {
                        return Err(opened.status.as_str().to_owned());
                    }
                    Ok::<_, String>(input.bytes().to_vec())
                },
                move |app, result| {
                    let bytes = match result {
                        Ok(bytes) => bytes,
                        Err(error) => return app.0.saved.fail(&target, &error),
                    };
                    let path = match saved_slots::path_of(&target) {
                        Ok(path) => path.to_owned(),
                        Err(error) => return app.0.saved.fail(&target, &error),
                    };
                    let installed =
                        saved_slots::installed(&app.0, &document, &lease_owner, bytes, &mut || {
                            let mut state = app.0.state.borrow_mut();
                            state.open_path.insert(view, path.clone());
                            state.allowed.insert(view, HashSet::from([path.clone()]));
                            state.unopened.insert(view, Unopened::Pending);
                            Ok(())
                        });
                    if let Err(error) = installed {
                        app.0.saved.fail(&target, &error);
                    }
                },
            );
        },
    );
}

pub(super) fn dispatch(
    app: &MindmapApp,
    cx: &CallContext,
    kind: WaitKind,
    reply: Responder,
) -> Result<(), Responder> {
    saved_slots::dispatch(&app.0, cx, kind, reply)
}

pub(super) fn initialized(
    app: &MindmapApp,
    cx: &CallContext,
    token: &str,
    ok: bool,
    error: &str,
) -> Result<bool, IpcError> {
    saved_slots::initialized(&app.0, cx, token, ok, error)
}
