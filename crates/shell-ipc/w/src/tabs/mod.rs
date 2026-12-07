//! `tabs:*`, `app:get-split-role`, `app:view-focused`, `app:open-dropped-files`,
//! `app:chrome-pressed`, `app:split-role-changed` and `home:new-*`,
//! `home:open-agent-window`: the tab strip, the two-pane split, detached and
//! torn-off windows and the "new document" entries.
//!
//! The handlers are `registerTabsIpc`, `registerSplitIpc` and
//! `registerDroppedFilesIpc` of `apps/shell/src/main/index.ts`; the state they
//! read and change is [`TabsState`], which owns main-core's `TabManager` and
//! `DetachedWindows`. What the shell must provide is in [`host`]:
//! [`WindowsHost`] (platform: windows, views, timers, menus; in
//! `Hosts`) and [`TabHooks`] (application: editor modules, strings, menus;
//! in `Provided`). The shell hands the host's events to
//! [`TabsState::host_event`] through the [`HostEvents`] it gets in
//! `WindowsHost::attach`.

mod activation;
mod bridge;
mod documents;
pub mod host;
mod menus;
mod open;
mod ops;
pub(crate) mod owned_saved;
#[cfg(feature = "probe")]
mod probe;
mod project_seam;
mod shell_close;
mod startup;
mod state;
pub mod window_snapshot;
mod wire;

use shell_contract::error::IpcError;
use shell_contract::ipc::{CallContext, RegisterError, Registry, Target};
use shell_contract::runtime::Services;
use shell_contract::{Batch, IpcValue};

pub use activation::TabActivationAuthority;
pub use activation::{
    DocsDisposal, DocsDisposalOperation, OwnedLoadedTabView, PreparedTabActivationPublication,
    PreparedTabUiBatch, PreparedTabUiStep, SplitMemoryRevision, TabActivationPublicationSnapshot,
    TabUiDone, TabUiRun,
};
pub use activation::{RecoveryAttempt, RecoveryCleanup, StartupRecoveryConstraint};
pub use activation::{TabUiStepDone, TabUiStepOutcome, TabUiStepRetry};
pub use host::{
    DocAction, HostEvent, HostEvents, MenuEntry, MenuEntryKind, ShellWindow, TabHooks, TabsChanged,
    TimerKey, ViewHappened, ViewListen, WindowEvent, WindowState, WindowsHost, WindowsHostRef,
};
pub use open::{
    AdoptedLifetimeFailure, AdoptedLifetimeHandle, CallerOwnedAdoptedLifetime,
    RetainedAdoptedLifetime,
};
pub use open::{
    CommittedGeneratedTab, GeneratedEditorOpen, PreparedGeneratedOperation, native_open_surface,
    retire_adopted_editor_receipts, rollback_editor_receipts,
};
pub use owned_saved::{
    MovedTabs, PendingDirSave, SavedContinuation, SavedPublication, SavedSessionUpdate, SavedTabAck,
};
#[cfg(feature = "probe")]
pub use probe::{ProbeShellRegistration, ProbeViewRegistrar, probe_hosts, probe_state};
pub use project_seam::ViewDocument;
pub use startup::{StartupBind, StartupHydrationBind, StartupMutationDone};
pub use state::TabsState;

use self::menus::popup_at;
use self::open::NewKind;
use self::wire::{finite, integer, number, string, to_ipc};
use shell_ipc_common::ipc_routes;
use shell_ipc_common::route::{register_invoke, register_routes, register_send};
use shell_ipc_common::value::thrown as invoke_error;

fn ok() -> Result<IpcValue, IpcError> {
    Ok(IpcValue::Undefined)
}

/// What a renderer request hands the tab loads it starts: its captured owner
/// and its cancellation
fn request_principal(
    cx: &CallContext,
) -> Result<
    (
        shell_contract::ipc::NativeRequestOwner,
        shell_contract::runtime::CancelToken,
    ),
    IpcError,
> {
    let Some(context) = cx.native.clone() else {
        return Err(invoke_error(
            "The authenticated tab request owner is unavailable",
        ));
    };
    Ok((
        shell_contract::ipc::NativeRequestOwner {
            view: cx.sender.view,
            context,
        },
        cx.cancel.clone(),
    ))
}

pub fn register(registry: &mut dyn Registry, services: &Services) -> Result<(), RegisterError> {
    let windows: WindowsHostRef = services.hosts.need(Batch::W)?;
    let provided = registry.provided();
    #[cfg(feature = "probe")]
    probe::provide_hooks(&provided, services);
    let hooks =
        provided
            .all::<dyn TabHooks>()
            .into_iter()
            .next()
            .ok_or(RegisterError::MissingHost {
                batch: Batch::W,
                host: "shell_ipc_w::tabs::TabHooks",
            })?;
    let state = TabsState::new(services, windows, hooks, provided.clone());
    provided.add::<TabsState>(state.clone());
    #[cfg(feature = "probe")]
    probe::install_first_shell(&state, services).map_err(|message| {
        RegisterError::Initialization {
            batch: Batch::W,
            host: "shell_ipc_w::tabs::probe::first_shell",
            message,
        }
    })?;
    let main = services
        .hosts
        .need::<shell_contract::MainWindowHost>(Batch::W)?;

    let events = services.events.clone();
    let views = services.views.clone();
    register_routes(
        registry,
        Batch::W,
        ipc_routes!(state, {
            invoke "tabs:list" => |s, _, _| Ok(IpcValue::Array(s.list())),
            later "tabs:activate" => |s, cx, args, reply| {
                let Some(id) = string(args.0.first()).filter(|id| !id.is_empty()) else {
                    return reply.reply(ok());
                };
                let (owner, cancel) = match request_principal(cx) {
                    Ok(principal) => principal,
                    Err(error) => return reply.reply(Err(error)),
                };
                s.activate_tab_owned(
                    id, owner, cancel,
                    Box::new(move |done| reply.reply(done.map(|()| IpcValue::Undefined).map_err(invoke_error))),
                );
            },
            later "tabs:close" => |s, _, args, reply| {
                let Some(id) = string(args.0.first()).filter(|id| !id.is_empty()) else {
                    return reply.reply(ok());
                };
                s.close_tab(
                    id,
                    Box::new(move |done| reply.reply(done.map(|()| IpcValue::Undefined).map_err(invoke_error))),
                );
            },
            invoke "tabs:reorder" => |s, _, args| {
                if let (Some(id), Some(to)) = (string(args.0.first()), integer(args.0.get(1))) {
                    s.reorder(id, to);
                }
                ok()
            },
            later "tabs:show-app-menu" => |s, cx, args, reply| {
                s.show_app_menu(cx, popup_at(number(args.0.first()), number(args.0.get(1))), reply)
            },
            later "tabs:show-menu" => |s, _, args, reply| {
                s.show_tab_list_menu(popup_at(number(args.0.first()), number(args.0.get(1))), reply)
            },
            later "tabs:show-tab-menu" => |s, _, args, reply| {
                let Some(id) = string(args.0.first()) else { return reply.reply(ok()); };
                s.show_tab_menu(id, popup_at(number(args.0.get(1)), number(args.0.get(2))), reply)
            },
            later "tabs:show-new-menu" => |s, _, args, reply| {
                s.show_new_menu(popup_at(number(args.0.first()), number(args.0.get(1))), reply)
            },
            later "tabs:detach" => |s, cx, args, reply| {
                let Some(id) = string(args.0.first()).filter(|id| s.can_detach(id)) else {
                    return reply.reply(ok());
                };
                let principal = match request_principal(cx) {
                    Ok(p) => p,
                    Err(e) => return reply.reply(Err(e)),
                };
                let (id, st) = (id.to_owned(), s.clone());
                s.hydrate_tabs(vec![id.clone()], Some(principal), Box::new(move |r| {
                    reply.reply(r.map(|()| { st.detach_tab_to_window(&id); IpcValue::Undefined }).map_err(invoke_error))
                }));
            },
            later "tabs:tear-off" => |s, cx, args, reply| {
                let (Some(id), Some(x), Some(y)) = (string(args.0.first()), finite(args.0.get(1)), finite(args.0.get(2))) else {
                    return reply.reply(Ok(IpcValue::Bool(false)));
                };
                let principal = match request_principal(cx) {
                    Ok(p) => p,
                    Err(e) => return reply.reply(Err(e)),
                };
                let (id, st) = (id.to_owned(), s.clone());
                s.hydrate_tabs(vec![id.clone()], Some(principal), Box::new(move |r| {
                    reply.reply(r.map(|()| IpcValue::Bool(st.tear_off(&id, x, y))).map_err(invoke_error))
                }));
            },
            send "tabs:drag-torn-window" => |s, _, args| {
                if let (Some(x), Some(y)) = (finite(args.0.first()), finite(args.0.get(1))) {
                    s.drag_torn_window(x, y);
                }
                Ok(())
            },
            invoke "tabs:dock-torn-window" => |s, _, args| {
                s.dock_torn_window(number(args.0.first()));
                ok()
            },
            invoke "tabs:end-torn-drag" => |s, _, _| { s.end_torn_drag(); ok() },
            send "tabs:dock-index" => |s, _, args| { s.set_dock_index(integer(args.0.first())); Ok(()) },
            invoke "tabs:get-split" => |s, _, _| Ok(s.split_state().map_or(IpcValue::Null, |v| to_ipc(&v))),
            send "tabs:set-split-ratio" => |s, _, args| {
                if let Some(ratio) = finite(args.0.first()) { s.set_split_ratio(ratio); }
                Ok(())
            },
            invoke "app:get-split-role" => |s, cx, _| Ok(s.split_role_of(cx.sender.view)),
            send "tabs:focus-pane" => |s, cx, _| { s.focus_pane(cx.sender.view); Ok(()) },
            send "app:view-focused" => |s, cx, _| { s.focus_pane(cx.sender.view); Ok(()) },
            send "app:open-dropped-files" => |s, _, args| { s.handle_dropped_files(args.0.first()); Ok(()) },
        }),
    )?;

    register_send(registry, Batch::W, "tabs:chrome-pressed", move |cx, _| {
        // tab views see neither DOM events nor a focus change when the user
        // clicks the shell chrome: relay the press, except to the sender,
        // which already dismissed its own popovers
        for sender in views.all() {
            if sender.view != cx.sender.view {
                events.emit(Target::View(sender.view), "app:chrome-pressed", vec![]);
            }
        }
    })?;

    // ---- new documents ----
    for (channel, key, kind) in [
        ("home:new-doc", "doc", NewKind::Doc),
        ("home:new-sheet", "sheet", NewKind::Sheet),
        ("home:new-slide", "slide", NewKind::Slide),
        ("home:new-markdown", "markdown", NewKind::Markdown),
        ("home:new-html", "html", NewKind::Html),
        ("home:new-mindmap", "mindmap", NewKind::Mindmap),
        ("home:new-diagram", "diagram", NewKind::Diagram),
        ("home:new-hwp", "hwp", NewKind::Hwp),
        ("home:new-pdf", "pdf", NewKind::Pdf),
    ] {
        let s = state.clone();
        register_invoke(registry, Batch::W, channel, move |_, args| {
            s.remember_pending_dir(key, args.first());
            s.new_tab(kind);
            ok()
        })?;
    }

    // Home opens the agent window; nothing else may
    let hooks = state.hooks_ref();
    register_invoke(
        registry,
        Batch::W,
        "home:open-agent-window",
        move |cx, _| {
            if main.view() == Some(cx.sender.view) {
                hooks.open_agent_window();
            }
            ok()
        },
    )
}
