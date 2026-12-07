use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::native::{
    BrowserClose, BrowserCreation, BrowserCreationOutcome, NativeEvent, RequestPolicy, WebviewExt,
};
use main_core::docs::byte_handoff::MediaViewLease;
use main_core::shell::tab_manager::{TabError, TabResult};
use shell_contract::{Surface, ViewId, WindowId, ipc::NativeRequestOwner, runtime::CancelToken};

use super::{
    Bounds, Bridge, HostContext, ViewSpec, WindowOptions, fail_editor_view, frame_event,
    navigate_deferred,
};
use crate::views::{AssetViewLease, SlidesViewLease};
mod generated;
pub(super) use generated::{GeneratedBarrierSlot, cleanup_with_barrier};
pub(super) use generated::{
    generated_document_ready, generated_load_failed, generated_native_registered,
    generated_native_revoked, schedule_generated,
};

pub(super) struct PreparedEditorView {
    pub(super) cx: HostContext,
    pub(super) core: Arc<dyn shell_contract::runtime::Thread>,
    pub(super) view: ViewId,
    pub(super) generation: shell_contract::runtime::RendererGeneration,
    pub(super) proof: crate::host::window::NativeClosureProof,
    pub(super) submission: BrowserCreation,
    pub(super) window: WindowId,
    pub(super) window_lifecycle: Arc<crate::views::NativeWindowLifecycle>,
    pub(super) surface: Surface,
    pub(super) url: String,
    pub(super) deferred: bool,
    pub(super) docs_lease: Option<MediaViewLease>,
    pub(super) slides_lease: Option<SlidesViewLease>,
    pub(super) asset_lease: Option<AssetViewLease>,
    pub(super) request_policy: Option<RequestPolicy>,
    pub(super) invocation_on_frame: Option<InvocationOnFrame>,
    pub(super) invocation_navigate: Option<InvocationNavigate>,
}

pub(super) struct InstallError {
    pub(super) error: TabError,
    pub(super) close: Option<BrowserClose>,
    pub(super) proof: Option<crate::host::window::NativeClosureProof>,
}

impl InstallError {
    fn after_creation(
        error: TabError,
        close: BrowserClose,
        proof: Option<crate::host::window::NativeClosureProof>,
    ) -> Self {
        Self {
            error,
            close: Some(close),
            proof,
        }
    }
}

pub(super) fn await_creation(
    child: crate::host::window::CreatedChild,
    done: Box<dyn FnOnce(Result<crate::host::window::CreatedChild, InstallError>) + Send>,
) {
    let retained = Arc::new(std::sync::Mutex::new(None));
    let callback_retained = retained.clone();
    let child = Arc::new(std::sync::Mutex::new(Some(child)));
    let callback_child = child.clone();
    let done = Arc::new(std::sync::Mutex::new(Some(done)));
    let callback_done = done.clone();
    let close = child
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .unwrap()
        .close
        .clone();
    match close.when_created(move |outcome| {
        let child = callback_child
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        callback_retained
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let (Some(child), Some(done)) = (
            child,
            callback_done
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take(),
        ) {
            match outcome {
                BrowserCreationOutcome::Attached => done(Ok(child)),
                BrowserCreationOutcome::Failed => done(Err(InstallError::after_creation(
                    TabError("The native browser could not be created".into()),
                    child.close,
                    child.proof,
                ))),
            }
        }
    }) {
        Ok(subscription) => {
            *retained.lock().unwrap_or_else(|error| error.into_inner()) = Some(subscription)
        }
        Err(error) => {
            if let (Some(child), Some(done)) = (
                child
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take(),
                done.lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take(),
            ) {
                done(Err(InstallError::after_creation(
                    TabError(error),
                    child.close,
                    child.proof,
                )));
            }
        }
    }
}

impl PreparedEditorView {
    pub(super) fn install(self) -> Result<crate::host::window::CreatedChild, InstallError> {
        self.install_mode(None)
    }

    fn install_mode(
        self,
        generated: Option<u64>,
    ) -> Result<crate::host::window::CreatedChild, InstallError> {
        let Self {
            cx,
            core,
            view,
            generation,
            proof,
            submission,
            window,
            window_lifecycle,
            surface,
            url,
            deferred,
            docs_lease,
            slides_lease,
            asset_lease,
            request_policy,
            invocation_on_frame,
            invocation_navigate,
        } = self;
        let initial_url = if deferred {
            "about:blank".to_owned()
        } else {
            url.clone()
        };
        let child = cx
            .windows
            .add_reserved_view(
                view,
                &generation,
                window,
                &window_lifecycle,
                ViewSpec {
                    url: initial_url,
                    bridge: Bridge::Surface(surface),
                },
                Bounds {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
                WindowOptions {
                    request_policy,
                    ..Default::default()
                },
                Some(proof),
                Some(submission),
                Some(Arc::new(move |view, event| {
                    frame_event(view, event);
                    if let Some(callback) = &invocation_on_frame {
                        callback(view, event);
                    }
                })),
            )
            .map_err(|error| InstallError {
                error: TabError(error.message),
                close: error.close,
                proof: error.proof,
            })?;
        let webview = child.webview.clone();
        let close = child.close.clone();
        if let Some(id) = generated {
            generated::constructed(core.clone(), id, webview.clone(), close.clone());
        }
        if docs_lease.is_some() || slides_lease.is_some() || asset_lease.is_some() {
            let ready_view = webview.clone();
            let browser = webview.native_browser().map_err(|error| {
                InstallError::after_creation(TabError(error), close.clone(), child.proof.clone())
            })?;
            browser.navigator().when_ready(move |ready| {
                if let Err(error) = ready {
                    post_navigation_result(
                        core,
                        cx,
                        view,
                        url,
                        generated,
                        Err(error),
                        invocation_navigate,
                    );
                    return;
                }
                let failed_cx = cx.clone();
                let failed_core = core.clone();
                let failed_navigation = invocation_navigate.clone();
                if let Err(error) = ready_view.with_native_async(move |native| {
                    let bound = native.and_then(|native| {
                        let (id, state) = (native.identity.id(), native.identity.clone());
                        if let Some(lease) = docs_lease {
                            cx.views.bind_docs_media_browser(view, &lease, id, state)
                        } else if let Some(lease) = slides_lease {
                            cx.views.bind_slides_media_browser(view, &lease, id, state)
                        } else if let Some(lease) = asset_lease {
                            cx.views.bind_native_assets_browser(view, &lease, id, state)
                        } else {
                            Err("native browser binding requires an editor lease".into())
                        }
                    });
                    post_navigation_result(
                        core,
                        cx,
                        view,
                        url,
                        generated,
                        bound,
                        invocation_navigate,
                    );
                }) {
                    post_navigation_result(
                        failed_core,
                        failed_cx,
                        view,
                        String::new(),
                        generated,
                        Err(error),
                        failed_navigation,
                    );
                }
            });
        } else if deferred {
            let browser = webview.native_browser().map_err(|error| {
                InstallError::after_creation(TabError(error), close.clone(), child.proof.clone())
            })?;
            browser.navigator().when_ready(move |ready| {
                post_navigation_result(core, cx, view, url, generated, ready, invocation_navigate);
            });
        }
        Ok(child)
    }
}

fn post_navigation_result(
    core: Arc<dyn shell_contract::runtime::Thread>,
    cx: HostContext,
    view: ViewId,
    url: String,
    generated: Option<u64>,
    result: Result<(), String>,
    invocation_navigate: Option<InvocationNavigate>,
) {
    if let Some(navigate) = invocation_navigate {
        navigate(result);
        return;
    }
    core.post(Box::new(move || {
        if let Some(id) = generated {
            generated::navigation_ready(id, result);
        } else {
            match result {
                Ok(()) => navigate_deferred(cx, view, url),
                Err(error) => fail_editor_view(cx, view, error),
            }
        }
    }));
}

type InvocationOnFrame = Arc<dyn Fn(ViewId, &NativeEvent) + Send + Sync>;
type InvocationNavigate = Arc<dyn Fn(Result<(), String>) + Send + Sync>;
type ReopenDone =
    Box<dyn FnOnce(Result<(String, Option<String>, NativeRequestOwner, CancelToken), String>)>;
type RevealDone = Box<dyn FnOnce(TabResult<()>)>;
type Completion = Box<dyn FnOnce(shell_ipc_w::tabs::host::ViewCreationResult<ViewId>)>;
struct Reopen {
    done: ReopenDone,
    _subscriptions: Vec<shell_contract::runtime::CancelSubscription>,
}
thread_local! {
    static COMPLETIONS: RefCell<HashMap<u64, Completion>> = RefCell::new(HashMap::new());
    static REVEALS: RefCell<HashMap<u64, RevealDone>> = RefCell::new(HashMap::new());
    static REOPENS: RefCell<HashMap<u64, Reopen>> = RefCell::new(HashMap::new());
}
static NEXT: AtomicU64 = AtomicU64::new(1);

pub(super) fn cleanup_proof(
    cx: HostContext,
    view: ViewId,
    generation: shell_contract::runtime::RendererGeneration,
    proof: crate::host::window::NativeClosureProof,
) -> shell_ipc_w::tabs::host::ViewCreationCleanup {
    let matches = proof.reservation().matches(view, &generation)
        && proof
            .owner()
            .reservation()
            .same_reservation(proof.reservation());
    let close = super::recovery::NativeClose::new(cx, proof, None);
    Arc::new(move |done| {
        if !matches {
            return done(Err(
                "The native cleanup does not match its original reservation".into(),
            ));
        }
        close.start(done);
    })
}

fn finish_install(
    id: u64,
    core: Arc<dyn shell_contract::runtime::Thread>,
    cx: HostContext,
    view: ViewId,
    generation: shell_contract::runtime::RendererGeneration,
    fallback: Option<crate::host::window::NativeClosureProof>,
    result: Result<crate::host::window::CreatedChild, InstallError>,
) {
    let finish: Box<dyn FnOnce(Result<crate::host::window::CreatedChild, InstallError>) + Send> =
        Box::new(
            move |result: Result<crate::host::window::CreatedChild, InstallError>| {
                let result = match result {
                    Ok(child) if !generation.is_active() => Err(InstallError::after_creation(
                        TabError("The created view was replaced before attachment".into()),
                        child.close,
                        child.proof,
                    )),
                    result => result,
                };
                use shell_ipc_w::tabs::host::{
                    ViewCreationCleanup, ViewCreationCleanupState, ViewCreationFailure,
                    ViewCreationReady,
                };
                match result {
                    Ok(child) => {
                        let Some(proof) = child.proof.or(fallback) else {
                            if let Err(error) = child.close.request_close() {
                                eprintln!(
                                    "[shell] closing an unbound native browser failed: {error}"
                                );
                            }
                            eprintln!("[shell] native browser lacks its captured closure proof");
                            return;
                        };
                        let watched = proof.clone();
                        let closure: main_core::shell::tab_manager::ViewClosureWatch<
                            shell_contract::ipc::NativeBrowserRetirement,
                        > = Arc::new(move |done| {
                            watched.watch(Box::new(move |receipt| {
                                done(shell_contract::ipc::NativeBrowserRetirement::Closed(
                                    receipt,
                                ))
                            }))
                        });
                        let reservation = shell_ipc_w::tabs::host::NativeBrowserBinding {
                            reservation: proof.reservation().clone(),
                            owner: proof.owner().clone(),
                            producer: Arc::new(proof.clone()),
                            closure: closure.clone(),
                            registration:
                                shell_ipc_w::tabs::host::NativeBrowserRegistration::Unregistered,
                        };
                        let cleanup: ViewCreationCleanup =
                            cleanup_proof(cx.clone(), view, generation.clone(), proof.clone());
                        core.post(Box::new(move || {
                            let callback =
                                COMPLETIONS.with(|pending| pending.borrow_mut().remove(&id));
                            if let Some(callback) = callback {
                                callback(Ok(ViewCreationReady {
                                    view: child.view,
                                    cleanup,
                                    closure,
                                    reservation,
                                }));
                            }
                        }));
                    }
                    Err(error) => {
                        let Some(proof) = error.proof.or(fallback) else {
                            cx.views.remove_view_if_generation(view, &generation);
                            return core.post(Box::new(move || {
                                if let Some(callback) =
                                    COMPLETIONS.with(|pending| pending.borrow_mut().remove(&id))
                                {
                                    callback(Err(ViewCreationFailure {
                                        error: error.error,
                                        cleanup: ViewCreationCleanupState::Complete,
                                    }));
                                }
                            }));
                        };
                        let cleanup: ViewCreationCleanup =
                            cleanup_proof(cx.clone(), view, generation.clone(), proof.clone());
                        let retry = cleanup.clone();
                        cleanup(Box::new(move |result| {
                            let (error, cleanup) = match result {
                                Ok(receipt) => {
                                    (error.error, ViewCreationCleanupState::Acknowledged(receipt))
                                }
                                Err(cleanup_error) => (
                                    TabError(format!(
                                        "{}; creation cleanup failed: {cleanup_error}",
                                        error.error.0
                                    )),
                                    ViewCreationCleanupState::Pending(retry),
                                ),
                            };
                            core.post(Box::new(move || {
                                let callback =
                                    COMPLETIONS.with(|pending| pending.borrow_mut().remove(&id));
                                if let Some(callback) = callback {
                                    callback(Err(ViewCreationFailure { error, cleanup }));
                                }
                            }));
                        }));
                    }
                }
            },
        );
    match result {
        Ok(child) => await_creation(child, finish),
        Err(error) => finish(Err(error)),
    }
}

pub(super) fn schedule_plain(prepared: PreparedEditorView, done: Completion) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    COMPLETIONS.with(|pending| pending.borrow_mut().insert(id, done));
    let ui = prepared.cx.ui.clone();
    let core = prepared.core.clone();
    let cx = prepared.cx.clone();
    let view = prepared.view;
    let generation = prepared.generation.clone();
    let proof = prepared.proof.clone();
    ui.post(Box::new(move || {
        let action = generation.with_active(|| move || prepared.install());
        let result = match action {
            Some(action) => action(),
            None => Err(InstallError {
                error: TabError("The view was replaced before creation".into()),
                close: None,
                proof: None,
            }),
        };
        finish_install(id, core, cx, view, generation, Some(proof), result);
    }));
}

pub(super) fn schedule_child(
    cx: HostContext,
    core: Arc<dyn shell_contract::runtime::Thread>,
    view: ViewId,
    generation: shell_contract::runtime::RendererGeneration,
    proof: Option<crate::host::window::NativeClosureProof>,
    create: Box<dyn FnOnce() -> Result<crate::host::window::CreatedChild, InstallError> + Send>,
    done: Completion,
) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    COMPLETIONS.with(|pending| pending.borrow_mut().insert(id, done));
    let ui = cx.ui.clone();
    ui.post(Box::new(move || {
        let action = generation.with_active(|| create);
        let result = match action {
            Some(action) => action(),
            None => Err(InstallError {
                error: TabError("The view was replaced before creation".into()),
                close: None,
                proof: None,
            }),
        };
        finish_install(id, core, cx, view, generation, proof, result);
    }));
}

pub(super) fn schedule(
    prepared: PreparedEditorView,
    owner: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    done: Completion,
) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    COMPLETIONS.with(|pending| pending.borrow_mut().insert(id, done));
    let ui = prepared.cx.ui.clone();
    let task_ui = ui.clone();
    let core = prepared.core.clone();
    let cx = prepared.cx.clone();
    let view = prepared.view;
    let generation = prepared.generation.clone();
    let proof = prepared.proof.clone();
    ui.post(Box::new(move || {
        let result = crate::ipc::native_owner::run_accepted_created_ui(
            task_ui.as_ref(),
            &owner,
            &generation,
            &cancel,
            &pending,
            move || prepared.install(),
        )
        .map_err(|error| InstallError {
            error: TabError(error),
            close: None,
            proof: None,
        })
        .and_then(|result| result);
        finish_install(id, core, cx, view, generation, Some(proof), result);
    }));
}

pub(super) fn reveal(
    cx: &HostContext,
    core: Arc<dyn shell_contract::runtime::Thread>,
    view: ViewId,
    expected: &shell_contract::runtime::RendererGeneration,
    owner: NativeRequestOwner,
    cancel: CancelToken,
    done: Box<dyn FnOnce(TabResult<()>)>,
) {
    let destination = match crate::ipc::native_owner::capture_owner(&cx.views, view, expected) {
        Ok(destination) => destination,
        Err(error) => {
            done(Err(TabError(error)));
            return;
        }
    };
    let Some(webview) = cx.windows.webview(view) else {
        done(Err(TabError("the target editor view is gone".into())));
        return;
    };
    let window = webview.window().clone();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    REVEALS.with(|pending| pending.borrow_mut().insert(id, done));
    let ui = cx.ui.clone();
    let task_ui = ui.clone();
    ui.post(Box::new(move || {
        let result = crate::ipc::native_owner::run_accepted_ui_pair(
            task_ui.as_ref(),
            &owner,
            &destination,
            &cancel,
            &cancel,
            move || {
                window
                    .unminimize()
                    .map_err(|error| TabError(error.to_string()))?;
                window.show().map_err(|error| TabError(error.to_string()))?;
                window
                    .set_focus()
                    .map_err(|error| TabError(error.to_string()))?;
                webview
                    .set_focus()
                    .map_err(|error| TabError(error.to_string()))
            },
        )
        .map_err(TabError)
        .and_then(|result| result);
        core.post(Box::new(move || {
            let callback = REVEALS.with(|pending| pending.borrow_mut().remove(&id));
            if let Some(callback) = callback {
                callback(result);
            }
        }));
    }));
}

pub(super) fn store_reopen(
    done: ReopenDone,
    destination: &NativeRequestOwner,
    pending: &CancelToken,
) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut subscriptions = Vec::new();
    for loss in destination
        .loss_token()
        .into_iter()
        .chain(std::iter::once(pending.clone()))
    {
        subscriptions.push(loss.on_cancel(move || {
            crate::host::w::post_core(move |_, _| {
                complete_reopen(
                    id,
                    Err("A captured Drive reopen participant was released".into()),
                )
            });
        }));
    }
    REOPENS.with(|requests| {
        requests.borrow_mut().insert(
            id,
            Reopen {
                done,
                _subscriptions: subscriptions,
            },
        )
    });
    id
}

pub(super) fn complete_reopen(
    id: u64,
    result: Result<(String, Option<String>, NativeRequestOwner, CancelToken), String>,
) {
    let callback = REOPENS.with(|pending| pending.borrow_mut().remove(&id));
    if let Some(callback) = callback {
        (callback.done)(result);
    }
}

pub(super) fn subscribe_losses(
    core: &Arc<dyn shell_contract::runtime::Thread>,
    tokens: impl IntoIterator<Item = CancelToken>,
    on_cancel: impl Fn() + Send + Sync + 'static,
) -> Vec<shell_contract::runtime::CancelSubscription> {
    let on_cancel = Arc::new(on_cancel);
    tokens
        .into_iter()
        .map(|token| {
            let core = core.clone();
            let on_cancel = on_cancel.clone();
            token.on_cancel(move || {
                let on_cancel = on_cancel.clone();
                core.post(Box::new(move || on_cancel()));
            })
        })
        .collect()
}

pub(super) fn capture_verified_owner(
    views: &Arc<crate::views::ViewTable>,
    view: ViewId,
    created: &shell_contract::runtime::RendererGeneration,
    origin: &crate::native::DocumentContext,
    mismatch: &str,
) -> Result<NativeRequestOwner, String> {
    let owner = crate::ipc::native_owner::capture_owner(views, view, created)?;
    if owner
        .context
        .authority_ref::<crate::ipc::native_owner::NativeOwnerAuthority>()
        .is_none_or(|proof| &proof.origin != origin)
    {
        return Err(mismatch.to_owned());
    }
    Ok(owner)
}

pub(super) struct FrameWatchSpec {
    pub(super) view: ViewId,
    pub(super) replaced: &'static str,
    pub(super) revoked: &'static str,
    pub(super) nav_failed: &'static str,
    pub(super) process_failed: Option<&'static str>,
}

#[allow(clippy::type_complexity)]
pub(super) fn document_frame_watcher<T: Send + 'static>(
    spec: FrameWatchSpec,
    core: Arc<dyn shell_contract::runtime::Thread>,
    on_register: impl Fn(&crate::native::DocumentContext) -> Result<T, String> + Send + Sync + 'static,
    on_registered: impl Fn(Result<T, String>) + Send + Sync + 'static,
    on_ready: Option<
        Arc<dyn Fn(Result<crate::native::DocumentReady, String>) + Send + Sync + 'static>,
    >,
    on_fail: impl Fn(String) + Send + Sync + 'static,
) -> InvocationOnFrame {
    let first = Arc::new(std::sync::OnceLock::<crate::native::DocumentContext>::new());
    let on_registered = Arc::new(on_registered);
    let on_fail = Arc::new(on_fail);
    Arc::new(move |event_view, event| {
        if event_view != spec.view {
            return;
        }
        let post_fail = |msg: &'static str| {
            let on_fail = on_fail.clone();
            core.post(Box::new(move || on_fail(msg.into())));
        };
        match &event.kind {
            crate::native::NativeEventKind::DocumentRegistered { context: origin }
                if origin.browser().is_same_browser(&event.browser) =>
            {
                if let Some(old) = first.get() {
                    if old != origin {
                        post_fail(spec.replaced);
                    }
                    return;
                }
                let result = on_register(origin);
                if result.is_ok() {
                    let _ = first.set(origin.clone());
                }
                let on_registered = on_registered.clone();
                core.post(Box::new(move || on_registered(result)));
            }
            crate::native::NativeEventKind::DocumentReady { context: origin }
                if on_ready.is_some()
                    && first.get() == Some(origin)
                    && origin.browser().is_same_browser(&event.browser) =>
            {
                let ready = origin
                    .document_ready()
                    .ok_or_else(|| "The saved editor ready evidence is unavailable".to_owned());
                let cb = on_ready.as_ref().unwrap().clone();
                core.post(Box::new(move || cb(ready)));
            }
            crate::native::NativeEventKind::DocumentRevoked { document, .. }
                if first
                    .get()
                    .is_some_and(|origin| origin.identity() == document) =>
            {
                post_fail(spec.revoked);
            }
            crate::native::NativeEventKind::WebviewProcessFailed { .. } => {
                if let Some(msg) = spec.process_failed {
                    post_fail(msg);
                }
            }
            crate::native::NativeEventKind::NavigationFailed { .. } => post_fail(spec.nav_failed),
            _ => {}
        }
    })
}

macro_rules! define_creation_lifecycle {
    ($fallback_error:expr) => {
        thread_local! {
            static PENDING: std::cell::RefCell<std::collections::HashMap<u64, Pending>> =
                std::cell::RefCell::new(std::collections::HashMap::new());
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        fn created_result(
            id: u64,
            result: shell_ipc_w::tabs::host::ViewCreationResult<shell_contract::ViewId>,
        ) {
            match result {
                Ok(ready) => PENDING.with(|entries| {
                    if let Some(state) = entries.borrow_mut().get_mut(&id) {
                        state.ready = Some(ready);
                    }
                }),
                Err(failure) => {
                    let state = PENDING.with(|entries| entries.borrow_mut().remove(&id));
                    if let Some(state) = state {
                        (state.done)(Err(failure));
                    }
                    return;
                }
            }
            advance(id);
        }

        fn fail(id: u64, error: String) {
            PENDING.with(|entries| {
                if let Some(state) = entries.borrow_mut().get_mut(&id)
                    && state.failure.is_none()
                {
                    state.failure = Some(error);
                }
            });
            advance(id);
        }

        fn settle_or_cleanup(id: u64, mut state: Pending) {
            if state.failure.is_none() || state.ready.is_none() {
                PENDING.with(|entries| {
                    entries.borrow_mut().insert(id, state);
                });
                return;
            }
            let cleanup = state.ready.as_ref().unwrap().cleanup.clone();
            let core = state.core.clone();
            state.cleaning = true;
            PENDING.with(|entries| {
                entries.borrow_mut().insert(id, state);
            });
            cleanup(Box::new(move |result| {
                core.post(Box::new(move || cleanup_finished(id, result)))
            }));
        }

        fn cleanup_finished(
            id: u64,
            result: Result<shell_contract::ipc::NativeBrowserRetirement, String>,
        ) {
            let Some(mut state) = PENDING.with(|entries| entries.borrow_mut().remove(&id)) else {
                return;
            };
            let mut error = state
                .failure
                .take()
                .unwrap_or_else(|| $fallback_error.into());
            let cleanup = match result {
                Ok(receipt) => {
                    shell_ipc_w::tabs::host::ViewCreationCleanupState::Acknowledged(receipt)
                }
                Err(reason) => {
                    error.push_str(&format!("; native cleanup failed: {reason}"));
                    shell_ipc_w::tabs::host::ViewCreationCleanupState::Pending(
                        state.ready.take().unwrap().cleanup,
                    )
                }
            };
            (state.done)(Err(shell_ipc_w::tabs::host::ViewCreationFailure {
                error: main_core::shell::tab_manager::TabError(error),
                cleanup,
            }));
        }
    };
}
pub(super) use define_creation_lifecycle;
