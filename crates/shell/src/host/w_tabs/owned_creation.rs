use std::sync::{Arc, atomic::Ordering};

use main_core::shell::tab_manager::TabError;
use shell_contract::{
    ViewId,
    ipc::NativeRequestOwner,
    runtime::{CancelSubscription, CancelToken, RendererGeneration, Thread},
};
use shell_ipc_w::tabs::host::{ViewCreationReady, ViewCreationResult};

use super::accepted::{self, FrameWatchSpec, PreparedEditorView};
use crate::ipc::native_owner;

type Done = Box<dyn FnOnce(ViewCreationResult<NativeRequestOwner>)>;
struct Pending {
    source: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    created: RendererGeneration,
    core: Arc<dyn Thread>,
    owner: Option<NativeRequestOwner>,
    ready: Option<ViewCreationReady<ViewId>>,
    failure: Option<String>,
    cleaning: bool,
    done: Done,
    _losses: Vec<CancelSubscription>,
}

accepted::define_creation_lifecycle!("The editor creation failed");

fn fail_prepared(prepared: PreparedEditorView, error: TabError, done: Done) {
    super::hooks::fail_prepared_view(prepared, error, Box::new(move |failure| done(Err(failure))));
}

pub(super) fn start(
    mut prepared: PreparedEditorView,
    source: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    initialize: shell_ipc_w::tabs::host::EditorInitializer,
    done: Done,
) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let view = prepared.view;
    let created = prepared.generation.clone();
    let core = prepared.core.clone();
    let views = prepared.cx.views.clone();
    let Some(source_loss) = source.loss_token() else {
        return fail_prepared(
            prepared,
            TabError("The source has no native lifetime".into()),
            done,
        );
    };
    if let Err(error) = initialize(
        view,
        &created,
        prepared.proof.reservation(),
        prepared.proof.owner(),
    ) {
        return fail_prepared(prepared, error, done);
    }
    let losses = accepted::subscribe_losses(
        &core,
        [
            source_loss,
            cancel.clone(),
            pending.clone(),
            created.loss_token(),
        ],
        move || fail(id, "The editor creation authority expired".into()),
    );
    PENDING.with(|entries| {
        entries.borrow_mut().insert(
            id,
            Pending {
                source: source.clone(),
                cancel: cancel.clone(),
                pending: pending.clone(),
                created: created.clone(),
                core: core.clone(),
                owner: None,
                ready: None,
                failure: None,
                cleaning: false,
                done,
                _losses: losses,
            },
        );
    });
    let frame_created = created.clone();
    prepared.invocation_on_frame = Some(accepted::document_frame_watcher(
        FrameWatchSpec {
            view,
            replaced: "The editor document was replaced",
            revoked: "The editor document was revoked",
            nav_failed: "The editor navigation failed",
            process_failed: None,
        },
        core,
        move |origin| {
            accepted::capture_verified_owner(
                &views,
                view,
                &frame_created,
                origin,
                "The editor registration does not match its browser",
            )
        },
        move |result| registered(id, result),
        None,
        move |error| fail(id, error),
    ));
    accepted::schedule(
        prepared,
        source,
        cancel,
        pending,
        Box::new(move |result| created_result(id, result)),
    );
}

fn registered(id: u64, result: Result<NativeRequestOwner, String>) {
    match result {
        Ok(owner) => PENDING.with(|entries| {
            if let Some(state) = entries.borrow_mut().get_mut(&id) {
                state.owner = Some(owner);
            }
        }),
        Err(error) => return fail(id, error),
    }
    advance(id);
}

fn advance(id: u64) {
    let Some(mut state) = PENDING.with(|entries| entries.borrow_mut().remove(&id)) else {
        return;
    };
    if state.cleaning {
        PENDING.with(|entries| {
            entries.borrow_mut().insert(id, state);
        });
        return;
    }
    if state.failure.is_none()
        && let (Some(owner), Some(_)) = (&state.owner, &state.ready)
    {
        if native_owner::with_created_many_effect(
            &state.source,
            std::slice::from_ref(owner),
            &state.created,
            &state.cancel,
            &state.pending,
            || (),
        )
        .is_some()
        {
            let owner = state.owner.take().unwrap();
            let ready = state.ready.take().unwrap();
            return (state.done)(Ok(ViewCreationReady {
                view: owner,
                cleanup: ready.cleanup,
                closure: ready.closure,
                reservation: ready.reservation,
            }));
        }
        state.failure = Some("The editor creation authority expired before delivery".into());
    }
    settle_or_cleanup(id, state);
}
