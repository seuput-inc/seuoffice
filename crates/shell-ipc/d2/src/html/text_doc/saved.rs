//! A committed output opened as this editor's first document. Delegates the
//! barrier, registration, loss subscriptions, and receipt checks to
//! `shell_ipc_common::saved_slots`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use shell_contract::editors::{PreparedSavedDocument, SavedDocumentLoadOutcome};
use shell_contract::ipc::{
    CallContext, NativeRequestOwner, NativeSavedDocument, NativeSavedTarget, Responder,
};
use shell_contract::runtime::{CancelToken, RendererGeneration, Services};
use shell_contract::{IpcError, IpcValue, Surface, ViewId};

use super::*;
use crate::saved_slots::{self, Answer, SavedHost, SavedSlots};

#[derive(Clone, Default)]
struct Data {
    text: String,
}

struct TextSavedHost<const HTML: bool> {
    docs: Weak<TextDocs>,
    services: Services,
    slots: SavedSlots<Self>,
    stages: RefCell<HashMap<ViewId, (NativeSavedTarget, super::super::SavedAssetStage)>>,
    recovered: RefCell<HashMap<ViewId, Rc<Cell<bool>>>>,
}

impl<const HTML: bool> TextSavedHost<HTML> {
    fn new(docs: Weak<TextDocs>, services: Services) -> Rc<Self> {
        Rc::new(Self {
            docs,
            services,
            slots: SavedSlots::default(),
            stages: RefCell::default(),
            recovered: RefCell::default(),
        })
    }

    fn docs(&self) -> Option<Rc<TextDocs>> {
        self.docs.upgrade()
    }
}

impl<const HTML: bool> SavedHost for TextSavedHost<HTML> {
    type Lease = RendererGeneration;
    type Kind = ();
    type Data = Data;

    fn surface() -> Surface {
        if HTML {
            Surface::Html
        } else {
            Surface::Markdown
        }
    }

    fn services(&self) -> &Services {
        &self.services
    }

    fn slots(&self) -> &SavedSlots<Self> {
        &self.slots
    }

    fn lease(&self, view: ViewId) -> Option<RendererGeneration> {
        self.docs()?
            .read_view(view, |state| state.tracked.then(|| state.lease.clone()))
            .flatten()
    }

    fn lease_current(&self, view: ViewId, lease: &RendererGeneration) -> bool {
        self.docs()
            .and_then(|docs| {
                docs.read_view(view, |state| {
                    state.tracked && state.lease.same_generation(lease)
                })
            })
            .unwrap_or(false)
    }

    fn lease_loss(lease: &RendererGeneration) -> CancelToken {
        lease.loss_token()
    }

    fn capture_owner(
        &self,
        view: ViewId,
        native: NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        self.docs()
            .ok_or_else(|| kit::error("The editor is unavailable"))?
            .capture_document_owner(view, native)
    }

    fn answer(
        &self,
        _view: ViewId,
        _kind: &(),
        answer: &Answer<'_, Data>,
    ) -> Result<(IpcValue, bool), String> {
        if answer.applying {
            return Err("The saved document request belongs to another renderer".into());
        }
        Ok((
            obj([
                ("path", answer.path.into_ipc()),
                ("text", answer.data.text.clone().into_ipc()),
                ("savedInputToken", answer.token.into_ipc()),
                ("recovered", false.into_ipc()),
            ]),
            true,
        ))
    }

    fn settled(&self, view: ViewId, _ok: bool, _error: &str) {
        self.recovered.borrow_mut().remove(&view);
    }

    fn on_fail(&self, view: ViewId, target: &NativeSavedTarget) {
        self.recovered.borrow_mut().remove(&view);
        let stage = {
            let mut stages = self.stages.borrow_mut();
            if stages
                .get(&view)
                .is_some_and(|(stored, _)| stored.same_target(target))
            {
                stages.remove(&view).map(|(_, stage)| stage)
            } else {
                None
            }
        };
        if let Some(stage) = stage {
            let _ = (stage.revoke)();
        }
    }
}

fn install<const HTML: bool>(
    host: &Rc<TextSavedHost<HTML>>,
    document: NativeSavedDocument,
    lease_owner: NativeRequestOwner,
) {
    let target = document.target().clone();
    let path = match saved_slots::path_of(&target) {
        Ok(path) => path.to_owned(),
        Err(error) => return host.slots.fail(&target, &error),
    };
    let Some(docs) = host.docs() else {
        return host.slots.fail(&target, "The editor is unavailable");
    };
    let prepare = docs.hooks.saved_asset_paths.clone();
    let owner = lease_owner.clone();
    let services = host.services.clone();
    let host = Rc::clone(host);
    let worker_path = path.clone();
    kit::on_worker(
        &services,
        move || {
            let stage = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prepare(
                    &owner,
                    Some(worker_path.as_str()),
                    Some(worker_path.as_str()),
                )
            }))
            .unwrap_or_else(|_| Err("saved asset preparation panicked".into()))?;
            Ok::<_, String>((stage, record_disk_state(&worker_path)))
        },
        move |prepared| {
            let (stage, disk) = match prepared {
                Ok(prepared) => prepared,
                Err(error) => return host.slots.fail(&target, &error),
            };
            commit_stage(host, document, lease_owner, path, stage, disk);
        },
    );
}

fn commit_stage<const HTML: bool>(
    host: Rc<TextSavedHost<HTML>>,
    document: NativeSavedDocument,
    lease_owner: NativeRequestOwner,
    path: String,
    stage: super::super::SavedAssetStage,
    disk: Option<SaveDiskState>,
) {
    let target = document.target().clone();
    let view = target.view();
    let Some(docs) = host.docs() else {
        let _ = (stage.revoke)();
        return host.slots.fail(&target, "The editor is unavailable");
    };
    let text = String::from_utf8_lossy(target.input().bytes()).into_owned();
    let mut stage = Some(stage);
    let mut disk = disk;
    let mut busy = None;
    let installed =
        saved_slots::installed(&host, &document, &lease_owner, Data { text }, &mut || {
            let mut held = stage
                .take()
                .ok_or("The saved document asset grant was consumed")?;
            let mut views = docs.views.borrow_mut();
            let state = views
                .get_mut(&view)
                .filter(|state| {
                    state.tracked
                        && lease_owner
                            .context
                            .document_lease()
                            .is_some_and(|lease| state.lease.same_generation(lease))
                        && state.open.is_none()
                        && state.save.is_none()
                })
                .ok_or("The document changed before its saved input applied")?;
            let wake = (held.stage.subscribe)();
            if !(held.stage.commit)()? {
                stage = Some(held);
                busy = Some(wake);
                return Err("The saved document asset grant is busy".into());
            }
            state.open = Some(path.clone());
            state.save = Some(path.clone());
            state.allowed.insert(path.clone());
            if let Some(disk) = disk.take() {
                state.disk.insert(path.clone(), disk);
            }
            Ok(())
        });
    if let Err(error) = installed {
        match (busy, stage) {
            (Some(wake), Some(stage)) => {
                park_stage(host, document, lease_owner, path, stage, disk, wake);
            }
            (_, stage) => {
                if let Some(stage) = stage {
                    let _ = (stage.revoke)();
                }
                host.slots.fail(&target, &error);
            }
        }
    }
}

fn park_stage<const HTML: bool>(
    host: Rc<TextSavedHost<HTML>>,
    document: NativeSavedDocument,
    lease_owner: NativeRequestOwner,
    path: String,
    stage: super::super::SavedAssetStage,
    disk: Option<SaveDiskState>,
    wake: crate::html::RecoveryAssetWaiter,
) {
    let target = document.target().clone();
    let view = target.view();
    host.stages
        .borrow_mut()
        .insert(view, (target.clone(), stage));
    let mut tokens = vec![
        target.cancel().clone(),
        target.pending().clone(),
        target.created().loss_token(),
    ];
    tokens.extend(target.additional().iter().cloned());
    for owner in std::iter::once(&lease_owner).chain(target.participants().iter()) {
        if let Some(loss) = owner.loss_token() {
            tokens.push(loss);
        }
    }
    let services = host.services.clone();
    kit::on_worker(
        &services,
        move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake(tokens)))
                .unwrap_or_else(|_| Err("the saved asset wait worker panicked".into()))
        },
        move |result| {
            let stage = {
                let mut stages = host.stages.borrow_mut();
                if stages
                    .get(&view)
                    .is_some_and(|(stored, _)| stored.same_target(&target))
                {
                    stages.remove(&view).map(|(_, stage)| stage)
                } else {
                    None
                }
            };
            let Some(stage) = stage else {
                return;
            };
            if let Err(error) = result {
                let _ = (stage.revoke)();
                return host.slots.fail(&target, &error);
            }
            commit_stage(host, document, lease_owner, path, stage, disk);
        },
    );
}

pub(super) struct TextSaved(TextSavedInner);

enum TextSavedInner {
    Html(Rc<TextSavedHost<true>>),
    Markdown(Rc<TextSavedHost<false>>),
}

impl TextSaved {
    pub(super) fn new(html: bool, docs: Weak<TextDocs>, services: Services) -> Self {
        Self(if html {
            TextSavedInner::Html(TextSavedHost::<true>::new(docs, services))
        } else {
            TextSavedInner::Markdown(TextSavedHost::<false>::new(docs, services))
        })
    }

    pub(super) fn release_view(&self, view: ViewId) {
        match &self.0 {
            TextSavedInner::Html(host) => host.slots.release_view(view),
            TextSavedInner::Markdown(host) => host.slots.release_view(view),
        }
    }
}

macro_rules! with_saved_host {
    ($saved:expr, |$host:ident| $body:expr) => {
        match &$saved.0 {
            TextSavedInner::Html($host) => $body,
            TextSavedInner::Markdown($host) => $body,
        }
    };
}

impl TextDocs {
    pub(crate) fn prepare_saved(
        self: &Rc<Self>,
        surface: Surface,
        target: NativeSavedTarget,
    ) -> Result<Box<dyn PreparedSavedDocument>, IpcError> {
        if target.surface() != surface {
            return Err(kit::error("The saved target belongs to another editor"));
        }
        with_saved_host!(&self.saved, |host| saved_slots::prepare(host, target))
    }

    pub(crate) fn load_saved(
        self: &Rc<Self>,
        document: NativeSavedDocument,
        done: Then<SavedDocumentLoadOutcome>,
    ) {
        let view = document.target().view();
        let recovered = Rc::new(Cell::new(false));
        let flag = Rc::clone(&recovered);
        let wrapped: Then<SavedDocumentLoadOutcome> = Box::new(move |result| {
            done(result.map(|outcome| {
                if flag.get() {
                    SavedDocumentLoadOutcome::RecoveryApplied
                } else {
                    outcome
                }
            }))
        });
        with_saved_host!(&self.saved, |host| {
            host.recovered.borrow_mut().insert(view, recovered);
            saved_slots::load(host, document, wrapped, install);
        });
    }

    pub(crate) fn consume_saved(
        self: &Rc<Self>,
        cx: &CallContext,
        responder: Responder,
    ) -> Result<(), Responder> {
        with_saved_host!(&self.saved, |host| saved_slots::dispatch(
            host,
            cx,
            (),
            responder
        ))
    }

    pub(crate) fn saved_input_applied(
        self: &Rc<Self>,
        cx: &CallContext,
        token: &str,
        outcome: &str,
        error: &str,
    ) -> Result<(), IpcError> {
        if token.is_empty() {
            return Err(kit::error("The saved document receipt is invalid"));
        }
        let accepted = match outcome {
            "applied" | "recovered" => true,
            "failed" => false,
            _ => return Err(kit::error("The saved document outcome is invalid")),
        };
        let view = cx.sender.view;
        with_saved_host!(&self.saved, |host| {
            let flag = host
                .recovered
                .borrow()
                .get(&view)
                .cloned()
                .ok_or_else(|| kit::error("The saved document receipt is invalid"))?;
            if outcome == "recovered" {
                flag.set(true);
            }
            match saved_slots::initialized(host, cx, token, accepted, error) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    flag.set(false);
                    Err(kit::error("The saved document receipt is invalid"))
                }
                Err(err) => {
                    flag.set(false);
                    Err(err)
                }
            }
        })
    }
}
