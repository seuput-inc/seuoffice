//! The fakes of [`WindowsHost`] and [`TabHooks`] for `crates/ipc-probe`
//! (tools/ipc-diff), the Rust half of `tools/ipc-diff/groups/w/tabs-lib`.
//! One world answers both traits and the document editors: every call is one
//! line of the case's log, named and shaped as the TypeScript world writes it
//! (`tabs-lib/world.ts`), and every answer comes from the case's `hosts.w`:
//!
//! - `shell`: `{width, height, scale, focused, minimized}` of the shell window
//! - `workArea`, `cursor`: the screen
//! - `views`: `{"<webContents id>": {dirty, pending, memo, destroyed, queryFails}}`
//! - `closeAnswers`: what each editor's close prompt answers, in order (`true`
//!   when it runs out; `"throws"` rejects)
//! - `menus`: for each popup menu the label it picks (`null`: dismissed)
//! - `appMenu`: `[{label, enabled, type, submenu: [...]}]`, the application menu
//! - `homeKinds`: the visible new-document kinds in home's order
//! - `strings`: `tm(key)`; `fail`: names of `create*View` calls that throw
//! - `defaultSaveDir`, `blankXlsx`, `blankPdf` (hex), `refuse` (diagram path to reason)

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use main_core::shell::detached_windows::WindowOptions;
use main_core::shell::split_layout::Rect;
use main_core::shell::tab_manager::{
    DiagramIdentity, EditorSeed, HwpUntitledCopy, Opener, SplitViewState, TabError, TabKind,
    TabResult, UnloadedTabOpenContext, ViewSpec,
};
use serde_json::{Map, Value, json};
use shell_contract::editors::{DocumentEditors, SaveMode, SavedDocumentLoadOutcome, Then};
use shell_contract::error::IpcError;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::hosts::synthetic::{self, SyntheticOwnedEffects};
use shell_contract::ids::{ViewId, WindowId};
use shell_contract::ipc::{
    NativeBrowserClosePermit, NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition,
    NativeClosureReceipt, NativeClosureReservation, NativeEditorCommand,
    NativeExistingDocumentBinding, NativeInvocationDocument, NativeInvocationOperation,
    NativeInvocationSelection, NativeRequestOwner, NativeSaveDestination,
    NativeSaveRevisionAuthority, NativeSaveRevisionReceipt, NativeSavedDocument, NativeSavedInput,
    NativeSavedPath, NativeSavedTarget, PdfDocumentGatePlan, RecoverySeedReceipt,
    SavedPublication as ContractSavedPublication, Sender,
};
use shell_contract::provided::Provided;
use shell_contract::runtime::{
    CancelToken, CancelTokenGatePlan, RendererGeneration, RendererGenerationGatePlan, Services,
    Thread,
};
use shell_contract::{Hosts, Surface};

use super::activation::{
    PreparedTabActivationPublication, PreparedTabUiStep, SplitMemoryRevision,
    TabActivationAuthority, TabUiDone, TabUiStepDone, TabUiStepOutcome,
};
use super::host::{
    DocAction, EditorInitializer, EditorSeedRollback, EditorSeedRollbackStore,
    GeneratedManagerAdoption, GeneratedManagerRegistration, GeneratedPrecloseBarrier,
    GeneratedPrecloseInstaller, GeneratedRetryChoice, GeneratedViewCommit, HostEvent, HostEvents,
    MenuEntry, MenuEntryKind, NativeBrowserBinding, NativeBrowserCloseProducer,
    NativeBrowserRegistration, PreparedGeneratedView, PreparedSavedView, RetainedSpareBinding,
    SavedManagerAdoption, SavedManagerRegistration, SavedViewLoaded, ShellWindow, SpareActor,
    SpareActorSlot, SpareSeedPlan, TabHooks, TabsChanged, TimerKey, ViewCreationCleanup,
    ViewCreationCleanupState, ViewCreationFailure, ViewCreationReady, ViewCreationResult,
    ViewListen, WindowEvent, WindowState, WindowsHost, WindowsHostRef,
};
use super::window_snapshot::WindowReservation;

/// The call log of the case, the one `ipc-probe` puts in `Hosts`
pub type ProbeLog = Arc<Mutex<Vec<Value>>>;
pub type ProbeViewRegistrar =
    Arc<dyn Fn(Sender, RendererGeneration) -> Result<(), String> + Send + Sync>;

type ProbeShellEvent = (Sender, RendererGeneration);
type ProbeShellCallback = Box<dyn FnOnce(Option<ProbeShellEvent>) + Send>;

#[derive(Default)]
pub struct ProbeShellRegistration {
    pending: Mutex<Option<(ViewId, WindowId, ProbeShellCallback)>>,
}

impl ProbeShellRegistration {
    fn arm(
        &self,
        view: ViewId,
        window: WindowId,
        callback: ProbeShellCallback,
    ) -> Result<(), String> {
        let mut pending = self.pending.lock().map_err(|error| error.to_string())?;
        if pending.is_some() {
            return Err("The synthetic first shell listener is already armed".into());
        }
        *pending = Some((view, window, callback));
        Ok(())
    }

    pub fn registered(&self, sender: Sender, generation: RendererGeneration) {
        let callback = {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !pending.as_ref().is_some_and(|(view, window, _)| {
                sender.view == *view && sender.window == *window && sender.surface == Surface::Shell
            }) {
                return;
            }
            pending.take().map(|(_, _, callback)| callback)
        };
        if let Some(callback) = callback {
            callback(Some((sender, generation)));
        }
    }
}

impl Drop for ProbeShellRegistration {
    fn drop(&mut self) {
        let callback = self
            .pending
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some((_, _, callback)) = callback {
            callback(None);
        }
    }
}

#[derive(Default)]
struct ViewState {
    dirty: bool,
    pending: f64,
    memo: bool,
    destroyed: bool,
    query_fails: bool,
}

struct FixtureClosure {
    reservation: NativeClosureReservation,
    owner: NativeBrowserOwner,
    created: RendererGeneration,
    state: Mutex<FixtureClosureState>,
}

struct FixtureClosureState {
    issuer: Option<shell_contract::ipc::NativeClosureIssuer>,
    receipt: Option<NativeClosureReceipt>,
    retry_permit: Option<NativeBrowserClosePermit>,
    watchers: Vec<Box<dyn FnOnce(NativeClosureReceipt) + Send>>,
}

impl FixtureClosure {
    fn new(view: ViewId, created: RendererGeneration) -> Self {
        let (issuer, reservation, owner) =
            shell_contract::ipc::NativeClosureIssuer::new_with_owner(view, created.clone());
        Self {
            reservation,
            owner,
            created,
            state: Mutex::new(FixtureClosureState {
                issuer: Some(issuer),
                receipt: None,
                retry_permit: None,
                watchers: Vec::new(),
            }),
        }
    }

    fn close(&self) -> NativeClosureReceipt {
        let (receipt, watchers) = {
            let mut state = self.state.lock().unwrap();
            if let Some(receipt) = &state.receipt {
                return receipt.clone();
            }
            let receipt = state
                .issuer
                .take()
                .expect("fixture closure issuer")
                .closed();
            state.receipt = Some(receipt.clone());
            (receipt, std::mem::take(&mut state.watchers))
        };
        self.created.revoke();
        for watcher in watchers {
            watcher(receipt.clone());
        }
        receipt
    }

    fn subscribe(&self, watcher: Box<dyn FnOnce(NativeClosureReceipt) + Send>) {
        let mut state = self.state.lock().unwrap();
        if let Some(receipt) = state.receipt.clone() {
            drop(state);
            watcher(receipt);
        } else {
            state.watchers.push(watcher);
        }
    }
}

type FixtureCloseDone =
    Box<dyn FnOnce(Result<shell_contract::ipc::NativeBrowserRetirement, String>) + Send>;

#[derive(Default)]
struct FixturePreclose {
    state: Mutex<FixturePrecloseState>,
}

#[derive(Default)]
struct FixturePrecloseState {
    barrier: Option<GeneratedPrecloseBarrier>,
    failure: Option<super::host::GeneratedPrecloseFailure>,
    pending: bool,
    running: bool,
    completed: bool,
    waiters: Vec<FixtureCloseDone>,
}

impl FixturePreclose {
    fn install(
        self: &Arc<Self>,
        close: ViewCreationCleanup,
        barrier: GeneratedPrecloseBarrier,
        failure: super::host::GeneratedPrecloseFailure,
    ) -> Result<super::host::GeneratedPrecloseRetry, String> {
        let mut state = self.state.lock().unwrap();
        if state.barrier.is_some() || state.running || state.completed {
            return Err("The synthetic preclose barrier is already installed or closing".into());
        }
        state.barrier = Some(barrier);
        state.failure = Some(failure);
        drop(state);
        let gate = self.clone();
        Ok(Arc::new(move || gate.clone().start(close.clone(), None)))
    }

    fn cleanup(self: Arc<Self>, close: ViewCreationCleanup, done: FixtureCloseDone) {
        self.start(close, Some(done));
    }

    fn start(self: Arc<Self>, close: ViewCreationCleanup, done: Option<FixtureCloseDone>) {
        let barrier = {
            let mut state = self.state.lock().unwrap();
            if let Some(done) = done {
                state.waiters.push(done);
                state.pending = true;
            }
            if state.running || !state.pending {
                return;
            }
            state.running = true;
            state.barrier.clone()
        };
        let gate = self.clone();
        let finish = move |result: Result<shell_contract::ipc::NativeBrowserRetirement, String>,
                           mark_done: bool| {
            let (waiters, failure) = {
                let mut state = gate.state.lock().unwrap();
                state.running = false;
                if mark_done && result.is_ok() {
                    state.completed = true;
                    state.pending = false;
                    state.barrier = None;
                }
                (std::mem::take(&mut state.waiters), state.failure.clone())
            };
            if let Err(error) = &result
                && let Some(failure) = failure
            {
                failure(error.clone());
            }
            for waiter in waiters {
                waiter(result.clone());
            }
        };
        let complete = move |result: Result<(), String>| {
            if let Err(error) = result {
                return finish(Err(error), false);
            }
            close(Box::new(move |result| finish(result, true)));
        };
        match barrier {
            Some(barrier) => barrier(Box::new(complete)),
            None => complete(Ok(())),
        }
    }
}

fn gated_cleanup(gate: Arc<FixturePreclose>, close: ViewCreationCleanup) -> ViewCreationCleanup {
    Arc::new(move |done| gate.clone().cleanup(close.clone(), done))
}

#[cfg(test)]
fn fixture_preclose_cleanup(
    fake: &Fake,
    view: ViewId,
    gate: Arc<FixturePreclose>,
) -> ViewCreationCleanup {
    gated_cleanup(gate, fixture_cleanup(fake, view))
}

struct FixtureWindowProof {
    window: WindowId,
    state: Mutex<FixtureWindowProofState>,
}

struct FixtureWindowProofState {
    revision: Option<u64>,
    destroyed: bool,
    title: String,
}

struct FixtureWindowGuard<'a>(MutexGuard<'a, FixtureWindowProofState>);

impl super::window_snapshot::NativeWindowGuard for FixtureWindowGuard<'_> {
    fn revision(&self) -> u64 {
        self.0.revision.unwrap_or(0)
    }
    fn stable(&self) -> bool {
        self.0.revision.is_some()
    }
    fn destroyed(&self) -> bool {
        self.0.destroyed
    }
}

impl super::window_snapshot::NativeWindowProof for FixtureWindowProof {
    fn lock(&self) -> Box<dyn super::window_snapshot::NativeWindowGuard + '_> {
        Box::new(FixtureWindowGuard(self.state.lock().unwrap()))
    }
    fn observe(
        self: Arc<Self>,
        done: Box<dyn FnOnce(Result<super::window_snapshot::WindowObservation, String>) + Send>,
    ) {
        let captured = {
            let state = self.state.lock().unwrap();
            state
                .revision
                .map(|revision| (revision, state.destroyed, state.title.clone()))
        };
        let result = captured
            .ok_or("Synthetic window revision is invalid".to_owned())
            .map(|(revision, destroyed, title)| {
                let reservation = WindowReservation::new(self.window, self);
                super::window_snapshot::WindowObservation::new(
                    reservation,
                    revision,
                    destroyed,
                    title,
                )
            });
        done(result);
    }
    fn set_title(&self, title: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if state.destroyed {
            return Err("The synthetic window is closed".into());
        }
        let next = state.revision.and_then(|revision| revision.checked_add(1));
        state.revision = next;
        if next.is_none() {
            return Err("The synthetic window revision is invalid".into());
        }
        state.title = title.to_owned();
        Ok(())
    }
}

impl FixtureWindowProof {
    fn new(window: WindowId, title: String) -> Arc<Self> {
        Arc::new(Self {
            window,
            state: Mutex::new(FixtureWindowProofState {
                revision: Some(0),
                destroyed: false,
                title,
            }),
        })
    }
    fn update(&self, update: impl FnOnce(&mut FixtureWindowProofState)) {
        let mut state = self.state.lock().unwrap();
        state.revision = state.revision.and_then(|revision| revision.checked_add(1));
        update(&mut state);
    }
}

struct WinState {
    destroyed: bool,
    minimized: bool,
    focused: bool,
    bounds: Rect,
    position: (f64, f64),
    proof: Arc<FixtureWindowProof>,
}

struct World {
    case: Value,
    log: ProbeLog,
    muted: bool,
    events: Option<Arc<dyn HostEvents>>,
    registrar: Option<ProbeViewRegistrar>,
    owners: Option<OwnedEffectsHost>,
    cleanup_lifetime: CancelToken,
    startup_issuer: Option<Arc<shell_contract::ipc::NativeInvocationIssuer>>,
    startup_generation: Option<RendererGeneration>,
    startup_error: Option<String>,
    next_view: u32,
    next_window: u32,
    next_uuid: u32,
    views: HashMap<u32, ViewState>,
    kinds: HashMap<u32, TabKind>,
    saved_barriers: HashMap<ViewId, (NativeSavedTarget, Arc<()>)>,
    closures: HashMap<ViewId, Arc<FixtureClosure>>,
    generated: HashMap<ViewId, EditorSeed>,
    generated_tokens: HashMap<ViewId, Arc<()>>,
    generated_epochs: HashMap<ViewId, RendererGeneration>,
    generated_epoch_tokens: HashMap<ViewId, Arc<()>>,
    generated_placements:
        HashMap<ViewId, Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
    generated_placement_tokens: HashMap<ViewId, Arc<()>>,
    windows: HashMap<u32, WinState>,
    close_answers: VecDeque<Value>,
    generated_retry_answers: VecDeque<Value>,
    saved_load_answers: VecDeque<Value>,
    menus: VecDeque<Value>,
    app_labels: Vec<String>,
    active_menu: Option<(TabKind, Option<ViewId>)>,
    suggested: HashSet<String>,
    shell: ShellWindow,
}

fn rect_json(r: &Rect) -> Value {
    json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height })
}

fn rect_of(v: &Value, default: Rect) -> Rect {
    let f = |key: &str, d: f64| v.get(key).and_then(Value::as_f64).unwrap_or(d);
    Rect {
        x: f("x", default.x),
        y: f("y", default.y),
        width: f("width", default.width),
        height: f("height", default.height),
    }
}

fn opt_str(text: Option<&str>) -> Value {
    text.map_or(Value::Null, Value::from)
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok())
        .collect()
}

impl World {
    fn new(case: &Value, log: ProbeLog) -> World {
        let shell = &case["shell"];
        let window = shell["window"].as_u64().unwrap_or(1) as u32;
        let view = shell["view"].as_u64().unwrap_or(1) as u32;
        let mut windows = HashMap::new();
        windows.insert(
            window,
            WinState {
                destroyed: false,
                minimized: shell["minimized"].as_bool().unwrap_or(false),
                focused: shell["focused"].as_bool().unwrap_or(true),
                bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: shell["width"].as_f64().unwrap_or(1200.0),
                    height: shell["height"].as_f64().unwrap_or(800.0),
                },
                position: (0.0, 0.0),
                proof: FixtureWindowProof::new(WindowId(window), String::new()),
            },
        );
        let queue = |key: &str| -> VecDeque<Value> {
            case[key]
                .as_array()
                .map(|a| a.iter().cloned().collect())
                .unwrap_or_default()
        };
        let mut views = HashMap::new();
        if let Some(map) = case["views"].as_object() {
            for (id, v) in map {
                if let Ok(id) = id.parse::<u32>() {
                    views.insert(
                        id,
                        ViewState {
                            dirty: v["dirty"].as_bool().unwrap_or(false),
                            pending: v["pending"].as_f64().unwrap_or(0.0),
                            memo: v["memo"].as_bool().unwrap_or(false),
                            destroyed: v["destroyed"].as_bool().unwrap_or(false),
                            query_fails: v["queryFails"].as_bool().unwrap_or(false),
                        },
                    );
                }
            }
        }
        World {
            case: case.clone(),
            log,
            muted: false,
            events: None,
            registrar: None,
            owners: None,
            cleanup_lifetime: CancelToken::default(),
            startup_issuer: None,
            startup_generation: None,
            startup_error: None,
            next_view: 100,
            next_window: case["firstWindow"].as_u64().unwrap_or(2) as u32,
            next_uuid: 1,
            views,
            kinds: HashMap::new(),
            saved_barriers: HashMap::new(),
            closures: HashMap::new(),
            generated: HashMap::new(),
            generated_tokens: HashMap::new(),
            generated_epochs: HashMap::new(),
            generated_epoch_tokens: HashMap::new(),
            generated_placements: HashMap::new(),
            generated_placement_tokens: HashMap::new(),
            windows,
            close_answers: queue("closeAnswers"),
            generated_retry_answers: queue("generatedRetryAnswers"),
            saved_load_answers: queue("savedLoadAnswers"),
            menus: queue("menus"),
            app_labels: Vec::new(),
            active_menu: None,
            suggested: HashSet::new(),
            shell: ShellWindow {
                window: WindowId(window),
                view: ViewId(view),
            },
        }
    }

    fn log(&self, line: Vec<Value>) {
        if !self.muted {
            self.log.lock().unwrap().push(Value::Array(line));
        }
    }

    fn view(&mut self, id: u32) -> &mut ViewState {
        self.views.entry(id).or_default()
    }

    fn send(&self, event: HostEvent) {
        if let Some(events) = &self.events {
            events.send(event);
        }
    }

    fn make_view(&mut self) -> ViewId {
        let id = self.next_view;
        self.next_view += 1;
        ViewId(id)
    }

    fn label_of(&self, window: Option<WindowId>) -> Value {
        match window {
            Some(w) if w == self.shell.window => Value::from("shell"),
            Some(w) => Value::from(format!("window:{}", w.0)),
            None => Value::Null,
        }
    }

    fn string(&self, key: &str) -> String {
        self.case["strings"][key].as_str().unwrap_or(key).to_owned()
    }
    fn fails(&self, name: &str) -> bool {
        self.case["fail"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(name)))
    }
}

/// The world, behind the traits
#[derive(Clone)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn w(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
    fn log_win(&self, window: WindowId, op: &str) {
        self.w().log(vec![json!("win"), json!(window.0), json!(op)]);
    }
    fn make_help_view(&self) -> ViewId {
        let mut w = self.w();
        let view = w.make_view();
        w.log(vec![
            json!("newWebContentsView"),
            json!(view.0),
            json!({
                "contextIsolation": true,
                "nodeIntegration": false,
                "sandbox": true,
                "backgroundThrottling": false
            }),
        ]);
        w.log(vec![json!("setWindowOpenHandler"), json!(view.0)]);
        view
    }
}

fn fixture_reserve(fake: &Fake, view: ViewId, created: RendererGeneration) -> Arc<FixtureClosure> {
    let closure = Arc::new(FixtureClosure::new(view, created));
    fake.w().closures.insert(view, closure.clone());
    closure
}

fn fixture_close_state(fake: &Fake, view: ViewId) -> Arc<FixtureClosure> {
    let mut world = fake.w();
    world
        .closures
        .entry(view)
        .or_insert_with(|| Arc::new(FixtureClosure::new(view, RendererGeneration::new())))
        .clone()
}

struct FixtureCloseProducer {
    fake: Fake,
    view: ViewId,
    closure: Arc<FixtureClosure>,
}

impl NativeBrowserCloseProducer for FixtureCloseProducer {
    fn watch(&self, done: Box<dyn FnOnce(NativeClosureReceipt) + Send>) -> Result<(), String> {
        self.closure.subscribe(done);
        Ok(())
    }

    fn dispatch_close(
        &self,
        mut permit: NativeBrowserClosePermit,
    ) -> Result<NativeBrowserClosePermit, (String, NativeBrowserClosePermit)> {
        if !permit
            .reservation()
            .same_reservation(&self.closure.reservation)
        {
            return Err((
                "The synthetic close permit belongs to another browser".into(),
                permit,
            ));
        }
        if let Err(error) = permit.begin_dispatch() {
            return Err((error, permit));
        }
        let mut world = self.fake.w();
        if !world
            .closures
            .get(&self.view)
            .is_some_and(|current| Arc::ptr_eq(current, &self.closure))
        {
            drop(world);
            let error = match permit.dispatch_failed() {
                Ok(()) => "The synthetic browser reservation was replaced".to_owned(),
                Err(reset) => format!("The synthetic browser reservation was replaced; {reset}"),
            };
            return Err((error, permit));
        }
        let entry = world.view(self.view.0);
        if !entry.destroyed {
            entry.destroyed = true;
            world.log(vec![json!("close"), json!(self.view.0)]);
        }
        drop(world);
        self.closure.close();
        Ok(permit)
    }
}

fn fixture_cleanup(fake: &Fake, view: ViewId) -> ViewCreationCleanup {
    let closure = fixture_close_state(fake, view);
    fixture_cleanup_for(fake, view, closure.owner.clone())
}

fn fixture_revoking_cleanup(
    fake: &Fake,
    view: ViewId,
    created: &RendererGeneration,
) -> ViewCreationCleanup {
    let close = fixture_cleanup(fake, view);
    let generation = created.clone();
    Arc::new(move |done| {
        generation.revoke();
        close(done);
    })
}

fn fixture_cleanup_for(
    fake: &Fake,
    view: ViewId,
    owner: NativeBrowserOwner,
) -> ViewCreationCleanup {
    let closure = fixture_close_state(fake, view);
    let producer = Arc::new(FixtureCloseProducer {
        fake: fake.clone(),
        view,
        closure: closure.clone(),
    });
    Arc::new(move |done| {
        use super::host::NativeBrowserCloseProducer;
        use shell_contract::ipc::{NativeBrowserCloseClaim, NativeBrowserRetirement};
        let completed = closure.state.lock().unwrap().receipt.clone();
        if let Some(receipt) = completed {
            return done(Ok(NativeBrowserRetirement::Closed(receipt)));
        }
        let retry = closure.state.lock().unwrap().retry_permit.take();
        let claim = match retry {
            Some(permit) => Ok(NativeBrowserCloseClaim::Won { permit, value: () }),
            None => closure.reservation.claim_close(&owner, |_| Ok(())),
        };
        match claim {
            Ok(NativeBrowserCloseClaim::Superseded(proof)) => {
                done(Ok(NativeBrowserRetirement::Superseded(proof)))
            }
            Ok(NativeBrowserCloseClaim::Won { permit, .. }) => {
                let result = Arc::new(Mutex::new(Some(done)));
                let fail = |error: String, permit| {
                    closure.state.lock().unwrap().retry_permit = Some(permit);
                    if let Some(done) = result.lock().unwrap().take() {
                        done(Err(error));
                    }
                };
                let callback = result.clone();
                if let Err(error) = producer.watch(Box::new(move |receipt| {
                    if let Some(done) = callback.lock().unwrap().take() {
                        done(Ok(NativeBrowserRetirement::Closed(receipt)));
                    }
                })) {
                    return fail(error, permit);
                }
                if let Err((error, permit)) = producer.dispatch_close(permit) {
                    fail(error, permit);
                }
            }
            Err(error) => done(Err(error)),
        }
    })
}

fn fixture_ready<T>(fake: &Fake, view: ViewId, value: T) -> ViewCreationReady<T> {
    let state = fixture_close_state(fake, view);
    let producer: Arc<dyn NativeBrowserCloseProducer> = Arc::new(FixtureCloseProducer {
        fake: fake.clone(),
        view,
        closure: state.clone(),
    });
    let watched = state.clone();
    let closure: main_core::shell::tab_manager::ViewClosureWatch<
        shell_contract::ipc::NativeBrowserRetirement,
    > = Arc::new(move |watcher| {
        watched.subscribe(Box::new(move |receipt| {
            watcher(shell_contract::ipc::NativeBrowserRetirement::Closed(
                receipt,
            ))
        }));
        Ok(())
    });
    let reservation = super::host::NativeBrowserBinding {
        reservation: state.reservation.clone(),
        owner: state.owner.clone(),
        producer,
        closure: closure.clone(),
        registration: NativeBrowserRegistration::Unregistered,
    };
    ViewCreationReady {
        view: value,
        cleanup: fixture_cleanup(fake, view),
        closure,
        reservation,
    }
}

fn registered_ready<T>(
    fake: &Fake,
    view: ViewId,
    value: T,
    owner: NativeRequestOwner,
    cleanup: ViewCreationCleanup,
) -> ViewCreationReady<T> {
    let mut ready = fixture_ready(fake, view, value);
    ready.reservation.registration = NativeBrowserRegistration::Registered(owner);
    ready.cleanup = cleanup;
    ready
}

fn fixture_creation<T>(fake: &Fake, result: TabResult<(ViewId, T)>) -> ViewCreationResult<T> {
    match result {
        Ok((view, value)) => Ok(fixture_ready(fake, view, value)),
        Err(error) => complete_fail(error),
    }
}

fn fixture_surface(kind: TabKind) -> Surface {
    use shell_contract::Surface;
    match kind {
        TabKind::Home | TabKind::Help => Surface::Shell,
        TabKind::Docs => Surface::Docs,
        TabKind::Sheets => Surface::Sheets,
        TabKind::Slides => Surface::Slides,
        TabKind::Pdf => Surface::Pdf,
        TabKind::Markdown => Surface::Markdown,
        TabKind::Html => Surface::Html,
        TabKind::Mindmap => Surface::Mindmap,
        TabKind::Hwp => Surface::Hwp,
        TabKind::Epub => Surface::Epub,
        TabKind::Diagram => Surface::Diagram,
    }
}

fn fixture_register_owner(
    fake: &Fake,
    view: ViewId,
    generation: &RendererGeneration,
    surface: Surface,
) -> Result<NativeRequestOwner, String> {
    let (registrar, owners, window) = {
        let world = fake.w();
        (
            world
                .registrar
                .clone()
                .ok_or("Synthetic view registrar unavailable")?,
            world
                .owners
                .clone()
                .ok_or("Synthetic ownership unavailable")?,
            world.shell.window,
        )
    };
    registrar(
        Sender {
            view,
            window,
            surface,
        },
        generation.clone(),
    )?;
    owners.capture_owner(view, generation)
}

#[allow(clippy::too_many_arguments)]
fn fixture_native_command(
    fake: &Fake,
    operation: &NativeInvocationOperation,
    expected: &NativeEditorCommand,
    created: &RendererGeneration,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    create: impl FnOnce() -> TabResult<ViewId>,
    initialize: EditorInitializer,
) -> ViewCreationResult<NativeInvocationDocument> {
    use shell_contract::hosts::synthetic::{
        register_native_invocation_fixture, with_native_command_creation,
        with_native_command_target,
    };
    let mut create = Some(create);
    let mut view = None;
    let admitted = with_native_command_creation(
        operation,
        expected,
        created,
        participants,
        cancel,
        pending,
        &mut || {
            let created_view = create.take().ok_or("Synthetic creation already ran")?()
                .map_err(|error| error.0)?;
            let closure = fixture_reserve(fake, created_view, created.clone());
            view = Some(created_view);
            // the shell adopts the browser's first owner inside the creation gate
            closure
                .reservation
                .with_initial_owner(&closure.owner, |_| Ok(()))
        },
    );
    if let Err(error) = admitted {
        return match view {
            Some(view) => pending_fail(
                TabError(error),
                fixture_revoking_cleanup(fake, view, created),
            ),
            None => fixture_creation(fake, Err(TabError(error))),
        };
    }
    let Some(view) = view else {
        return fixture_creation(fake, Err(TabError("Synthetic creation did not run".into())));
    };
    let cleanup = fixture_revoking_cleanup(fake, view, created);
    let state = fixture_close_state(fake, view);
    if let Err(error) = initialize(view, created, &state.reservation, &state.owner) {
        return pending_fail(error, cleanup);
    }
    let result = (|| {
        let owner = fixture_register_owner(fake, view, created, operation.selection().surface())?;
        let target = operation.reserve_target(view, created.clone())?;
        let document = register_native_invocation_fixture(&target, owner.clone())?;
        with_native_command_target(
            operation,
            expected,
            &document,
            &owner,
            participants,
            cancel,
            pending,
            &mut || Ok(()),
        )?;
        Ok(document)
    })();
    match result {
        Ok(document) => {
            let owner = document.owner().clone();
            Ok(registered_ready(fake, view, document, owner, cleanup))
        }
        Err(error) => pending_fail(TabError(error), cleanup),
    }
}

fn fixture_command_matches(spec: &ViewSpec<'_>, command: &NativeEditorCommand) -> bool {
    use shell_contract::{Surface, ipc::NativeEditorCommand};
    let (surface, path, sheets_opening) = match spec {
        ViewSpec::Docs { path } => (Surface::Docs, *path, None),
        ViewSpec::Sheets { opening_workbook } => (Surface::Sheets, None, *opening_workbook),
        ViewSpec::Slides { path } => (Surface::Slides, *path, None),
        ViewSpec::Pdf { path } => (Surface::Pdf, Some(*path), None),
        ViewSpec::Markdown { path } => (Surface::Markdown, *path, None),
        ViewSpec::Html { path } => (Surface::Html, *path, None),
        ViewSpec::Mindmap { path } => (Surface::Mindmap, *path, None),
        ViewSpec::Epub { path } => (Surface::Epub, Some(*path), None),
        ViewSpec::Diagram { path } => (Surface::Diagram, *path, None),
        ViewSpec::Hwp {
            path,
            untitled_copy: HwpUntitledCopy::Flag(false),
        } => (Surface::Hwp, *path, None),
        _ => return false,
    };
    match command {
        NativeEditorCommand::OpenFile {
            surface: selected,
            path: selected_path,
        } => {
            *selected == surface
                && if surface == Surface::Sheets {
                    sheets_opening == Some(true)
                } else {
                    path.is_some_and(|path| std::path::Path::new(path) == selected_path)
                }
        }
        NativeEditorCommand::NewDocument {
            surface: selected, ..
        } => {
            *selected == surface
                && path.is_none()
                && (surface != Surface::Sheets || sheets_opening != Some(true))
        }
        _ => false,
    }
}

/// The log line of a popup entry as `Menu.buildFromTemplate` sees it: absent
/// and default fields left out (world.ts writes it the same way)
fn entry_json(e: &MenuEntry) -> Value {
    let mut map = Map::new();
    match e.kind {
        MenuEntryKind::Separator => {
            map.insert("type".into(), json!("separator"));
        }
        MenuEntryKind::Checkbox => {
            map.insert("label".into(), json!(e.label));
            map.insert("type".into(), json!("checkbox"));
        }
        MenuEntryKind::Header => {
            map.insert("label".into(), json!(e.label));
            map.insert("type".into(), json!("header"));
        }
        MenuEntryKind::Normal => {
            map.insert("label".into(), json!(e.label));
        }
    }
    if !e.enabled {
        map.insert("enabled".into(), json!(false));
    }
    if e.checked {
        map.insert("checked".into(), json!(true));
    }
    if let Some(icon) = e.icon {
        map.insert("icon".into(), json!(icon));
    }
    if !e.submenu.is_empty() {
        map.insert(
            "submenu".into(),
            Value::Array(e.submenu.iter().map(entry_json).collect()),
        );
    }
    Value::Object(map)
}

/// The entry with this label, depth first
fn pick(entries: &[MenuEntry], label: &str) -> Option<u32> {
    for e in entries {
        if e.kind != MenuEntryKind::Separator && e.label == label {
            return Some(e.id);
        }
        if let Some(id) = pick(&e.submenu, label) {
            return Some(id);
        }
    }
    None
}

impl WindowsHost for Fake {
    fn attach(&self, events: Arc<dyn HostEvents>) {
        self.w().events = Some(events);
    }

    fn shell_window(&self) -> Option<ShellWindow> {
        let w = self.w();
        (w.case["noShell"].as_bool() != Some(true)).then_some(w.shell)
    }

    fn create_shell_window(&self) -> ShellWindow {
        self.w().shell
    }

    fn window_state(&self, window: WindowId) -> WindowState {
        let w = self.w();
        match w.windows.get(&window.0) {
            Some(s) => WindowState {
                destroyed: s.destroyed,
                minimized: s.minimized,
                focused: s.focused,
                visible: true,
                content_bounds: s.bounds,
                position: s.position,
                title: s.proof.state.lock().unwrap().title.clone(),
            },
            None => WindowState {
                destroyed: true,
                minimized: false,
                focused: false,
                visible: false,
                content_bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                },
                position: (0.0, 0.0),
                title: String::new(),
            },
        }
    }

    fn create_window(&self, options: &WindowOptions) -> WindowReservation {
        let mut w = self.w();
        let id = w.next_window;
        w.next_window += 1;
        let mut opts = Map::new();
        opts.insert("width".into(), json!(options.width));
        opts.insert("height".into(), json!(options.height));
        if let Some((x, y)) = options.origin {
            opts.insert("x".into(), json!(x));
            opts.insert("y".into(), json!(y));
        }
        opts.insert("minWidth".into(), json!(options.min_width));
        opts.insert("minHeight".into(), json!(options.min_height));
        opts.insert("title".into(), json!(options.title));
        opts.insert("show".into(), json!(options.show));
        opts.insert("autoHideMenuBar".into(), json!(options.auto_hide_menu_bar));
        w.log(vec![json!("newBrowserWindow"), Value::Object(opts)]);
        let proof = FixtureWindowProof::new(WindowId(id), options.title.clone());
        w.windows.insert(
            id,
            WinState {
                destroyed: false,
                minimized: false,
                focused: false,
                bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: options.width,
                    height: options.height,
                },
                position: options.origin.unwrap_or((0.0, 0.0)),
                proof: proof.clone(),
            },
        );
        WindowReservation::new(WindowId(id), proof)
    }

    fn window_restore(&self, window: WindowId) {
        self.log_win(window, "restore");
    }
    fn window_show(&self, window: WindowId) {
        self.log_win(window, "show");
    }
    fn window_show_inactive(&self, window: WindowId) {
        self.log_win(window, "showInactive");
    }
    fn window_focus(&self, window: WindowId) {
        self.log_win(window, "focus");
    }
    fn window_destroy(&self, window: WindowId) {
        let mut w = self.w();
        w.log(vec![json!("win"), json!(window.0), json!("destroy")]);
        if let Some(s) = w.windows.get_mut(&window.0) {
            s.destroyed = true;
            s.proof.update(|state| state.destroyed = true);
        }
        w.send(HostEvent::Window(window, WindowEvent::Closed));
    }
    fn window_set_title(&self, window: &WindowReservation, title: &str) {
        if window.set_title(title).is_ok() {
            self.w().log(vec![
                json!("win"),
                json!(window.window().0),
                json!("setTitle"),
                json!(title),
            ]);
        }
    }
    fn window_set_position(&self, window: WindowId, x: f64, y: f64) {
        let mut w = self.w();
        w.log(vec![
            json!("win"),
            json!(window.0),
            json!("setPosition"),
            json!(x),
            json!(y),
        ]);
        if let Some(s) = w.windows.get_mut(&window.0) {
            s.position = (x, y);
        }
        w.send(HostEvent::Window(window, WindowEvent::Move));
    }
    fn window_set_frame(&self, window: WindowId, frame: &Rect) {
        let w = self.w();
        w.log(vec![
            json!("win"),
            json!(window.0),
            json!("setBounds"),
            rect_json(frame),
        ]);
        if window != w.shell.window {
            w.send(HostEvent::Window(window, WindowEvent::Move));
            w.send(HostEvent::Window(window, WindowEvent::Resize));
        }
    }
    fn window_work_area(&self, _window: WindowId) -> Rect {
        let w = self.w();
        rect_of(
            &w.case["workArea"],
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
        )
    }
    fn add_child_view(&self, window: WindowId, view: ViewId) {
        self.w().log(vec![
            json!("win"),
            json!(window.0),
            json!("addChildView"),
            json!(view.0),
        ]);
    }
    fn remove_child_view(&self, window: WindowId, view: ViewId) {
        self.w().log(vec![
            json!("win"),
            json!(window.0),
            json!("removeChildView"),
            json!(view.0),
        ]);
    }

    fn view_destroyed(&self, view: ViewId) -> bool {
        self.w().view(view.0).destroyed
    }
    fn view_set_visible(&self, view: ViewId, visible: bool) {
        self.w()
            .log(vec![json!("setVisible"), json!(view.0), json!(visible)]);
    }
    fn view_set_bounds(&self, view: ViewId, bounds: &Rect) {
        self.w()
            .log(vec![json!("setBounds"), json!(view.0), rect_json(bounds)]);
    }
    fn view_focus(&self, view: ViewId) {
        self.w()
            .log(vec![json!("webContents.focus"), json!(view.0)]);
    }
    fn view_close(&self, view: ViewId) {
        let closure = {
            let mut world = self.w();
            world.log(vec![json!("close"), json!(view.0)]);
            world.view(view.0).destroyed = true;
            world.closures.get(&view).cloned()
        };
        if let Some(closure) = closure {
            closure.close();
        }
    }
    fn view_reload(&self, view: ViewId) {
        self.w().log(vec![json!("reload"), json!(view.0)]);
    }
    fn view_load_url(&self, view: ViewId, url: &str) {
        self.w()
            .log(vec![json!("loadURL"), json!(view.0), json!(url)]);
    }
    fn view_listen(&self, view: ViewId, listen: ViewListen) {
        let w = self.w();
        let (how, events): (&str, &[&str]) = match listen {
            ViewListen::HtmlFullScreen => {
                ("on", &["enter-html-full-screen", "leave-html-full-screen"])
            }
            ViewListen::PaneFocus => ("on", &["focus"]),
            ViewListen::RenderProcessGone => ("once", &["render-process-gone"]),
        };
        for event in events {
            w.log(vec![json!(how), json!(view.0), json!(event)]);
        }
    }
    fn watch_page_load(&self, view: ViewId, _token: u64) {
        let w = self.w();
        for event in ["did-finish-load", "destroyed"] {
            w.log(vec![json!("once"), json!(view.0), json!(event)]);
        }
    }
    fn create_help_view(&self, done: Box<dyn FnOnce(ViewCreationResult<ViewId>)>) {
        let view = self.make_help_view();
        done(fixture_creation(self, Ok((view, view))));
    }

    fn create_help_native_command(
        &self,
        operation: NativeInvocationOperation,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        done: Box<dyn FnOnce(ViewCreationResult<NativeInvocationDocument>)>,
    ) {
        let created = RendererGeneration::new();
        let expected = match operation.selection() {
            NativeInvocationSelection::NativeCommand(
                command @ NativeEditorCommand::OpenHelp { .. },
            ) => command.clone(),
            _ => {
                return done(complete_fail(TabError(
                    "Synthetic help command does not match".into(),
                )));
            }
        };
        done(fixture_native_command(
            self,
            &operation,
            &expected,
            &created,
            &participants,
            &cancel,
            &pending,
            || Ok(self.make_help_view()),
            Box::new(|_, _, _, _| Ok(())),
        ));
    }

    fn cursor_point(&self) -> (f64, f64) {
        let w = self.w();
        (
            w.case["cursor"]["x"].as_f64().unwrap_or(0.0),
            w.case["cursor"]["y"].as_f64().unwrap_or(0.0),
        )
    }
    fn display_work_area(&self, _at: (f64, f64)) -> Rect {
        self.window_work_area(WindowId(0))
    }

    fn set_timer(&self, _key: TimerKey, delay_ms: f64) {
        let w = self.w();
        if delay_ms == 0.0 {
            w.log(vec![json!("setImmediate")]);
        } else {
            w.log(vec![json!("setTimeout"), json!(delay_ms)]);
        }
    }
    fn clear_timer(&self, _key: TimerKey) {
        self.w().log(vec![json!("clearTimeout")]);
    }

    fn popup_menu(
        &self,
        window: WindowId,
        entries: &[MenuEntry],
        at: Option<(f64, f64)>,
        token: u64,
    ) {
        let mut w = self.w();
        let mut opts = Map::new();
        opts.insert("window".into(), json!(window.0));
        if let Some((x, y)) = at {
            opts.insert("x".into(), json!(x));
            opts.insert("y".into(), json!(y));
        }
        w.log(vec![
            json!("menu.popup"),
            Value::Object(opts),
            Value::Array(entries.iter().map(entry_json).collect()),
        ]);
        let chosen = w
            .menus
            .pop_front()
            .and_then(|label| label.as_str().and_then(|l| pick(entries, l)));
        w.send(HostEvent::Menu { token, chosen });
    }
}

// ---- the hooks ----

/// `createDocsView`, ... the TypeScript name and arguments of a view spec
fn create_call(spec: &ViewSpec<'_>) -> (&'static str, Vec<Value>, TabKind) {
    match spec {
        ViewSpec::Docs { path } => ("createDocsView", vec![opt_str(*path)], TabKind::Docs),
        ViewSpec::Sheets { opening_workbook } => {
            let mut opts = Map::new();
            opts.insert("includeAiHandlers".into(), Value::Bool(false));
            if let Some(opening) = opening_workbook {
                opts.insert("openingWorkbook".into(), Value::Bool(*opening));
            }
            (
                "createSheetsView",
                vec![Value::Object(opts)],
                TabKind::Sheets,
            )
        }
        ViewSpec::Slides { path } => ("createSlidesView", vec![opt_str(*path)], TabKind::Slides),
        ViewSpec::Pdf { path } => ("createPdfView", vec![Value::from(*path)], TabKind::Pdf),
        ViewSpec::Markdown { path } => (
            "createMarkdownView",
            vec![opt_str(*path)],
            TabKind::Markdown,
        ),
        ViewSpec::Html { path } => ("createHtmlView", vec![opt_str(*path)], TabKind::Html),
        ViewSpec::HtmlPresent { owner, title } => (
            "createHtmlPresentView",
            vec![Value::from(*owner), Value::from(*title)],
            TabKind::Html,
        ),
        ViewSpec::Mindmap { path } => ("createMindmapView", vec![opt_str(*path)], TabKind::Mindmap),
        ViewSpec::Epub { path } => ("createEpubView", vec![Value::from(*path)], TabKind::Epub),
        ViewSpec::Diagram { path } => ("createDiagramView", vec![opt_str(*path)], TabKind::Diagram),
        ViewSpec::Hwp {
            path,
            untitled_copy,
        } => {
            let copy = match untitled_copy {
                HwpUntitledCopy::Flag(flag) => Value::Bool(*flag),
                HwpUntitledCopy::BaseName(name) => json!({ "baseName": name }),
            };
            (
                "createHwpView",
                vec![opt_str(*path), json!({ "untitledCopy": copy })],
                TabKind::Hwp,
            )
        }
    }
}

type SlotMaps<T> = fn(&mut World) -> (&mut HashMap<ViewId, T>, &mut HashMap<ViewId, Arc<()>>);

struct SlotKind<T> {
    maps: SlotMaps<T>,
    closure_mismatch: &'static str,
    adopted_requires_closed: &'static str,
    replaced: &'static str,
    superseded_mismatch: &'static str,
    remove_on_superseded: bool,
}

impl<T> Clone for SlotKind<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for SlotKind<T> {}

const EPOCH_SLOT: SlotKind<RendererGeneration> = SlotKind {
    maps: |w| (&mut w.generated_epochs, &mut w.generated_epoch_tokens),
    closure_mismatch: "Synthetic generated epoch closure mismatch",
    adopted_requires_closed: "An adopted epoch requires a closed browser",
    replaced: "Synthetic generated epoch was replaced",
    superseded_mismatch: "Synthetic epoch replacement mismatch",
    remove_on_superseded: false,
};

const SEED_SLOT: SlotKind<EditorSeed> = SlotKind {
    maps: |w| (&mut w.generated, &mut w.generated_tokens),
    closure_mismatch: "Synthetic seed closure mismatch",
    adopted_requires_closed: "An adopted seed requires a closed browser",
    replaced: "Synthetic editor seed was replaced",
    superseded_mismatch: "Synthetic seed replacement mismatch",
    remove_on_superseded: true,
};

const PLACEMENT_SLOT: SlotKind<
    Option<main_core::shell::projects::new_documents::NewDocumentPlacement>,
> = SlotKind {
    maps: |w| {
        (
            &mut w.generated_placements,
            &mut w.generated_placement_tokens,
        )
    },
    closure_mismatch: "Synthetic placement closure mismatch",
    adopted_requires_closed: "An adopted placement requires a closed browser",
    replaced: "Synthetic editor placement was replaced",
    superseded_mismatch: "Synthetic placement replacement mismatch",
    remove_on_superseded: true,
};

struct ProbeSlotRollback<T> {
    kind: SlotKind<T>,
    world: Fake,
    view: ViewId,
    created: RendererGeneration,
    reservation: NativeClosureReservation,
    owner: NativeBrowserOwner,
    token: Arc<()>,
    #[allow(clippy::type_complexity)]
    displaced: std::cell::RefCell<Option<(T, Option<Arc<()>>)>>,
    completed: std::cell::Cell<bool>,
}

impl<T> ProbeSlotRollback<T> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: SlotKind<T>,
        world: Fake,
        view: ViewId,
        created: RendererGeneration,
        reservation: NativeClosureReservation,
        owner: NativeBrowserOwner,
        token: Arc<()>,
        displaced: Option<(T, Option<Arc<()>>)>,
    ) -> Rc<Self> {
        Rc::new(Self {
            kind,
            world,
            view,
            created,
            reservation,
            owner,
            token,
            displaced: std::cell::RefCell::new(displaced),
            completed: std::cell::Cell::new(false),
        })
    }

    fn remove(&self, restore: bool) -> Result<(), String> {
        if self.completed.get() {
            return Ok(());
        }
        let mut world = self.world.w();
        let (values, tokens) = (self.kind.maps)(&mut world);
        if !tokens
            .get(&self.view)
            .is_some_and(|token| Arc::ptr_eq(token, &self.token))
        {
            return Err(self.kind.replaced.into());
        }
        values.remove(&self.view);
        tokens.remove(&self.view);
        if restore && let Some((value, token)) = self.displaced.borrow_mut().take() {
            values.insert(self.view, value);
            if let Some(token) = token {
                tokens.insert(self.view, token);
            }
        }
        self.completed.set(true);
        Ok(())
    }

    fn validate(&self, receipt: &NativeClosureReceipt) -> Result<(), String> {
        if receipt.matches(&self.reservation, self.view, &self.created) {
            Ok(())
        } else {
            Err(self.kind.closure_mismatch.into())
        }
    }
}

impl<T> EditorSeedRollback for ProbeSlotRollback<T> {
    fn retire_closed(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done(self.validate(&receipt));
    }
    fn retire_adopted(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done(self.validate(&receipt).and_then(|()| {
            if receipt.outcome() != shell_contract::ipc::NativeClosureOutcome::Closed {
                return Err(self.kind.adopted_requires_closed.into());
            }
            self.remove(false)
        }));
    }
    fn retire_superseded(
        &self,
        proof: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        if !proof.matches(&self.reservation, &self.owner) {
            return done(Err(self.kind.superseded_mismatch.into()));
        }
        if !self.completed.get() {
            if self.kind.remove_on_superseded {
                let mut world = self.world.w();
                let (values, tokens) = (self.kind.maps)(&mut world);
                if tokens
                    .get(&self.view)
                    .is_some_and(|token| Arc::ptr_eq(token, &self.token))
                {
                    values.remove(&self.view);
                    tokens.remove(&self.view);
                }
                self.displaced.borrow_mut().take();
            }
            self.completed.set(true);
        }
        done(Ok(()));
    }
    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        done(self.remove(true));
    }
}

fn fixture_install_epoch(
    fake: &Fake,
    view: ViewId,
    created: &RendererGeneration,
    reservation: &NativeClosureReservation,
    owner: &NativeBrowserOwner,
    rollback: &EditorSeedRollbackStore,
) -> Arc<()> {
    let token = Arc::new(());
    let previous = {
        let mut world = fake.w();
        let prior = world.generated_epochs.insert(view, created.clone());
        let prior_token = world.generated_epoch_tokens.insert(view, token.clone());
        prior.map(|epoch| (epoch, prior_token))
    };
    rollback.borrow_mut().push(ProbeSlotRollback::new(
        EPOCH_SLOT,
        fake.clone(),
        view,
        created.clone(),
        reservation.clone(),
        owner.clone(),
        token.clone(),
        previous,
    ));
    token
}

struct ProbeSpareState {
    owner: NativeBrowserOwner,
    closing: bool,
}

#[derive(Clone)]
struct ProbeSpareActor {
    fake: Fake,
    view: ViewId,
    reservation: NativeClosureReservation,
    epoch: RendererGeneration,
    token: Arc<()>,
    owner: Rc<std::cell::RefCell<Option<NativeBrowserOwner>>>,
    state: Rc<std::cell::RefCell<ProbeSpareState>>,
}

impl ProbeSpareActor {
    fn validate(&self, transition: &NativeBrowserTransition<'_>) -> Result<(), String> {
        let held = self.owner.borrow();
        let owner = held
            .as_ref()
            .ok_or("The synthetic spare owner is not committed")?;
        let state = self.state.borrow();
        if state.closing
            || !state.owner.same_owner(owner)
            || !transition.matches(&self.reservation)
            || !transition.matches_owner(owner)
        {
            return Err("The synthetic spare actor owner changed".into());
        }
        let world = self.fake.w();
        if !self.epoch.is_active()
            || !world
                .generated_epochs
                .get(&self.view)
                .is_some_and(|epoch| epoch.same_generation(&self.epoch))
            || !world
                .generated_epoch_tokens
                .get(&self.view)
                .is_some_and(|token| Arc::ptr_eq(token, &self.token))
        {
            return Err("The synthetic spare actor registration changed".into());
        }
        Ok(())
    }
}

struct ProbeSpareReceipt {
    actor: Rc<ProbeSpareActor>,
    completed: std::cell::Cell<bool>,
}

impl EditorSeedRollback for ProbeSpareReceipt {
    fn retire_closed(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let result = if receipt.matches(&self.actor.reservation, self.actor.view, &self.actor.epoch)
        {
            Ok(())
        } else {
            Err("The synthetic spare close belongs to another reservation".into())
        };
        done(result);
    }

    fn retire_adopted(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let result = (|| {
            if !receipt.matches(&self.actor.reservation, self.actor.view, &self.actor.epoch)
                || receipt.outcome() != shell_contract::ipc::NativeClosureOutcome::Closed
            {
                return Err("The synthetic adopted spare has another close receipt".into());
            }
            if self.completed.get() {
                return Ok(());
            }
            let held = self.actor.owner.borrow();
            let owner = held
                .as_ref()
                .ok_or("The synthetic spare owner is not committed")?;
            if !self.actor.state.borrow().owner.same_owner(owner) {
                return Err("The synthetic spare owner was replaced".into());
            }
            let mut world = self.actor.fake.w();
            if !world
                .generated_epoch_tokens
                .get(&self.actor.view)
                .is_some_and(|token| Arc::ptr_eq(token, &self.actor.token))
            {
                return Err("The synthetic spare registration was replaced".into());
            }
            world.generated_epoch_tokens.remove(&self.actor.view);
            world.generated_epochs.remove(&self.actor.view);
            self.completed.set(true);
            Ok(())
        })();
        done(result);
    }

    fn retire_superseded(
        &self,
        proof: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let result = (|| {
            let held = self.actor.owner.borrow();
            let owner = held
                .as_ref()
                .ok_or("The synthetic spare owner is not committed")?;
            if !proof.matches(&self.actor.reservation, owner)
                || !proof.successor_matches(&self.actor.state.borrow().owner)
            {
                return Err("The synthetic spare replacement does not match".into());
            }
            self.completed.set(true);
            Ok(())
        })();
        done(result);
    }

    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        let uncommitted = self.actor.owner.borrow().is_none();
        if uncommitted {
            self.completed.set(true);
            done(Ok(()));
        } else {
            done(Err(
                "An adopted synthetic spare cannot be rolled back".into()
            ));
        }
    }
}

struct ProbeSpareClosePlan<'a>(&'a ProbeSpareActor);

impl super::host::SpareClosePlan for ProbeSpareClosePlan<'_> {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        next: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.0.validate(transition)?;
        next()?;
        self.0.state.borrow_mut().closing = true;
        Ok(())
    }
}

struct ProbeSpareTransferPlan {
    original: ProbeSpareActor,
    successor: Rc<ProbeSpareActor>,
    receipt: Rc<ProbeSpareReceipt>,
}

impl super::host::SpareTransferPlan for ProbeSpareTransferPlan {
    fn successor(&self) -> Rc<dyn SpareActor> {
        self.successor.clone()
    }
    fn successor_receipt(&self) -> Rc<dyn EditorSeedRollback> {
        self.receipt.clone()
    }

    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        successor: &NativeBrowserOwner,
        next: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.receipt.completed.get() {
            return Err("The synthetic spare transfer was cancelled".into());
        }
        self.original.validate(transition)?;
        if !transition.proposes_owner(successor) {
            return Err("The synthetic spare successor changed".into());
        }
        next()?;
        self.original.state.borrow_mut().owner = successor.clone();
        *self.successor.owner.borrow_mut() = Some(successor.clone());
        Ok(())
    }
}
struct ProbeSpareSavedBarrier {
    original: ProbeSpareActor,
    target: NativeSavedTarget,
    token: Arc<()>,
    committed: bool,
}
impl super::host::SpareSavedBarrier for ProbeSpareSavedBarrier {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        next: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.original.validate(transition)?;
        if self.committed
            || !transition.proposes_owner(self.target.browser())
            || !transition.matches(self.target.reservation())
        {
            return Err("The synthetic saved spare transition changed".into());
        }
        if self
            .original
            .fake
            .w()
            .saved_barriers
            .contains_key(&self.original.view)
        {
            return Err("The synthetic saved spare already has a barrier".into());
        }
        next()?;
        self.original.fake.w().saved_barriers.insert(
            self.original.view,
            (self.target.clone(), self.token.clone()),
        );
        self.committed = true;
        Ok(())
    }
}

impl SpareActor for ProbeSpareActor {
    fn prepare_close(&self) -> Result<Box<dyn super::host::SpareClosePlan + '_>, String> {
        Ok(Box::new(ProbeSpareClosePlan(self)))
    }

    fn prepare_transfer(&self) -> Result<Box<dyn super::host::SpareTransferPlan>, String> {
        let successor = Rc::new(ProbeSpareActor {
            fake: self.fake.clone(),
            view: self.view,
            reservation: self.reservation.clone(),
            epoch: self.epoch.clone(),
            token: self.token.clone(),
            owner: Rc::new(std::cell::RefCell::new(None)),
            state: self.state.clone(),
        });
        let receipt = Rc::new(ProbeSpareReceipt {
            actor: successor.clone(),
            completed: std::cell::Cell::new(false),
        });
        Ok(Box::new(ProbeSpareTransferPlan {
            original: self.clone(),
            successor,
            receipt,
        }))
    }
    fn prepare_saved_barrier(
        &self,
        target: &NativeSavedTarget,
    ) -> Result<Box<dyn super::host::SpareSavedBarrier>, String> {
        if target.surface() != Surface::Sheets
            || target.view() != self.view
            || !target.created().same_generation(&self.epoch)
            || !target.reservation().same_reservation(&self.reservation)
        {
            return Err("The synthetic saved spare target does not match".into());
        }
        let mut world = self.fake.w();
        if world.saved_barriers.contains_key(&self.view) {
            return Err("The synthetic saved spare already has a barrier".into());
        }
        world
            .saved_barriers
            .try_reserve(1)
            .map_err(|error| error.to_string())?;
        drop(world);
        Ok(Box::new(ProbeSpareSavedBarrier {
            original: self.clone(),
            target: target.clone(),
            token: Arc::new(()),
            committed: false,
        }))
    }
}

struct PreparedSlotState<T: 'static> {
    kind: SlotKind<T>,
    pending: Option<T>,
    expected_token: Option<Arc<()>>,
    expected_present: bool,
    token: Option<Arc<()>>,
    previous: Option<(T, Option<Arc<()>>)>,
}

impl<T: 'static> PreparedSlotState<T> {
    fn prepare(
        kind: SlotKind<T>,
        world: &mut World,
        view: ViewId,
        pending: Option<T>,
    ) -> TabResult<Self> {
        let (values, tokens) = (kind.maps)(world);
        values.try_reserve(1).map_err(|e| TabError(e.to_string()))?;
        tokens.try_reserve(1).map_err(|e| TabError(e.to_string()))?;
        Ok(Self {
            kind,
            expected_token: tokens.get(&view).cloned(),
            expected_present: values.contains_key(&view),
            token: pending.as_ref().map(|_| Arc::new(())),
            pending,
            previous: None,
        })
    }

    fn matches(&self, world: &mut World, view: ViewId) -> bool {
        let (values, tokens) = (self.kind.maps)(world);
        values.contains_key(&view) == self.expected_present
            && probe_token_matches(tokens.get(&view), &self.expected_token)
    }

    fn commit(&mut self, world: &mut World, view: ViewId) {
        if let Some(value) = self.pending.take() {
            let (values, tokens) = (self.kind.maps)(world);
            let prior = values.insert(view, value);
            let prior_token =
                tokens.insert(view, self.token.as_ref().expect("prepared token").clone());
            self.previous = prior.map(|v| (v, prior_token));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_rollback(
        &mut self,
        rollback: &EditorSeedRollbackStore,
        fake: &Fake,
        view: ViewId,
        created: &RendererGeneration,
        reservation: &NativeClosureReservation,
        owner: &NativeBrowserOwner,
    ) {
        if let Some(token) = self.token.take() {
            rollback.borrow_mut().push(ProbeSlotRollback::new(
                self.kind,
                fake.clone(),
                view,
                created.clone(),
                reservation.clone(),
                owner.clone(),
                token,
                self.previous.take(),
            ));
        }
    }
}

struct ProbePreparedSeed {
    fake: Fake,
    view: ViewId,
    created: RendererGeneration,
    reservation: NativeClosureReservation,
    seed: PreparedSlotState<EditorSeed>,
    placement:
        PreparedSlotState<Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
    owner: Option<NativeBrowserOwner>,
    rollback: EditorSeedRollbackStore,
    logs: Vec<Vec<Value>>,
    nudge_target: Option<NativeRequestOwner>,
    committed: bool,
}

fn probe_token_matches(current: Option<&Arc<()>>, expected: &Option<Arc<()>>) -> bool {
    match (current, expected) {
        (None, None) => true,
        (Some(current), Some(expected)) => Arc::ptr_eq(current, expected),
        _ => false,
    }
}

fn seed_logs(view: ViewId, seed: &EditorSeed, include_gen: bool) -> Vec<Vec<Value>> {
    match seed {
        EditorSeed::Generate(v) if include_gen => {
            vec![vec![
                json!("queueGenerateHandoffFor"),
                json!(view.0),
                v.clone(),
            ]]
        }
        EditorSeed::Conversion(v) if include_gen => {
            vec![vec![
                json!("queueConvertedContent"),
                json!(view.0),
                v.clone(),
            ]]
        }
        EditorSeed::DocsAi { new_blank, content } => docs_ai_seed_logs(view, *new_blank, content),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn register_generated_target(
    source: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    generation: &RendererGeneration,
    cancel: &CancelToken,
    pending: &CancelToken,
    reservation: &NativeClosureReservation,
    owner: &NativeBrowserOwner,
    target: &NativeRequestOwner,
    register: GeneratedManagerRegistration,
    unpublished: &str,
) -> TabResult<NativeRequestOwner> {
    let mut published = None;
    synthetic_created_effect(source, participants, generation, cancel, pending, || {
        reservation.with_owner(owner, |transition| {
            register(target, transition, &mut || {
                published = Some(target.clone());
                Ok(())
            })
        })
    })
    .and_then(|r| r.map_err(TabError))?;
    published.ok_or_else(|| TabError(unpublished.to_owned()))
}
/// The editor calls a docs seed makes in TypeScript (`openDocsTab` in
/// tab-manager.ts): `markDocsNewBlank`, then `queueDocsAiContent`
fn docs_ai_seed_logs(view: ViewId, new_blank: bool, content: &Option<Value>) -> Vec<Vec<Value>> {
    let mut logs = Vec::new();
    if new_blank {
        logs.push(vec![json!("markDocsNewBlank"), json!(view.0)]);
    }
    if let Some(content) = content {
        logs.push(vec![
            json!("queueDocsAiContent"),
            json!(view.0),
            content.clone(),
        ]);
    }
    logs
}

#[allow(clippy::too_many_arguments)]
fn prepare_probe_seed(
    fake: &Fake,
    view: ViewId,
    created: &RendererGeneration,
    reservation: &NativeClosureReservation,
    seed: Option<EditorSeed>,
    placement: Option<Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
    workbook: Option<String>,
    rollback: &EditorSeedRollbackStore,
) -> TabResult<ProbePreparedSeed> {
    // a docs path is the argument of `createDocsView`, logged when the view is made
    let mut logs = Vec::new();
    if let Some(path) = workbook {
        logs.push(vec![
            json!("queueWorkbookForView"),
            json!(view.0),
            json!(path),
        ]);
    }
    if let Some(seed) = &seed {
        logs.extend(seed_logs(view, seed, true));
    }
    let mut world = fake.w();
    let seed = PreparedSlotState::prepare(SEED_SLOT, &mut world, view, seed)?;
    let placement = PreparedSlotState::prepare(PLACEMENT_SLOT, &mut world, view, placement)?;
    rollback
        .borrow_mut()
        .try_reserve(2)
        .map_err(|error| TabError(error.to_string()))?;
    Ok(ProbePreparedSeed {
        fake: fake.clone(),
        view,
        created: created.clone(),
        reservation: reservation.clone(),
        seed,
        placement,
        owner: None,
        rollback: rollback.clone(),
        logs,
        nudge_target: None,
        committed: false,
    })
}

impl SpareSeedPlan for ProbePreparedSeed {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        successor: &NativeBrowserOwner,
        next: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.committed
            || !transition.matches(&self.reservation)
            || !(transition.matches_owner(successor) || transition.proposes_owner(successor))
        {
            return Err("Synthetic seed transition changed".into());
        }
        {
            let mut world = self.fake.w();
            if !self.seed.matches(&mut world, self.view)
                || !self.placement.matches(&mut world, self.view)
            {
                return Err("Synthetic seed state changed".into());
            }
        }
        next()?;
        let mut world = self.fake.w();
        self.seed.commit(&mut world, self.view);
        self.placement.commit(&mut world, self.view);
        self.owner = Some(successor.clone());
        self.committed = true;
        Ok(())
    }
    fn after_commit(&mut self, cancel: &CancelToken) -> Result<(), String> {
        let owner = self
            .owner
            .take()
            .ok_or("Synthetic seed was not committed")?;
        self.seed.push_rollback(
            &self.rollback,
            &self.fake,
            self.view,
            &self.created,
            &self.reservation,
            &owner,
        );
        self.placement.push_rollback(
            &self.rollback,
            &self.fake,
            self.view,
            &self.created,
            &self.reservation,
            &owner,
        );
        if cancel.is_cancelled() {
            return Err("Synthetic seed request was cancelled".into());
        }
        {
            let world = self.fake.w();
            for line in self.logs.drain(..) {
                world.log(line);
            }
        }
        if let Some(target) = self.nudge_target.take() {
            synthetic::admit_many(&target, &[], cancel, cancel, || {
                self.fake
                    .w()
                    .log(vec![json!("nudgeQueuedWorkbook"), json!(self.view.0)]);
            })?;
        }
        Ok(())
    }
}

struct ProbeSupersededDrain {
    state: Rc<std::cell::RefCell<ProbeSupersededState>>,
}
struct ProbeSupersededState {
    receipts: Vec<Rc<dyn EditorSeedRollback>>,
    proof: Option<NativeBrowserSuperseded>,
    running: bool,
}
impl ProbeSupersededDrain {
    fn new(receipts: Vec<Rc<dyn EditorSeedRollback>>) -> Rc<Self> {
        Rc::new(Self {
            state: Rc::new(RefCell::new(ProbeSupersededState {
                receipts,
                proof: None,
                running: false,
            })),
        })
    }
    fn begin(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        let ready = {
            let mut state = self.state.borrow_mut();
            if state.running {
                Err("Synthetic superseded cleanup is already running".to_owned())
            } else if state.proof.is_none() {
                Err("Synthetic superseded proof is unavailable".to_owned())
            } else {
                state.running = true;
                Ok(())
            }
        };
        if let Err(error) = ready {
            return done(Err(error));
        }
        Self::advance(self.state.clone(), done);
    }
    fn advance(
        state: Rc<std::cell::RefCell<ProbeSupersededState>>,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let next = {
            let mut current = state.borrow_mut();
            match current.receipts.last().cloned() {
                Some(receipt) => Some((
                    receipt,
                    current
                        .proof
                        .as_ref()
                        .expect("installed superseded proof")
                        .clone(),
                )),
                None => {
                    current.running = false;
                    None
                }
            }
        };
        let Some((receipt, proof)) = next else {
            return done(Ok(()));
        };
        receipt.retire_superseded(
            proof,
            Box::new(move |result| {
                if let Err(error) = result {
                    state.borrow_mut().running = false;
                    return done(Err(error));
                }
                state.borrow_mut().receipts.pop();
                Self::advance(state, done);
            }),
        );
    }
}
impl EditorSeedRollback for ProbeSupersededDrain {
    fn retire_closed(&self, _: NativeClosureReceipt, done: Box<dyn FnOnce(Result<(), String>)>) {
        self.begin(done);
    }
    fn retire_adopted(&self, _: NativeClosureReceipt, done: Box<dyn FnOnce(Result<(), String>)>) {
        self.begin(done);
    }
    fn retire_superseded(
        &self,
        _: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        self.begin(done);
    }
    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        self.begin(done);
    }
}

struct Hooks(Fake, Services);

#[derive(Clone)]
struct ProbeGeneratedRetryPrompt {
    fake: Fake,
    services: Services,
    shell: ShellWindow,
    window: Arc<FixtureWindowProof>,
    output: ContractSavedPublication,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
}

impl ProbeGeneratedRetryPrompt {
    fn with_effect(
        &self,
        effects: &OwnedEffectsHost,
        body: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let extra: Vec<_> = self.additional.iter().collect();
        self.output.with_effect(
            effects.as_ref(),
            &self.participants,
            &self.cancel,
            &self.pending,
            &extra,
            body,
        )
    }
}

impl super::host::CapturedGeneratedRetryPrompt for ProbeGeneratedRetryPrompt {
    fn show(&self, error: String, done: Box<dyn FnOnce(Result<GeneratedRetryChoice, String>)>) {
        let Some(effects) = self.services.hosts.get::<OwnedEffectsHost>().cloned() else {
            return done(Err("Synthetic retry authority unavailable".into()));
        };
        let core_prompt = self.clone();
        let ui_prompt = self.clone();
        let ui_effects = effects.clone();
        let reply = crate::home_files::back_to_core(
            self.services.core.clone(),
            move |answer: Result<String, String>| {
                let admitted = core_prompt.with_effect(&effects, &mut || Ok(()));
                done(admitted.and_then(|()| match answer?.as_str() {
                    "retry" => Ok(GeneratedRetryChoice::Retry),
                    "cancel" => Ok(GeneratedRetryChoice::Cancel),
                    _ => Err("Unknown synthetic retry prompt choice".into()),
                }));
            },
        );
        self.services.ui.post(Box::new(move || {
            let mut answer = None;
            let admitted = ui_prompt.with_effect(&ui_effects, &mut || {
                let mut world = ui_prompt.fake.w();
                if !world
                    .windows
                    .get(&ui_prompt.shell.window.0)
                    .is_some_and(|c| !c.destroyed && Arc::ptr_eq(&c.proof, &ui_prompt.window))
                {
                    return Err("The synthetic retry parent was replaced or closed".into());
                }
                world.log(vec![json!("generatedRetryPrompt"), json!(error)]);
                answer = Some(match world.generated_retry_answers.pop_front() {
                    Some(Value::String(a)) if a == "retry" || a == "cancel" => Ok(a),
                    Some(Value::String(a)) if a == "throws" => {
                        Err("Synthetic retry prompt failed".into())
                    }
                    _ => Err("Synthetic retry prompt requires a scripted choice".into()),
                });
                Ok(())
            });
            reply(admitted.and_then(|()| {
                answer.ok_or_else(|| "Synthetic retry prompt was not admitted".to_owned())?
            }));
        }));
    }
}

struct ProbeUnstartedSaved {
    fake: Fake,
    view: ViewId,
    closure: Arc<FixtureClosure>,
    armed: bool,
}

impl Drop for ProbeUnstartedSaved {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let removed = {
            let mut world = self.fake.w();
            if world
                .closures
                .get(&self.view)
                .is_some_and(|current| Arc::ptr_eq(current, &self.closure))
                && !world.kinds.contains_key(&self.view.0)
            {
                world.closures.remove(&self.view);
                world.views.remove(&self.view.0);
                true
            } else {
                false
            }
        };
        if removed {
            self.closure.close();
        }
    }
}

fn reserve_fresh_view(
    fake: &Fake,
) -> (
    ViewId,
    RendererGeneration,
    Arc<FixtureClosure>,
    ProbeUnstartedSaved,
    ViewCreationReady<ViewId>,
) {
    let view = fake.w().make_view();
    let created = RendererGeneration::new();
    let closure = fixture_reserve(fake, view, created.clone());
    let unstarted = ProbeUnstartedSaved {
        fake: fake.clone(),
        view,
        closure: closure.clone(),
        armed: true,
    };
    (
        view,
        created,
        closure,
        unstarted,
        fixture_ready(fake, view, view),
    )
}

struct PreparedProbeSpare {
    closure: Arc<FixtureClosure>,
    actor: Rc<dyn SpareActor>,
    transfer: Box<dyn super::host::SpareTransferPlan>,
    successor_actor: Rc<dyn SpareActor>,
    successor_receipt: Rc<dyn EditorSeedRollback>,
    replacement: shell_contract::ipc::NativeBrowserReplacement,
    proposed: NativeBrowserBinding,
    prior: Rc<ProbeSupersededDrain>,
}

fn prepare_probe_spare(
    fake: &Fake,
    view: ViewId,
    expected: &RendererGeneration,
    spare: &RetainedSpareBinding,
    rollback: &EditorSeedRollbackStore,
    missing_reservation: &str,
    missing_actor: &str,
) -> TabResult<PreparedProbeSpare> {
    let closure = fake
        .w()
        .closures
        .get(&view)
        .cloned()
        .ok_or_else(|| TabError(missing_reservation.into()))?;
    if !closure.reservation.matches(view, expected)
        || !closure
            .reservation
            .same_reservation(&spare.browser.reservation)
    {
        return Err(TabError("Synthetic spare reservation changed".into()));
    }
    let actor = spare
        .spare_actor
        .clone()
        .ok_or_else(|| TabError(missing_actor.into()))?;
    let replacement = closure
        .reservation
        .prepare_replacement(&spare.browser.owner)
        .map_err(TabError)?;
    let transfer = actor.prepare_transfer().map_err(TabError)?;
    let (successor_actor, successor_receipt) = (transfer.successor(), transfer.successor_receipt());
    rollback
        .borrow_mut()
        .try_reserve(2)
        .map_err(|error| TabError(error.to_string()))?;
    let prior = ProbeSupersededDrain::new(spare.rollback.borrow().clone());
    let mut proposed = spare.browser.clone();
    proposed.owner = replacement.successor().clone();
    Ok(PreparedProbeSpare {
        closure,
        actor,
        transfer,
        successor_actor,
        successor_receipt,
        replacement,
        proposed,
        prior,
    })
}

struct ProbeCapturedSavedShell {
    fake: Fake,
    services: Services,
    shell: ShellWindow,
    owner: NativeRequestOwner,
    window: Arc<FixtureWindowProof>,
}

impl ProbeCapturedSavedShell {
    fn check_shell(&self) -> TabResult<Arc<SyntheticOwnedEffects>> {
        let effects = self
            .services
            .hosts
            .get::<Arc<SyntheticOwnedEffects>>()
            .cloned()
            .ok_or_else(|| TabError("Synthetic saved authority unavailable".into()))?;
        if self.owner.view != self.shell.view
            || !self
                .owner
                .context
                .renderer()
                .is_some_and(|generation| generation.is_active())
        {
            return Err(TabError("Synthetic saved shell was replaced".into()));
        }
        Ok(effects)
    }
}

#[allow(clippy::too_many_arguments)]
fn register_saved_target(
    effects: &SyntheticOwnedEffects,
    target: &NativeSavedTarget,
    owner: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    extra: &[&CancelToken],
    registration: SavedManagerRegistration,
    consumed: &str,
    uncommitted: &str,
) -> Result<NativeSavedDocument, String> {
    let mut document = None;
    let mut registration = Some(registration);
    effects.with_saved_target_registration(
        target,
        owner,
        participants,
        cancel,
        pending,
        extra,
        &mut |transition| {
            let mut register = || {
                document = Some(target.register_from_native_admitted(owner.clone())?);
                Ok(())
            };
            registration.take().ok_or(consumed)?(target, owner, transition, &mut register)
        },
    )?;
    document.ok_or_else(|| uncommitted.to_owned())
}

impl super::host::CapturedSavedShell for ProbeCapturedSavedShell {
    fn prepare_fresh(
        &self,
        spec: &ViewSpec<'_>,
        input: NativeSavedInput,
        path: NativeSavedPath,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        rollback: EditorSeedRollbackStore,
    ) -> TabResult<PreparedSavedView> {
        let effects = self.check_shell()?;
        if !self
            .fake
            .w()
            .windows
            .get(&self.shell.window.0)
            .is_some_and(|window| !window.destroyed && Arc::ptr_eq(&window.proof, &self.window))
        {
            return Err(TabError("Synthetic saved shell window was replaced".into()));
        }
        participants.push(self.owner.clone());
        let (name, args, kind) = create_call(spec);
        let (view, generation, closure, mut unstarted, ready) = reserve_fresh_view(&self.fake);
        let target = NativeSavedTarget::prepare(
            input,
            path,
            fixture_surface(kind),
            view,
            generation.clone(),
            closure.reservation.clone(),
            closure.owner.clone(),
            participants.clone(),
            cancel.clone(),
            pending.clone(),
            additional.clone(),
        )
        .map_err(TabError)?;
        let actor = Rc::new(Editors(self.fake.clone(), fixture_surface(kind)));
        let mut prepared = actor
            .prepare_saved_document(target.clone())
            .map_err(|error| TabError(error.message))?;
        rollback
            .borrow_mut()
            .try_reserve(1)
            .map_err(|error| TabError(error.to_string()))?;
        let binding = ready.reservation.clone();
        let start_target = target.clone();
        let fake = self.fake.clone();
        let start = Box::new(
            move |adopt: SavedManagerAdoption,
                  registration: SavedManagerRegistration,
                  _cleanup: ViewCreationCleanup,
                  done: Box<dyn FnOnce(ViewCreationResult<SavedViewLoaded>)>| {
                let unstarted = &mut unstarted;
                unstarted.armed = false;
                let extra: Vec<_> = additional.iter().collect();
                let mut adopt = Some(adopt);
                let result = effects.with_saved_target_creation(
                    &start_target,
                    &participants,
                    &cancel,
                    &pending,
                    &extra,
                    &mut |transition| {
                        let mut commit_actor = |next: &mut dyn FnMut() -> Result<(), String>| {
                            prepared
                                .with_validated(transition, &mut || {
                                    next().map_err(probe_saved_error)
                                })
                                .map_err(|error| error.message)
                        };
                        adopt
                            .take()
                            .ok_or("Synthetic saved adoption was already consumed")?(
                            &start_target,
                            transition,
                            &mut commit_actor,
                        )
                    },
                );
                rollback
                    .borrow_mut()
                    .push(Rc::new(ProbeSavedActorRollback(prepared.finish())));
                let prepare_doc =
                    || -> Result<(NativeRequestOwner, NativeSavedDocument), String> {
                        result?;
                        {
                            let world = fake.w();
                            let mut line = vec![Value::from(name)];
                            line.extend(args);
                            world.log(line);
                            if world.fails(name) {
                                return Err("Synthetic saved view construction failed".into());
                            }
                        }
                        let owner = fixture_register_owner(
                            &fake,
                            view,
                            &generation,
                            fixture_surface(kind),
                        )?;
                        let doc = register_saved_target(
                            &effects,
                            &start_target,
                            &owner,
                            &participants,
                            &cancel,
                            &pending,
                            &extra,
                            registration,
                            "Synthetic saved registration was already consumed",
                            "Synthetic saved registration did not commit",
                        )?;
                        Ok((owner, doc))
                    };
                let (owner, document) = match prepare_doc() {
                    Ok(pair) => pair,
                    Err(error) => return done(pending_fail(TabError(error), ready.cleanup)),
                };
                let mut binding = ready.reservation;
                binding.registration = NativeBrowserRegistration::Registered(owner);
                let saved_document = document.clone();
                actor.load_saved_document(
                    document,
                    Box::new(move |outcome| match outcome {
                        Ok(outcome) => done(Ok(ViewCreationReady {
                            view: SavedViewLoaded {
                                document: saved_document,
                                outcome,
                            },
                            cleanup: ready.cleanup,
                            closure: ready.closure,
                            reservation: binding,
                        })),
                        Err(error) => done(pending_fail(TabError(error.message), ready.cleanup)),
                    }),
                );
            },
        );
        Ok(PreparedSavedView {
            target,
            binding,
            spare_actor: None,
            start,
        })
    }

    fn prepare_spare(
        &self,
        spare: &RetainedSpareBinding,
        input: NativeSavedInput,
        path: NativeSavedPath,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        rollback: EditorSeedRollbackStore,
    ) -> TabResult<PreparedSavedView> {
        let effects = self.check_shell()?;
        let NativeBrowserRegistration::Registered(original) = &spare.browser.registration else {
            return Err(TabError("Synthetic saved spare is not registered".into()));
        };
        let view = original.view;
        let expected = original
            .context
            .renderer()
            .cloned()
            .ok_or_else(|| TabError("Synthetic saved spare renderer unavailable".into()))?;
        let mut s = prepare_probe_spare(
            &self.fake,
            view,
            &expected,
            spare,
            &rollback,
            "Synthetic saved spare reservation unavailable",
            "Synthetic saved spare actor unavailable",
        )?;
        participants.push(self.owner.clone());
        participants.push(original.clone());
        let target = NativeSavedTarget::prepare(
            input,
            path,
            Surface::Sheets,
            view,
            expected.clone(),
            s.closure.reservation.clone(),
            spare.browser.owner.clone(),
            participants.clone(),
            cancel.clone(),
            pending.clone(),
            additional.clone(),
        )
        .map_err(TabError)?;
        let successor_target = target.prepare_successor(&s.replacement).map_err(TabError)?;
        let mut barrier = s
            .actor
            .prepare_saved_barrier(&successor_target)
            .map_err(TabError)?;
        let editors = Rc::new(Editors(self.fake.clone(), Surface::Sheets));
        let (source, original, start_target, ready_binding) = (
            self.owner.clone(),
            original.clone(),
            successor_target.clone(),
            s.proposed.clone(),
        );
        let (prior, successor_receipt) = (s.prior, s.successor_receipt);
        let replacement = s.replacement;
        let start = Box::new(
            move |adopt: SavedManagerAdoption,
                  registration: SavedManagerRegistration,
                  cleanup: ViewCreationCleanup,
                  done: Box<dyn FnOnce(ViewCreationResult<SavedViewLoaded>)>| {
                let extra: Vec<_> = additional.iter().collect();
                let mut adopt = Some(adopt);
                let committed = synthetic_created_effect(
                    &source,
                    &participants,
                    &expected,
                    &cancel,
                    &pending,
                    || {
                        replacement.commit(|transition, next_owner| {
                            let adoption = start_target.validate_in_transition(transition)?;
                            let mut actor = |next: &mut dyn FnMut() -> Result<(), String>| {
                                s.transfer.with_validated(transition, next_owner, &mut || {
                                    barrier.with_validated(transition, next)
                                })
                            };
                            adopt
                                .take()
                                .ok_or("Synthetic saved spare adoption was consumed")?(
                                &start_target,
                                transition,
                                &mut actor,
                            )?;
                            adoption.commit();
                            Ok(())
                        })
                    },
                )
                .and_then(|result| result.map_err(TabError));
                let (_, superseded, ()) = match committed {
                    Ok(committed) => committed,
                    Err(error) => return done(complete_fail(error)),
                };
                prior.state.borrow_mut().proof = Some(superseded);
                rollback.borrow_mut().push(prior.clone());
                rollback.borrow_mut().push(successor_receipt);
                let document = match register_saved_target(
                    &effects,
                    &start_target,
                    &original,
                    &participants,
                    &cancel,
                    &pending,
                    &extra,
                    registration,
                    "Synthetic saved spare registration was consumed",
                    "Synthetic saved spare registration did not commit",
                ) {
                    Ok(document) => document,
                    Err(error) => return done(pending_fail(TabError(error), cleanup)),
                };
                let saved_document = document.clone();
                editors.load_saved_document(
                    document,
                    Box::new(move |outcome| match outcome {
                        Ok(outcome) => prior.begin(Box::new(move |retired| match retired {
                            Ok(()) => done(Ok(ViewCreationReady {
                                view: SavedViewLoaded {
                                    document: saved_document,
                                    outcome,
                                },
                                cleanup,
                                closure: ready_binding.closure.clone(),
                                reservation: NativeBrowserBinding {
                                    registration: NativeBrowserRegistration::Registered(original),
                                    ..ready_binding
                                },
                            })),
                            Err(error) => done(pending_fail(TabError(error), cleanup)),
                        })),
                        Err(error) => done(pending_fail(TabError(error.message), cleanup)),
                    }),
                );
            },
        );
        Ok(PreparedSavedView {
            target: successor_target,
            binding: s.proposed,
            spare_actor: Some(s.successor_actor),
            start,
        })
    }
}

struct ProbeDocsDisposal {
    fake: Fake,
    core: Arc<dyn Thread>,
    effects: OwnedEffectsHost,
    origin: NativeRequestOwner,
    participants: Vec<NativeRequestOwner>,
    target: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    running: std::cell::Cell<bool>,
    closed: std::cell::Cell<bool>,
}

impl super::activation::DocsDisposalOperation for ProbeDocsDisposal {
    fn run(self: Rc<Self>, done: Box<dyn FnOnce(Result<super::activation::DocsDisposal, String>)>) {
        if self.closed.get() || self.running.replace(true) {
            return done(Err("synthetic disposal is already running or closed".into()));
        }
        let view = self.target.view;
        let generation = self
            .target
            .context
            .renderer()
            .expect("captured disposal renderer")
            .clone();
        let fake = self.fake.clone();
        let completion = self.clone();
        let reply = crate::home_files::back_to_core(
            self.core.clone(),
            move |result: Result<(), String>| {
                completion.running.set(false);
                if result.is_ok() {
                    completion.closed.set(true);
                }
                done(result.and_then(|()| {
                    super::activation::DocsDisposal::closed(completion.target.clone())
                }));
            },
        );
        self.effects.post_ui_owned_many(
            self.origin.clone(),
            self.participants.clone(),
            self.cancel.clone(),
            self.pending.clone(),
            Box::new(move || {
                let mut world = fake.w();
                if world.view(view.0).destroyed {
                    return Err("synthetic disposal target was already closed".into());
                }
                if world.fails("disposeDocs") {
                    return Err("synthetic document disposal failed".into());
                }
                world.log(vec![json!("teardownDocsRenderer"), json!(view.0)]);
                world.log(vec![json!("close"), json!(view.0)]);
                world.view(view.0).destroyed = true;
                world.log(vec![json!("releaseClosedRenderer"), json!(view.0)]);
                drop(world);
                generation.revoke();
                Ok(())
            }),
            reply,
        );
    }
}

fn pending_fail<T>(error: TabError, cleanup: ViewCreationCleanup) -> ViewCreationResult<T> {
    Err(ViewCreationFailure {
        error,
        cleanup: ViewCreationCleanupState::Pending(cleanup),
    })
}

fn complete_fail<T>(error: TabError) -> ViewCreationResult<T> {
    Err(ViewCreationFailure {
        error,
        cleanup: ViewCreationCleanupState::Complete,
    })
}

#[derive(Clone)]
enum SavedPubAuth {
    Owned(NativeRequestOwner),
    Existing(NativeSaveDestination),
    SavedDocument(NativeSavedDocument),
    Recovery {
        receipt: RecoverySeedReceipt,
        receiver: NativeRequestOwner,
    },
}

#[derive(Clone)]
struct SavedPubGate {
    auth: SavedPubAuth,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
}

impl SavedPubGate {
    fn extra(&self) -> Vec<&CancelToken> {
        self.additional.iter().collect()
    }

    fn check(&self) -> Result<(), String> {
        let extra = self.extra();
        let (p, c, q) = (&self.participants, &self.cancel, &self.pending);
        match &self.auth {
            SavedPubAuth::Owned(origin) => {
                self.effects
                    .with_owned_effect_many_extra(origin, p, c, q, &extra, &mut || Ok(()))
            }
            SavedPubAuth::Existing(dest) => self.effects.with_existing_document_destination_effect(
                dest,
                dest.path(),
                p,
                c,
                q,
                &extra,
                &mut || Ok(()),
            ),
            SavedPubAuth::SavedDocument(doc) => {
                self.effects
                    .with_native_saved_document_input(doc, p, c, q, &extra, &mut |_| Ok(()))
            }
            SavedPubAuth::Recovery { receipt, receiver } => self
                .effects
                .with_recovery_open_effect_many(receipt, receiver, &[], c, q, &mut || Ok(())),
        }
    }

    fn emit_or_check(&self, ack: &super::owned_saved::SavedTabAck) -> Result<(), String> {
        let Some(args) = ack.event_args() else {
            return self.check();
        };
        let extra = self.extra();
        let (p, c, q) = (&self.participants, &self.cancel, &self.pending);
        match &self.auth {
            SavedPubAuth::Owned(origin) => self.effects.emit_owned_many_extra(
                origin,
                p,
                p.len() - 1,
                c,
                q,
                &extra,
                "tabs:changed",
                args,
            ),
            SavedPubAuth::Existing(dest) => self.effects.emit_existing_document_save_many_extra(
                dest.binding(),
                p,
                p.len() - 1,
                c,
                q,
                &extra,
                "tabs:changed",
                args,
            ),
            SavedPubAuth::SavedDocument(doc) => {
                let Some(shell) = ack.shell else {
                    return self.check();
                };
                let idx = p
                    .iter()
                    .position(|o| o.view == shell.view)
                    .ok_or("Synthetic saved event recipient unavailable")?;
                self.effects.emit_native_saved_document_input(
                    doc,
                    p,
                    idx,
                    c,
                    q,
                    &extra,
                    "tabs:changed",
                    args,
                )
            }
            SavedPubAuth::Recovery { receipt, receiver } => self.effects.emit_recovery_open_many(
                receipt,
                receiver,
                std::slice::from_ref(receiver),
                0,
                c,
                q,
                "tabs:changed",
                args,
            ),
        }
    }

    fn post_title(
        &self,
        reservation: WindowReservation,
        title: String,
        done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        let task = Box::new(move || reservation.set_title(&title));
        let (p, c, q, a) = (
            self.participants.clone(),
            self.cancel.clone(),
            self.pending.clone(),
            self.additional.clone(),
        );
        match &self.auth {
            SavedPubAuth::Owned(origin) => {
                self.effects
                    .post_ui_owned_many_extra(origin.clone(), p, c, q, a, task, done)
            }
            SavedPubAuth::Existing(dest) => self.effects.post_ui_existing_document_save_extra(
                dest.binding().clone(),
                p,
                c,
                q,
                a,
                task,
                done,
            ),
            SavedPubAuth::SavedDocument(doc) => self.effects.post_ui_native_saved_document_input(
                doc.clone(),
                p,
                c,
                q,
                a,
                task,
                done,
            ),
            SavedPubAuth::Recovery { .. } => done(Ok(())),
        }
    }
}

impl Hooks {
    fn log(&self, name: &str, args: Vec<Value>) {
        let mut line = vec![Value::from(name)];
        line.extend(args);
        self.0.w().log(line);
    }
    fn effects(&self, missing: &str) -> Result<OwnedEffectsHost, String> {
        self.1
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| missing.to_owned())
    }
    fn diagram_refusal_for(&self, path: &str) -> Option<String> {
        let world = self.0.w();
        world.case["refuse"]
            .as_array()
            .and_then(|refused| {
                refused
                    .iter()
                    .find(|item| item["path"].as_str() == Some(path))
            })
            .and_then(|item| item["reason"].as_str().map(str::to_owned))
    }
    fn run_native_open_file_effect<T>(
        &self,
        operation: &NativeInvocationOperation,
        expected: &NativeEditorCommand,
        require_path: Option<&str>,
        mismatch: &str,
        not_admitted: &str,
        mut action: impl FnMut() -> T,
    ) -> Result<T, String> {
        let matches_cmd = operation.is_root_native_command()
            && match (expected, require_path) {
                (NativeEditorCommand::OpenFile { path: selected, .. }, Some(path)) => {
                    selected == std::path::Path::new(path)
                }
                (NativeEditorCommand::OpenFile { .. }, None) => true,
                _ => false,
            };
        if !matches_cmd {
            return Err(mismatch.to_owned());
        }
        let effects = self.effects("Synthetic ownership service unavailable")?;
        let cancel = operation.cancel().clone();
        let mut out = None;
        effects.with_native_command_preparation_effect(
            operation,
            expected,
            &[],
            &cancel,
            &cancel,
            &mut || {
                out = Some(action());
                Ok(())
            },
        )?;
        out.ok_or_else(|| not_admitted.to_owned())
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare_saved_pub(
        &self,
        auth: SavedPubAuth,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
        capture_windows: bool,
    ) -> Result<super::owned_saved::SavedPublication, String> {
        let gate = SavedPubGate {
            auth,
            participants,
            cancel,
            pending,
            additional,
            effects,
        };
        gate.check()?;
        let windows = capture_windows.then(|| {
            self.0
                .w()
                .windows
                .iter()
                .map(|(id, window)| {
                    let id = WindowId(*id);
                    (id, WindowReservation::new(id, window.proof.clone()))
                })
                .collect::<HashMap<_, _>>()
        });
        let core = self.1.core.clone();
        let session_gate = gate.clone();
        Ok(super::owned_saved::SavedPublication {
            publish: Rc::new(move |ack, done| {
                if let Err(error) = gate.emit_or_check(&ack) {
                    return done(Err(error));
                }
                let Some(windows) = &windows else {
                    return done(Ok(()));
                };
                match ack.detached_title {
                    None => done(Ok(())),
                    Some((reservation, title)) => {
                        if !windows
                            .get(&reservation.window())
                            .is_some_and(|captured| captured.same_reservation(&reservation))
                        {
                            return done(Err("The synthetic detached window was replaced".into()));
                        }
                        let done = crate::home_files::back_to_core(core.clone(), done);
                        gate.post_title(reservation, title, done);
                    }
                }
            }),
            session: Box::new(move |_| {
                session_gate.check()?;
                Ok(shell_contract::hosts::SavedSessionReceipt::NoPublication)
            }),
        })
    }
    fn create_prepared(&self, name: &str, args: Vec<Value>, kind: TabKind) -> TabResult<ViewId> {
        let mut w = self.0.w();
        let mut line = vec![Value::from(name)];
        line.extend(args);
        w.log(line);
        if w.fails(name) {
            return Err(TabError("create failed".into()));
        }
        let view = w.make_view();
        w.kinds.insert(view.0, kind);
        Ok(view)
    }
    fn permit_step(
        &self,
        effects: &OwnedEffectsHost,
        action: ProbePermitAction,
        missing: &'static str,
    ) -> PreparedTabUiStep {
        let (effects, core, ui) = (effects.clone(), self.1.core.clone(), self.1.ui.clone());
        PreparedTabUiStep::new(Box::new(
            move |authority, participants, cancel, pending, permit, done| {
                let Some(permit) = permit else {
                    return done(Err(missing.into()));
                };
                Rc::new(ProbeCloseRetry {
                    ui,
                    core,
                    effects,
                    authority,
                    participants,
                    cancel,
                    pending,
                    action,
                    permit: RefCell::new(Some(permit)),
                })
                .start(done);
            },
        ))
    }
    #[allow(clippy::too_many_arguments)]
    fn post_activation_ui(
        &self,
        effects: OwnedEffectsHost,
        authority: TabActivationAuthority,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        done: TabUiDone,
        action: Box<dyn FnOnce() -> Result<(), String> + Send>,
    ) {
        let reply = crate::home_files::back_to_core(self.1.core.clone(), done);
        self.1.ui.post(Box::new(move || {
            reply(probe_activation_ui(
                &effects,
                &authority,
                &participants,
                &cancel,
                &pending,
                action,
            ));
        }));
    }
    #[allow(clippy::too_many_arguments)]
    fn with_docs_captured_many(
        &self,
        view: ViewId,
        origin: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        destination: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        not_admitted: &'static str,
        then: Then<bool>,
        mut body: impl FnMut(&mut World) -> Result<bool, IpcError>,
    ) {
        if destination.view != view {
            return then(Err(probe_saved_error("synthetic Docs owner mismatch")));
        }
        let effects = match self.effects("synthetic ownership service unavailable") {
            Ok(effects) => effects,
            Err(error) => return then(Err(probe_saved_error(error))),
        };
        participants.push(destination);
        let mut answer = None;
        let admitted =
            effects.with_owned_effect_many(&origin, &participants, &cancel, &pending, &mut || {
                answer = Some(body(&mut self.0.w()));
                Ok(())
            });
        then(match admitted {
            Err(message) => Err(probe_saved_error(message)),
            Ok(()) => answer.unwrap_or_else(|| Err(probe_saved_error(not_admitted))),
        });
    }

    fn commit_workbook_and_seed(
        &self,
        view: ViewId,
        workbook: Option<&str>,
        seed: Option<EditorSeed>,
        token: &Arc<()>,
    ) -> Option<Option<(EditorSeed, Option<Arc<()>>)>> {
        let mut world = self.0.w();
        if let Some(path) = workbook {
            world.log(vec![
                json!("queueWorkbookForView"),
                json!(view.0),
                json!(path),
            ]);
        }
        seed.map(|seed| {
            if let EditorSeed::DocsAi { new_blank, content } = &seed {
                for line in docs_ai_seed_logs(view, *new_blank, content) {
                    world.log(line);
                }
            }
            let prior = world.generated.insert(view, seed);
            let prior_token = world.generated_tokens.insert(view, token.clone());
            prior.map(|seed| (seed, prior_token))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn push_slot_rollback<T: 'static>(
        &self,
        rollback: &EditorSeedRollbackStore,
        kind: SlotKind<T>,
        view: ViewId,
        created: &RendererGeneration,
        reservation: &NativeClosureReservation,
        owner: &NativeBrowserOwner,
        token: Arc<()>,
        displaced: Option<(T, Option<Arc<()>>)>,
    ) {
        rollback.borrow_mut().push(ProbeSlotRollback::new(
            kind,
            self.0.clone(),
            view,
            created.clone(),
            reservation.clone(),
            owner.clone(),
            token,
            displaced,
        ));
    }

    fn run_owned_effect_many<T>(
        &self,
        origin: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        not_admitted: &str,
        mut body: impl FnMut() -> T,
    ) -> Result<T, String> {
        let effects = self.effects("Synthetic ownership service unavailable")?;
        let mut out = None;
        effects.with_owned_effect_many(origin, participants, cancel, pending, &mut || {
            out = Some(body());
            Ok(())
        })?;
        out.ok_or_else(|| not_admitted.to_owned())
    }
}

macro_rules! log_hook {
    ($($fn_name:ident ($($arg:ident : $ty:ty),*) => $log_name:literal [$($expr:expr),*];)*) => {
        $(
            fn $fn_name(&self, $($arg: $ty),*) {
                self.log($log_name, vec![$($expr),*]);
            }
        )*
    };
}

macro_rules! native_open_hook {
    ($($fn_name:ident ($($arg:ident : $ty:ty),* => $ret:ty, $req_path:expr, $mismatch:literal, $not_admitted:literal, |$s:ident| $body:expr);)*) => {
        $(
            fn $fn_name(
                &self,
                $($arg: $ty,)*
                operation: NativeInvocationOperation,
                expected: NativeEditorCommand,
                done: Box<dyn FnOnce(Result<$ret, String>)>,
            ) {
                let $s = self;
                done($s.run_native_open_file_effect(&operation, &expected, $req_path, $mismatch, $not_admitted, || $body));
            }
        )*
    };
}

macro_rules! owned_many_hook {
    ($($fn_name:ident ($($arg:ident : $ty:ty),* => $ret:ty, $not_admitted:literal, |$s:ident| $body:expr);)*) => {
        $(
            fn $fn_name(
                &self,
                $($arg: $ty,)*
                origin: NativeRequestOwner,
                participants: Vec<NativeRequestOwner>,
                cancel: CancelToken,
                pending: CancelToken,
                done: Box<dyn FnOnce(Result<$ret, String>)>,
            ) {
                let $s = self;
                done($s.run_owned_effect_many(&origin, &participants, &cancel, &pending, $not_admitted, || $body));
            }
        )*
    };
}

macro_rules! no_probe_opener {
    ($($fn_name:ident ($t3:ty, $ret:ty);)*) => {
        $(
            fn $fn_name(&self, _: &Opener, _: &UnloadedTabOpenContext, _: $t3, done: Box<dyn FnOnce(Result<$ret, String>)>) {
                done(Err("no opener in the probe".into()));
            }
        )*
    };
    (with_tokens $($fn_name:ident ($t3:ty, $ret:ty);)*) => {
        $(
            fn $fn_name(&self, _: &Opener, _: &UnloadedTabOpenContext, _: $t3, _: CancelToken, _: CancelToken, done: Box<dyn FnOnce(Result<$ret, String>)>) {
                done(Err("no opener in the probe".into()));
            }
        )*
    };
}

#[derive(Clone)]
struct ActivationPubCtx {
    events: Arc<SyntheticOwnedEffects>,
    revision: SplitMemoryRevision,
    effects: OwnedEffectsHost,
    origin: TabActivationAuthority,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
}

impl ActivationPubCtx {
    fn emit(
        &self,
        target: usize,
        channel: &'static str,
        args: Vec<shell_contract::IpcValue>,
    ) -> Result<(), String> {
        probe_activation_emit(
            self.events.as_ref(),
            &self.revision,
            &self.effects,
            &self.origin,
            &self.participants,
            target,
            &self.cancel,
            &self.pending,
            channel,
            args,
        )
    }
}

fn synthetic_created_effect<T>(
    source: &NativeRequestOwner,
    participants: &[NativeRequestOwner],
    created: &RendererGeneration,
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: impl FnOnce() -> T,
) -> TabResult<T> {
    let mut generations = vec![created];
    let mut pdf = Vec::new();
    let mut losses = Vec::new();
    for owner in std::iter::once(source).chain(participants) {
        generations.push(
            owner
                .context
                .renderer()
                .ok_or_else(|| TabError("Synthetic owner has no epoch".into()))?,
        );
        if let Some(document) = owner.context.document_lease() {
            generations.push(document);
        }
        if let Some(document) = owner.pdf_document() {
            pdf.push(document);
        }
        if let Some(revision) = owner.pdf_revision() {
            pdf.push(revision);
        }
        losses.push(
            owner
                .loss_token()
                .ok_or_else(|| TabError("Synthetic owner has no lifetime".into()))?,
        );
    }
    let mut tokens = vec![cancel, pending];
    tokens.extend(losses.iter());
    let mut generations = RendererGenerationGatePlan::from_generations(generations);
    let mut pdf = PdfDocumentGatePlan::new(&pdf);
    let mut tokens = CancelTokenGatePlan::from_tokens(tokens);
    generations
        .with_active(|| pdf.with_live(|| tokens.with_active(effect)))
        .flatten()
        .flatten()
        .ok_or_else(|| TabError("Synthetic created operation lost a captured owner".into()))
}

fn probe_activation_effect(
    effects: &OwnedEffectsHost,
    authority: &TabActivationAuthority,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    effect: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    authority.with_effect(effects, participants, cancel, pending, effect)
}

#[allow(clippy::too_many_arguments)]
fn probe_activation_emit(
    events: &synthetic::SyntheticOwnedEffects,
    revision: &SplitMemoryRevision,
    effects: &OwnedEffectsHost,
    authority: &TabActivationAuthority,
    participants: &[NativeRequestOwner],
    target: usize,
    cancel: &CancelToken,
    pending: &CancelToken,
    channel: &'static str,
    args: Vec<shell_contract::IpcValue>,
) -> Result<(), String> {
    let recipient = participants
        .get(target)
        .ok_or("Synthetic event recipient unavailable")?;
    let mut event = events.prepare_event(recipient, channel, args)?;
    probe_activation_effect(
        effects,
        authority,
        participants,
        cancel,
        pending,
        &mut || {
            revision
                .with_current_commit(|| event.enqueue())
                .ok_or("Synthetic split state was superseded")?
        },
    )?;
    event.drain();
    Ok(())
}

fn probe_activation_ui(
    effects: &OwnedEffectsHost,
    authority: &TabActivationAuthority,
    participants: &[NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    action: Box<dyn FnOnce() -> Result<(), String> + Send>,
) -> Result<(), String> {
    let mut action = Some(action);
    let mut accepted = None;
    probe_activation_effect(
        effects,
        authority,
        participants,
        cancel,
        pending,
        &mut || {
            accepted = action.take();
            Ok(())
        },
    )?;
    accepted.ok_or("Synthetic activation action was not admitted")?()
}

#[derive(Clone)]
enum ProbePermitAction {
    Remove {
        fake: Fake,
        window: WindowId,
        view: ViewId,
        reservation: NativeClosureReservation,
        owner: NativeBrowserOwner,
    },
    Close(Arc<dyn NativeBrowserCloseProducer>),
}

struct ProbeCloseRetry {
    ui: Arc<dyn Thread>,
    core: Arc<dyn Thread>,
    effects: OwnedEffectsHost,
    authority: TabActivationAuthority,
    participants: Arc<[NativeRequestOwner]>,
    cancel: CancelToken,
    pending: CancelToken,
    action: ProbePermitAction,
    permit: std::cell::RefCell<Option<NativeBrowserClosePermit>>,
}

impl ProbeCloseRetry {
    fn start(self: Rc<Self>, done: TabUiStepDone) {
        let permit = self.permit.borrow_mut().take();
        let Some(permit) = permit else {
            return done(Err("The synthetic close permit is already in flight".into()));
        };
        let state = self.clone();
        let reply = crate::home_files::back_to_core(
            self.core.clone(),
            move |result: Result<
                Option<NativeBrowserClosePermit>,
                (String, NativeBrowserClosePermit),
            >| {
                match result {
                    Ok(Some(permit)) => done(Ok(TabUiStepOutcome::AppliedWithClosePermit(permit))),
                    Ok(None) => done(Ok(TabUiStepOutcome::Applied)),
                    Err((error, permit)) => {
                        *state.permit.borrow_mut() = Some(permit);
                        let retry_state = state.clone();
                        let retry = Rc::new(move |done| retry_state.clone().start(done));
                        done(Ok(TabUiStepOutcome::CommittedCleanupPending {
                            error,
                            retry,
                        }));
                    }
                }
            },
        );
        let effects = self.effects.clone();
        let authority = self.authority.clone();
        let participants = self.participants.clone();
        let cancel = self.cancel.clone();
        let pending = self.pending.clone();
        let action = self.action.clone();
        self.ui.post(Box::new(move || {
            let admission = probe_activation_effect(
                &effects,
                &authority,
                &participants,
                &cancel,
                &pending,
                &mut || Ok(()),
            );
            let result = match admission {
                Ok(()) => match action {
                    ProbePermitAction::Close(producer) => {
                        producer.dispatch_close(permit).map(|_| None)
                    }
                    ProbePermitAction::Remove {
                        fake,
                        window,
                        view,
                        reservation,
                        owner,
                    } => {
                        let mut permit = permit;
                        match permit.with_closing(|transition| {
                            if !transition.matches(&reservation)
                                || !transition.matches_owner(&owner)
                            {
                                return Err(
                                    "The synthetic removal permit belongs to another browser"
                                        .into(),
                                );
                            }
                            fake.remove_child_view(window, view);
                            Ok(())
                        }) {
                            Ok(()) => Ok(Some(permit)),
                            Err(error) => Err((error, permit)),
                        }
                    }
                },
                Err(error) => Err((error, permit)),
            };
            reply(result);
        }));
    }
}

impl TabHooks for Hooks {
    fn cleanup_lifetime(&self) -> CancelToken {
        self.0.w().cleanup_lifetime.clone()
    }
    fn register_generated_path_task(
        &self,
        task: std::sync::Arc<dyn shell_contract::hosts::GeneratedPathPending>,
    ) -> Result<Box<dyn shell_contract::hosts::GeneratedCleanupRegistration>, String> {
        self.1
            .hosts
            .get::<std::sync::Arc<synthetic::SyntheticGeneratedCleanupRegistry>>()
            .ok_or_else(|| "The synthetic generated cleanup registry is unavailable".to_owned())?
            .register(task)
    }
    fn capture_generated_retry_prompt(
        &self,
        shell: ShellWindow,
        owner: NativeRequestOwner,
        output: ContractSavedPublication,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
    ) -> Result<Rc<dyn super::host::CapturedGeneratedRetryPrompt>, String> {
        if owner.view != shell.view {
            return Err("The synthetic retry owner does not match its shell".into());
        }
        let effects = self.effects("Synthetic retry authority unavailable")?;
        participants.push(owner);
        let extra: Vec<_> = additional.iter().collect();
        let mut captured = None;
        output.with_effect(
            effects.as_ref(),
            &participants,
            &cancel,
            &pending,
            &extra,
            &mut || {
                let world = self.0.w();
                if world.shell.view != shell.view || world.shell.window != shell.window {
                    return Err("The synthetic retry shell changed".into());
                }
                let window = world
                    .windows
                    .get(&shell.window.0)
                    .filter(|window| !window.destroyed)
                    .ok_or("The synthetic retry parent is unavailable")?;
                captured = Some(window.proof.clone());
                Ok(())
            },
        )?;
        Ok(Rc::new(ProbeGeneratedRetryPrompt {
            fake: self.0.clone(),
            services: self.1.clone(),
            shell,
            window: captured.ok_or("The synthetic retry parent was not captured")?,
            output,
            participants,
            cancel,
            pending,
            additional,
        }))
    }
    fn capture_saved_shell(
        &self,
        shell: ShellWindow,
        owner: NativeRequestOwner,
    ) -> Result<Rc<dyn super::host::CapturedSavedShell>, String> {
        if owner.view != shell.view {
            return Err("Synthetic saved shell owner does not match".into());
        }
        let effects = self.effects("Synthetic saved shell authority unavailable")?;
        let loss = owner
            .loss_token()
            .ok_or("Synthetic saved shell lifetime unavailable")?;
        let mut captured = None;
        effects.with_owned_effect(&owner, &owner, &loss, &loss, &mut || {
            let world = self.0.w();
            if world.shell != shell {
                return Err("Synthetic saved shell changed".into());
            }
            captured = Some(
                world
                    .windows
                    .get(&shell.window.0)
                    .filter(|window| !window.destroyed)
                    .ok_or("Synthetic saved shell window unavailable")?
                    .proof
                    .clone(),
            );
            Ok(())
        })?;
        Ok(Rc::new(ProbeCapturedSavedShell {
            fake: self.0.clone(),
            services: self.1.clone(),
            shell,
            owner,
            window: captured.ok_or("Synthetic saved shell window was not captured")?,
        }))
    }
    fn prepare_activation_ui(
        &self,
        shell: ShellWindow,
        shell_owner: &NativeRequestOwner,
        target: Option<ViewId>,
        effects: &[main_core::shell::tab_manager::TabActivationEffect<
            ViewId,
            RetainedSpareBinding,
        >],
    ) -> Result<super::activation::PreparedTabUiBatch, String> {
        use main_core::shell::tab_manager::TabActivationEffect;
        let owners = self.effects("synthetic ownership service unavailable")?;
        let capture = |view: ViewId| {
            let generation = self
                .1
                .views
                .renderer_generation(view)
                .ok_or("synthetic activation view unavailable")?;
            owners.capture_owner(view, &generation)
        };
        let generation = shell_owner
            .context
            .renderer()
            .ok_or("synthetic activation shell generation unavailable")?;
        if shell_owner.view != shell.view
            || self
                .1
                .views
                .sender_of(shell.view)
                .is_none_or(|sender| sender.window != shell.window)
            || !self
                .1
                .views
                .renderer_generation(shell.view)
                .is_some_and(|current| current.same_generation(generation))
            || self.0.view_destroyed(shell.view)
        {
            return Err("synthetic activation shell unavailable".into());
        }
        let loss = shell_owner
            .loss_token()
            .ok_or("synthetic activation shell lifetime unavailable")?;
        owners.with_owned_effect(shell_owner, shell_owner, &loss, &loss, &mut || Ok(()))?;
        let shell_owner = shell_owner.clone();
        let mut participants = Vec::new();
        for effect in effects {
            if let Some(view) = effect.view().copied()
                && view != shell.view
                && !participants
                    .iter()
                    .any(|owner: &NativeRequestOwner| owner.view == view)
            {
                match effect {
                    TabActivationEffect::RemoveChild(_, binding)
                    | TabActivationEffect::Close(_, binding) => {
                        if let NativeBrowserRegistration::Registered(owner) =
                            &binding.browser.registration
                        {
                            if owner.view != view {
                                return Err("The synthetic browser binding has another view".into());
                            }
                            participants.push(owner.clone());
                        }
                    }
                    _ => {
                        if self.0.view_destroyed(view) {
                            return Err("synthetic activation view destroyed".into());
                        }
                        participants.push(capture(view)?);
                    }
                }
            }
        }
        let mut steps = Vec::with_capacity(effects.len());
        for effect in effects {
            let fake = self.0.clone();
            let action: Option<Box<dyn FnOnce() -> Result<(), String> + Send>> = match effect {
                TabActivationEffect::Visible(view, visible) => {
                    let (view, visible) = (*view, *visible);
                    Some(Box::new(move || {
                        fake.view_set_visible(view, visible);
                        Ok(())
                    }))
                }
                TabActivationEffect::Bounds(view, bounds) => {
                    let (view, bounds) = (*view, *bounds);
                    Some(Box::new(move || {
                        fake.view_set_bounds(view, &bounds);
                        Ok(())
                    }))
                }
                TabActivationEffect::Focus(view) => {
                    let view = *view;
                    Some(Box::new(move || {
                        fake.view_focus(view);
                        Ok(())
                    }))
                }
                TabActivationEffect::FocusShell => Some(Box::new(move || {
                    fake.view_focus(shell.view);
                    Ok(())
                })),
                TabActivationEffect::Menu(kind) => {
                    let kind = *kind;
                    // TypeScript's applyMenuFor rebuilds the menu without a call of the world's log
                    Some(Box::new(move || {
                        fake.w().active_menu = Some((kind, target));
                        Ok(())
                    }))
                }
                TabActivationEffect::RemoveChild(view, binding) => {
                    let action = ProbePermitAction::Remove {
                        fake,
                        window: shell.window,
                        view: *view,
                        reservation: binding.browser.reservation.clone(),
                        owner: binding.browser.owner.clone(),
                    };
                    steps.push(Some(self.permit_step(
                        &owners,
                        action,
                        "The synthetic removal permit is unavailable",
                    )));
                    continue;
                }
                TabActivationEffect::Close(_, binding) => {
                    steps.push(Some(self.permit_step(
                        &owners,
                        ProbePermitAction::Close(binding.browser.producer.clone()),
                        "The synthetic close permit is unavailable",
                    )));
                    continue;
                }
                TabActivationEffect::SetSpareTimer(_)
                | TabActivationEffect::ClearSpareTimer
                | TabActivationEffect::ActiveDocs(_)
                | TabActivationEffect::ActiveSheets(_)
                | TabActivationEffect::ActiveSlides(_)
                | TabActivationEffect::Changed
                | TabActivationEffect::SplitChanged(_) => None,
            };
            steps.push(action.map(|action| {
                let effects = owners.clone();
                let core = self.1.core.clone();
                let ui = self.1.ui.clone();
                let fake = self.0.clone();
                PreparedTabUiStep::new(Box::new(
                    move |origin, participants, cancel, pending, permit, done| {
                        if permit.is_some() {
                            return done(Err("Unexpected synthetic close permit".into()));
                        }
                        let reply = crate::home_files::back_to_core(
                            core,
                            move |result: Result<(), String>| {
                                done(result.map(|()| TabUiStepOutcome::Applied))
                            },
                        );
                        ui.post(Box::new(move || {
                            let action = Box::new(move || {
                                if fake.w().fails("activationUi") {
                                    return Err("synthetic activation UI failed".into());
                                }
                                action()
                            });
                            reply(probe_activation_ui(
                                &effects,
                                &origin,
                                &participants,
                                &cancel,
                                &pending,
                                action,
                            ));
                        }));
                    },
                ))
            }));
        }
        Ok(super::activation::PreparedTabUiBatch {
            shell: shell_owner,
            participants,
            steps,
        })
    }

    fn prepare_docs_disposal_owned(
        &self,
        view: ViewId,
        origin: NativeRequestOwner,
        destination: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        target: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
    ) -> Result<Rc<dyn super::activation::DocsDisposalOperation>, String> {
        if target.view != view || self.0.view_destroyed(view) {
            return Err("synthetic disposal target unavailable".into());
        }
        target
            .context
            .renderer()
            .ok_or("synthetic disposal renderer unavailable")?;
        let effects = self.effects("synthetic ownership service unavailable")?;
        participants.push(destination);
        participants.push(target.clone());
        effects.with_owned_effect_many(
            &origin,
            &participants,
            &cancel,
            &pending,
            &mut || Ok(()),
        )?;
        Ok(Rc::new(ProbeDocsDisposal {
            fake: self.0.clone(),
            core: self.1.core.clone(),
            effects,
            origin,
            participants,
            target,
            cancel,
            pending,
            running: std::cell::Cell::new(false),
            closed: std::cell::Cell::new(false),
        }))
    }

    fn prepare_activation_publication_owned(
        &self,
        origin: TabActivationAuthority,
        shell: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        effects: OwnedEffectsHost,
        snapshot: super::activation::TabActivationPublicationSnapshot,
    ) -> Result<PreparedTabActivationPublication, String> {
        participants.push(shell);
        let shell_index = participants.len() - 1;
        probe_activation_effect(
            &effects,
            &origin,
            &participants,
            &cancel,
            &pending,
            &mut || Ok(()),
        )?;
        let mut recipients = Vec::new();
        for tab in &snapshot.changed.tabs {
            if let Some((_, view)) = snapshot.tab_views.iter().find(|(id, _)| id == &tab.id) {
                let index = participants
                    .iter()
                    .position(|owner| owner.view == *view)
                    .ok_or("probe tab owner unavailable")?;
                recipients.push((tab.id.clone(), index));
            }
        }
        let changed_args = vec![shell_contract::IpcValue::Array(
            snapshot
                .changed
                .tabs
                .iter()
                .map(|tab| super::wire::to_ipc(&tab.to_value()))
                .collect(),
        )];
        let split_args = vec![
            snapshot
                .split
                .as_ref()
                .map_or(shell_contract::IpcValue::Null, |state| {
                    super::wire::to_ipc(&state.to_value())
                }),
        ];
        let split_state = snapshot.split.clone();
        let persisted = snapshot.split.as_ref().map(|state| state.to_value());
        let events = self
            .1
            .hosts
            .get::<Arc<SyntheticOwnedEffects>>()
            .cloned()
            .ok_or("synthetic event publication unavailable")?;
        let ctx = ActivationPubCtx {
            events,
            revision: snapshot.split_memory_revision,
            effects,
            origin,
            participants,
            cancel,
            pending,
        };
        let changed_ctx = ctx.clone();
        let changed = Box::new(move |done: TabUiStepDone| {
            done(
                changed_ctx
                    .emit(shell_index, "tabs:changed", changed_args)
                    .map(|()| TabUiStepOutcome::Applied),
            );
        });
        let split_ctx = ctx.clone();
        let split = Box::new(move |ratio_only: bool, done: TabUiStepDone| {
            let result = (|| -> Result<(), String> {
                if !ratio_only {
                    for (id, index) in &recipients {
                        let role = split_state.as_ref().and_then(|state| {
                            let pane = if id == &state.a_tab_id {
                                "a"
                            } else if id == &state.b_tab_id {
                                "b"
                            } else {
                                return None;
                            };
                            Some(if state.focus.as_str() == pane {
                                "focus"
                            } else {
                                "secondary"
                            })
                        });
                        split_ctx.emit(
                            *index,
                            "app:split-role-changed",
                            vec![role.map_or(shell_contract::IpcValue::Null, |role| {
                                shell_contract::IpcValue::String(role.into())
                            })],
                        )?;
                    }
                }
                split_ctx.emit(shell_index, "tabs:split-changed", split_args)
            })();
            done(result.map(|()| TabUiStepOutcome::Applied));
        });
        let log = self.0.clone();
        let persist_split = Box::new(move |done: TabUiStepDone| {
            let result = probe_activation_effect(
                &ctx.effects,
                &ctx.origin,
                &ctx.participants,
                &ctx.cancel,
                &ctx.pending,
                &mut || {
                    ctx.revision
                        .with_current_commit(|| {
                            log.w().log(vec![
                                json!("persistSplitMemory"),
                                persisted.clone().unwrap_or(Value::Null),
                            ])
                        })
                        .ok_or("split memory was superseded")?;
                    Ok(())
                },
            );
            done(result.map(|()| TabUiStepOutcome::Applied));
        });
        Ok(PreparedTabActivationPublication {
            changed,
            split,
            persist_split,
        })
    }
    fn create_html_present_view(
        &self,
        owner: i64,
        title: &str,
        done: Box<dyn FnOnce(ViewCreationResult<ViewId>)>,
    ) {
        let (name, args, kind) = create_call(&ViewSpec::HtmlPresent { owner, title });
        done(fixture_creation(
            &self.0,
            self.create_prepared(name, args, kind)
                .map(|view| (view, view)),
        ));
    }
    fn create_spare_view_owned(
        &self,
        startup: NativeInvocationOperation,
        shell: NativeRequestOwner,
        cleanup_token: CancelToken,
        rollback: EditorSeedRollbackStore,
        spare_actor: SpareActorSlot,
        done: Box<dyn FnOnce(ViewCreationResult<NativeInvocationDocument>)>,
    ) {
        use shell_contract::ipc::NativeEditorCommand;
        let (issuer, startup_error) = {
            let world = self.0.w();
            (world.startup_issuer.clone(), world.startup_error.clone())
        };
        if let Some(error) = startup_error {
            return done(fixture_creation(&self.0, Err(TabError(error))));
        }
        let Some(issuer) = issuer else {
            return done(fixture_creation(
                &self.0,
                Err(TabError("Synthetic startup issuer unavailable".into())),
            ));
        };
        let command = NativeEditorCommand::NewDocument {
            surface: Surface::Sheets,
            directory: None,
        };
        let child =
            match issuer.issue_command_child(&startup, command.clone(), cleanup_token.clone()) {
                Ok(child) => child,
                Err(error) => return done(fixture_creation(&self.0, Err(TabError(error)))),
            };
        let effects = match self.effects("Synthetic ownership unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(complete_fail(TabError(error))),
        };
        let created = RendererGeneration::new();
        let pending = CancelToken::default();
        let mut view = None;
        let mut actor_token = None;
        let (name, args, kind) = create_call(&ViewSpec::Sheets {
            opening_workbook: None,
        });
        let admitted = effects.with_startup_command_creation_effect(
            &startup,
            &shell,
            &child,
            &command,
            &created,
            &[],
            &cleanup_token,
            &pending,
            &mut || {
                let made = self
                    .create_prepared(name, args.clone(), kind)
                    .map_err(|error| error.0)?;
                let closure = fixture_reserve(&self.0, made, created.clone());
                actor_token = Some(fixture_install_epoch(
                    &self.0,
                    made,
                    &created,
                    &closure.reservation,
                    &closure.owner,
                    &rollback,
                ));
                view = Some(made);
                Ok(())
            },
        );
        let Some(view) = view else {
            return done(fixture_creation(
                &self.0,
                Err(TabError(admitted.err().unwrap_or_else(|| {
                    "Synthetic spare creation did not run".into()
                }))),
            ));
        };
        let cleanup = fixture_revoking_cleanup(&self.0, view, &created);
        if let Err(error) = admitted {
            return done(pending_fail(TabError(error), cleanup));
        }
        let Some(token) = actor_token else {
            return done(pending_fail(
                TabError("Synthetic spare actor registration did not complete".into()),
                cleanup,
            ));
        };
        let browser = fixture_close_state(&self.0, view);
        let owner = browser.owner.clone();
        let actor: Rc<dyn SpareActor> = Rc::new(ProbeSpareActor {
            fake: self.0.clone(),
            view,
            reservation: browser.reservation.clone(),
            epoch: created.clone(),
            token,
            owner: Rc::new(std::cell::RefCell::new(Some(owner.clone()))),
            state: Rc::new(std::cell::RefCell::new(ProbeSpareState {
                owner,
                closing: false,
            })),
        });
        *spare_actor.borrow_mut() = Some(actor);
        let registered = (|| {
            let owner = fixture_register_owner(&self.0, view, &created, Surface::Sheets)?;
            let target = child.reserve_target(view, created.clone())?;
            synthetic::register_native_invocation_fixture(&target, owner)
        })();
        let document = match registered {
            Ok(document) => document,
            Err(error) => return done(pending_fail(TabError(error), cleanup)),
        };
        let fake = self.0.clone();
        let ui_fake = fake.clone();
        let ui_document = document.clone();
        let ui_startup = startup.clone();
        let ui_shell = shell.clone();
        let shell_window = self.0.w().shell.window;
        let finish = crate::home_files::back_to_core(
            self.1.core.clone(),
            Box::new(move |result: Result<(), String>| match result {
                Ok(()) => {
                    let owner = document.owner().clone();
                    done(Ok(registered_ready(&fake, view, document, owner, cleanup)));
                }
                Err(error) => done(pending_fail(TabError(error), cleanup)),
            }),
        );
        self.1.ui.post(Box::new(move || {
            let result = effects.with_startup_command_target_effect(
                &ui_startup,
                &ui_shell,
                &child,
                &command,
                &ui_document,
                ui_document.owner(),
                &[],
                &cleanup_token,
                &pending,
                &mut || {
                    if ui_fake.view_destroyed(view) {
                        return Err("The synthetic spare was closed before attachment".into());
                    }
                    ui_fake.add_child_view(shell_window, view);
                    Ok(())
                },
            );
            finish(result);
        }));
    }
    fn prepare_view_native_command(
        &self,
        spec: &ViewSpec<'_>,
        operation: NativeInvocationOperation,
        _rollback: EditorSeedRollbackStore,
        initialize: EditorInitializer,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
    ) -> TabResult<(
        RendererGeneration,
        Box<dyn FnOnce(Box<dyn FnOnce(ViewCreationResult<NativeInvocationDocument>)>)>,
    )> {
        let expected = match operation.selection() {
            NativeInvocationSelection::NativeCommand(command)
                if fixture_command_matches(spec, command) =>
            {
                command.clone()
            }
            _ => {
                return Err(TabError(
                    "Synthetic native command does not match the view".into(),
                ));
            }
        };
        let (name, args, kind) = create_call(spec);
        let hooks = Hooks(self.0.clone(), self.1.clone());
        let created = RendererGeneration::new();
        let generation = created.clone();
        Ok((
            created,
            Box::new(move |done| {
                done(fixture_native_command(
                    &hooks.0,
                    &operation,
                    &expected,
                    &generation,
                    &participants,
                    &cancel,
                    &pending,
                    || hooks.create_prepared(name, args, kind),
                    initialize,
                ));
            }),
        ))
    }
    fn prepare_view_owned(
        &self,
        spec: &ViewSpec<'_>,
        _rollback: EditorSeedRollbackStore,
        initialize: EditorInitializer,
    ) -> TabResult<(
        RendererGeneration,
        Box<
            dyn FnOnce(
                NativeRequestOwner,
                CancelToken,
                CancelToken,
                Box<dyn FnOnce(ViewCreationResult<NativeRequestOwner>)>,
            ),
        >,
    )> {
        let (name, args, kind) = create_call(spec);
        let hooks = Hooks(self.0.clone(), self.1.clone());
        let created = RendererGeneration::new();
        let generation = created.clone();
        Ok((
            created,
            Box::new(move |owner, cancel, pending, then| {
                let made =
                    synthetic_created_effect(&owner, &[], &generation, &cancel, &pending, || {
                        hooks.create_prepared(name, args, kind)
                    });
                let view = match made.and_then(|result| result) {
                    Ok(view) => view,
                    Err(error) => return then(fixture_creation(&hooks.0, Err(error))),
                };
                let closure = fixture_reserve(&hooks.0, view, generation.clone());
                let cleanup = fixture_revoking_cleanup(&hooks.0, view, &generation);
                // the shell adopts the browser's first owner under the request's
                // authority before it initializes the editor
                let adopted =
                    synthetic_created_effect(&owner, &[], &generation, &cancel, &pending, || {
                        closure
                            .reservation
                            .with_initial_owner(&closure.owner, |_| Ok(()))
                    })
                    .and_then(|result| result.map_err(TabError))
                    .and_then(|()| {
                        initialize(view, &generation, &closure.reservation, &closure.owner)
                    });
                if let Err(error) = adopted {
                    return then(pending_fail(error, cleanup));
                }
                let captured =
                    fixture_register_owner(&hooks.0, view, &generation, fixture_surface(kind))
                        .and_then(|target| {
                            synthetic::admit_many(
                                &owner,
                                std::slice::from_ref(&target),
                                &cancel,
                                &pending,
                                || target.clone(),
                            )
                        });
                match captured {
                    Ok(target) => {
                        let registered = target.clone();
                        then(Ok(registered_ready(
                            &hooks.0, view, target, registered, cleanup,
                        )))
                    }
                    Err(error) => then(pending_fail(TabError(error), cleanup)),
                }
            }),
        ))
    }
    fn prepare_generated_view_owned(
        &self,
        spec: &ViewSpec<'_>,
        source: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        seed: Option<EditorSeed>,
        placement: Option<Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
        rollback: EditorSeedRollbackStore,
    ) -> TabResult<PreparedGeneratedView> {
        use super::host::SpareSeedPlan;
        let (name, args, kind) = create_call(spec);
        let (view, created, closure, mut unstarted, ready) = reserve_fresh_view(&self.0);
        let mut seed_plan = prepare_probe_seed(
            &self.0,
            view,
            &created,
            &closure.reservation,
            seed,
            placement,
            None,
            &rollback,
        )?;
        let epoch_token = Arc::new(());
        {
            let mut world = self.0.w();
            world
                .kinds
                .try_reserve(1)
                .map_err(|error| TabError(error.to_string()))?;
            world
                .generated_epochs
                .try_reserve(1)
                .map_err(|error| TabError(error.to_string()))?;
            world
                .generated_epoch_tokens
                .try_reserve(1)
                .map_err(|error| TabError(error.to_string()))?;
        }
        rollback
            .borrow_mut()
            .try_reserve(1)
            .map_err(|error| TabError(error.to_string()))?;
        let epoch_receipt = ProbeSlotRollback::new(
            EPOCH_SLOT,
            self.0.clone(),
            view,
            created.clone(),
            closure.reservation.clone(),
            closure.owner.clone(),
            epoch_token.clone(),
            None,
        );
        let binding = ready.reservation.clone();
        let gate = Arc::new(FixturePreclose::default());
        let start_gate = gate.clone();
        let close = fixture_cleanup(&self.0, view);
        let installer: GeneratedPrecloseInstaller =
            Box::new(move |barrier, failure| gate.install(close, barrier, failure));
        let fake = self.0.clone();
        let generation = created.clone();
        let start = Box::new(
            move |adopt: GeneratedManagerAdoption,
                  register: GeneratedManagerRegistration,
                  cleanup: ViewCreationCleanup,
                  done: Box<dyn FnOnce(ViewCreationResult<GeneratedViewCommit>)>| {
                let cleanup = gated_cleanup(start_gate, cleanup);
                let unstarted = &mut unstarted;
                unstarted.armed = false;
                let mut adoption = Some(adopt);
                let mut epoch_committed = false;
                let result = synthetic_created_effect(
                    &source,
                    &participants,
                    &generation,
                    &cancel,
                    &pending,
                    || {
                        closure
                            .reservation
                            .with_initial_owner(&closure.owner, |transition| {
                                {
                                    let world = fake.w();
                                    if world.kinds.contains_key(&view.0)
                                        || world.generated_epochs.contains_key(&view)
                                        || !world
                                            .closures
                                            .get(&view)
                                            .is_some_and(|current| Arc::ptr_eq(current, &closure))
                                    {
                                        return Err(
                                            "Synthetic generated reservation changed".into()
                                        );
                                    }
                                }
                                let mut actor = |next: &mut dyn FnMut() -> Result<(), String>| {
                                    seed_plan.with_validated(
                                        transition,
                                        &closure.owner,
                                        &mut || {
                                            next()?;
                                            let mut world = fake.w();
                                            world.kinds.insert(view.0, kind);
                                            world.generated_epochs.insert(view, generation.clone());
                                            world
                                                .generated_epoch_tokens
                                                .insert(view, epoch_token.clone());
                                            epoch_committed = true;
                                            Ok(())
                                        },
                                    )
                                };
                                adoption
                                    .take()
                                    .ok_or("Synthetic generated adoption was consumed")?(
                                    transition,
                                    &closure.owner,
                                    &mut actor,
                                )
                            })
                    },
                )
                .and_then(|result| result.map_err(TabError));
                if epoch_committed {
                    rollback.borrow_mut().push(epoch_receipt);
                }
                let seeded = if seed_plan.committed {
                    seed_plan.after_commit(&cancel).map_err(TabError)
                } else {
                    Ok(())
                };
                let finish_generated =
                    || -> TabResult<(NativeRequestOwner, GeneratedViewCommit)> {
                        result.and(seeded)?;
                        {
                            let world = fake.w();
                            let mut line = vec![Value::from(name)];
                            line.extend(args);
                            world.log(line);
                            if world.fails(name) || world.fails("loadGeneratedView") {
                                return Err(TabError("Synthetic generated load failed".into()));
                            }
                            world.log(vec![json!("loadGeneratedView"), json!(view.0)]);
                        }
                        let target =
                            fixture_register_owner(&fake, view, &generation, fixture_surface(kind))
                                .and_then(|t| {
                                    synthetic::admit_many(
                                        &source,
                                        std::slice::from_ref(&t),
                                        &cancel,
                                        &pending,
                                        || t.clone(),
                                    )
                                })
                                .map_err(TabError)?;
                        let target = register_generated_target(
                            &source,
                            std::slice::from_ref(&target),
                            &generation,
                            &cancel,
                            &pending,
                            &closure.reservation,
                            &closure.owner,
                            &target,
                            register,
                            "Synthetic generated registration was not published",
                        )?;
                        let commit = GeneratedViewCommit::loaded(target.clone(), generation)?;
                        Ok((target, commit))
                    };
                match finish_generated() {
                    Ok((target, commit)) => {
                        let mut reservation = ready.reservation;
                        reservation.registration = NativeBrowserRegistration::Registered(target);
                        done(Ok(ViewCreationReady {
                            view: commit,
                            cleanup,
                            closure: ready.closure,
                            reservation,
                        }));
                    }
                    Err(error) => done(pending_fail(error, cleanup)),
                }
            },
        );
        Ok(PreparedGeneratedView {
            view,
            created,
            binding,
            spare_actor: None,
            installer,
            start,
        })
    }
    fn prepare_initialized_spare_owned(
        &self,
        view: ViewId,
        expected: &RendererGeneration,
        binding: RetainedSpareBinding,
        source: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        seed: Option<EditorSeed>,
        placement: Option<Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
        rollback: EditorSeedRollbackStore,
    ) -> TabResult<PreparedGeneratedView> {
        use super::host::SpareSeedPlan;
        let target = match &binding.browser.registration {
            NativeBrowserRegistration::Registered(owner)
                if owner.view == view
                    && owner
                        .context
                        .renderer()
                        .is_some_and(|renderer| renderer.same_generation(expected)) =>
            {
                owner.clone()
            }
            _ => return Err(TabError("Synthetic spare registration changed".into())),
        };
        let PreparedProbeSpare {
            closure,
            mut transfer,
            successor_actor,
            successor_receipt,
            replacement,
            proposed,
            prior,
            ..
        } = prepare_probe_spare(
            &self.0,
            view,
            expected,
            &binding,
            &rollback,
            "Synthetic spare reservation unavailable",
            "Synthetic spare actor unavailable",
        )?;
        let successor = replacement.successor().clone();
        let mut seed_plan = prepare_probe_seed(
            &self.0,
            view,
            expected,
            &closure.reservation,
            seed,
            placement,
            None,
            &rollback,
        )?;
        let gate = Arc::new(FixturePreclose::default());
        let close = fixture_cleanup_for(&self.0, view, successor.clone());
        let installer: GeneratedPrecloseInstaller =
            Box::new(move |barrier, failure| gate.install(close, barrier, failure));
        let created = expected.clone();
        let generation = created.clone();
        let ready_binding = proposed.clone();
        participants.push(target.clone());
        let start = Box::new(
            move |adopt: GeneratedManagerAdoption,
                  register: GeneratedManagerRegistration,
                  cleanup: ViewCreationCleanup,
                  done: Box<dyn FnOnce(ViewCreationResult<GeneratedViewCommit>)>| {
                let mut adopt = Some(adopt);
                let result = synthetic_created_effect(
                    &source,
                    &participants,
                    &generation,
                    &cancel,
                    &pending,
                    || {
                        replacement.commit(|transition, next_owner| {
                            let mut actor = |next: &mut dyn FnMut() -> Result<(), String>| {
                                transfer.with_validated(transition, next_owner, &mut || {
                                    seed_plan.with_validated(transition, next_owner, next)
                                })
                            };
                            adopt
                                .take()
                                .ok_or("Synthetic spare adoption was consumed")?(
                                transition, next_owner, &mut actor,
                            )
                        })
                    },
                )
                .and_then(|result| result.map_err(TabError));
                let (_, proof, ()) = match result {
                    Ok(value) => value,
                    Err(error) => return done(complete_fail(error)),
                };
                prior.state.borrow_mut().proof = Some(proof);
                rollback.borrow_mut().push(prior.clone());
                rollback.borrow_mut().push(successor_receipt);
                let target = match register_generated_target(
                    &source,
                    &participants,
                    &generation,
                    &cancel,
                    &pending,
                    &closure.reservation,
                    &successor,
                    &target,
                    register,
                    "Synthetic spare registration was not published",
                ) {
                    Ok(target) => target,
                    Err(error) => return done(pending_fail(error, cleanup)),
                };
                if let Err(error) = seed_plan.after_commit(&cancel) {
                    return done(pending_fail(TabError(error), cleanup));
                }
                prior.begin(Box::new(move |retired| {
                    if let Err(error) = retired {
                        return done(pending_fail(TabError(error), cleanup));
                    }
                    match GeneratedViewCommit::loaded(target, generation) {
                        Ok(commit) => done(Ok(ViewCreationReady {
                            view: commit,
                            cleanup,
                            closure: ready_binding.closure.clone(),
                            reservation: ready_binding,
                        })),
                        Err(error) => done(pending_fail(error, cleanup)),
                    }
                }));
            },
        );
        Ok(PreparedGeneratedView {
            view,
            created,
            binding: proposed,
            spare_actor: Some(successor_actor),
            installer,
            start,
        })
    }
    fn commit_generated_seed_owned(
        &self,
        view: ViewId,
        seed: Option<EditorSeed>,
        placement: Option<Option<main_core::shell::projects::new_documents::NewDocumentPlacement>>,
        source: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        created: &RendererGeneration,
        reservation: &NativeClosureReservation,
        owner: &NativeBrowserOwner,
        rollback: &EditorSeedRollbackStore,
    ) -> TabResult<()> {
        let seed_token = seed.as_ref().map(|_| Arc::new(()));
        let placement_token = placement.as_ref().map(|_| Arc::new(()));
        let mut previous_seed = None;
        let mut previous_placement = None;
        synthetic_created_effect(source, participants, created, cancel, pending, || {
            let mut world = self.0.w();
            if !world
                .generated_epochs
                .get(&view)
                .is_some_and(|epoch| epoch.same_generation(created))
            {
                return Err(TabError(
                    "Synthetic generated transfer has another epoch".into(),
                ));
            }
            if let Some(placement) = placement {
                let token = placement_token.as_ref().expect("prepared placement token");
                let prior = world.generated_placements.insert(view, placement);
                let prior_token = world.generated_placement_tokens.insert(view, token.clone());
                previous_placement = prior.map(|placement| (placement, prior_token));
            }
            if let Some(seed) = seed {
                for line in seed_logs(view, &seed, true) {
                    world.log(line);
                }
                let token = seed_token.as_ref().expect("prepared seed token");
                let prior = world.generated.insert(view, seed);
                let prior_token = world.generated_tokens.insert(view, token.clone());
                previous_seed = prior.map(|seed| (seed, prior_token));
            }
            Ok(())
        })??;
        if let Some(token) = placement_token {
            self.push_slot_rollback(
                rollback,
                PLACEMENT_SLOT,
                view,
                created,
                reservation,
                owner,
                token,
                previous_placement,
            );
        }
        if let Some(token) = seed_token {
            self.push_slot_rollback(
                rollback,
                SEED_SLOT,
                view,
                created,
                reservation,
                owner,
                token,
                previous_seed,
            );
        }
        Ok(())
    }
    fn prepare_spare_editor_seed(
        &self,
        view: ViewId,
        seed: Option<EditorSeed>,
        _docs_open_path: Option<String>,
        workbook: Option<String>,
        new_blank: bool,
        target: &NativeRequestOwner,
        binding: &RetainedSpareBinding,
        rollback: &EditorSeedRollbackStore,
    ) -> TabResult<Box<dyn SpareSeedPlan>> {
        let created = target
            .context
            .renderer()
            .ok_or_else(|| TabError("Synthetic spare renderer unavailable".into()))?;
        if target.view != view
            || !binding.browser.reservation.matches(view, created)
            || !matches!(&binding.browser.registration, NativeBrowserRegistration::Registered(registered)
                if registered.view == view && registered.context.renderer().is_some_and(|generation| generation.same_generation(created)))
        {
            return Err(TabError("Synthetic spare seed target changed".into()));
        }
        let nudge = workbook.is_some();
        let mut plan = prepare_probe_seed(
            &self.0,
            view,
            created,
            &binding.browser.reservation,
            seed,
            None,
            workbook,
            rollback,
        )?;
        if new_blank {
            plan.logs.push(vec![json!("setSheetsNewBlank")]);
        }
        if nudge {
            plan.nudge_target = Some(target.clone());
        }
        Ok(Box::new(plan))
    }
    fn commit_editor_seed_owned(
        &self,
        view: ViewId,
        seed: Option<EditorSeed>,
        _docs_open_path: Option<String>,
        workbook: Option<String>,
        reused_target: Option<&NativeRequestOwner>,
        source: &NativeRequestOwner,
        rollback: &EditorSeedRollbackStore,
        created: &RendererGeneration,
        reservation: &NativeClosureReservation,
        owner: &NativeBrowserOwner,
        cancel: &CancelToken,
        pending: &CancelToken,
    ) -> TabResult<()> {
        let nudge = workbook.is_some() && reused_target.is_some();
        let token = Arc::new(());
        let displaced = synthetic_created_effect(source, &[], created, cancel, pending, || {
            self.commit_workbook_and_seed(view, workbook.as_deref(), seed, &token)
        })?;
        if let Some(displaced) = displaced {
            self.push_slot_rollback(
                rollback,
                SEED_SLOT,
                view,
                created,
                reservation,
                owner,
                token,
                displaced,
            );
        }
        if nudge {
            let target = reused_target
                .ok_or_else(|| TabError("Synthetic spare target is unavailable".into()))?;
            if target.view != view {
                return Err(TabError("Synthetic spare target changed".into()));
            }
            synthetic::admit_many(
                source,
                std::slice::from_ref(target),
                cancel,
                pending,
                || self.log("nudgeQueuedWorkbook", vec![json!(view.0)]),
            )
            .map_err(TabError)?;
        }
        Ok(())
    }
    fn commit_native_editor_seed(
        &self,
        operation: &NativeInvocationOperation,
        expected: &NativeEditorCommand,
        view: ViewId,
        seed: Option<EditorSeed>,
        docs_open_path: Option<String>,
        workbook: Option<String>,
        reused_target: Option<&NativeRequestOwner>,
        rollback: &EditorSeedRollbackStore,
        created: &RendererGeneration,
        reservation: &NativeClosureReservation,
        owner: &NativeBrowserOwner,
        cancel: &CancelToken,
        pending: &CancelToken,
    ) -> TabResult<()> {
        use shell_contract::ipc::NativeEditorCommand;
        if reused_target.is_some_and(|owner| {
            owner.view != view
                || owner
                    .context
                    .renderer()
                    .is_none_or(|generation| !generation.same_generation(created))
        }) {
            return Err(TabError("Synthetic spare target changed".into()));
        }
        match (expected, &seed) {
            (NativeEditorCommand::OpenFile { surface, path }, None) => {
                let selected = path
                    .to_str()
                    .ok_or_else(|| TabError("Selected path is not UTF-8".into()))?;
                let valid = match surface {
                    Surface::Docs => {
                        docs_open_path.as_deref() == Some(selected) && workbook.is_none()
                    }
                    Surface::Sheets => {
                        workbook.as_deref() == Some(selected) && docs_open_path.is_none()
                    }
                    _ => docs_open_path.is_none() && workbook.is_none(),
                };
                if !valid {
                    return Err(TabError("Synthetic native editor input changed".into()));
                }
            }
            (
                NativeEditorCommand::NewDocument {
                    surface: Surface::Docs,
                    ..
                },
                Some(EditorSeed::DocsAi {
                    new_blank: true,
                    content: None,
                }),
            ) if docs_open_path.is_none() && workbook.is_none() => {}
            (NativeEditorCommand::NewDocument { surface, .. }, None)
                if *surface != Surface::Docs && docs_open_path.is_none() && workbook.is_none() => {}
            _ => {
                return Err(TabError(
                    "Synthetic native seed does not match command".into(),
                ));
            }
        }
        let participants = reused_target.map(std::slice::from_ref).unwrap_or(&[]);
        let effects = self
            .effects("Synthetic owned effects are unavailable")
            .map_err(TabError)?;
        let nudge = workbook.is_some() && reused_target.is_some();
        let mut seed = seed;
        let token = Arc::new(());
        let mut displaced = None;
        effects
            .with_native_command_creation_effect(
                operation,
                expected,
                created,
                participants,
                cancel,
                pending,
                &mut || {
                    displaced = self.commit_workbook_and_seed(
                        view,
                        workbook.as_deref(),
                        seed.take(),
                        &token,
                    );
                    Ok(())
                },
            )
            .map_err(TabError)?;
        if let Some(displaced) = displaced {
            self.push_slot_rollback(
                rollback,
                SEED_SLOT,
                view,
                created,
                reservation,
                owner,
                token,
                displaced,
            );
        }
        if nudge {
            effects
                .emit_native_command_creation_many(
                    operation,
                    expected,
                    created,
                    participants,
                    0,
                    cancel,
                    pending,
                    "menu:action",
                    vec![shell_contract::IpcValue::String("open".into())],
                )
                .map_err(TabError)?;
        }
        Ok(())
    }
    fn reveal_written_export_owned(
        &self,
        path: std::path::PathBuf,
        origin: NativeRequestOwner,
        destination: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        if cancel.is_cancelled()
            || pending.is_cancelled()
            || [origin, destination]
                .iter()
                .any(|owner| owner.loss_token().is_none_or(|loss| loss.is_cancelled()))
        {
            return done(Err("The captured export reveal owner was released".into()));
        }
        self.log("showItemInFolder", vec![json!(path.to_string_lossy())]);
        done(Ok(()));
    }
    fn reveal_written_export_existing_document(
        &self,
        selection: NativeSaveDestination,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let extra: Vec<_> = additional.iter().collect();
        done(
            self.effects("Owned export reveal effects are unavailable")
                .and_then(|effects| {
                    effects.with_existing_document_destination_effect(
                        &selection,
                        selection.path(),
                        &participants,
                        &cancel,
                        &pending,
                        &extra,
                        &mut || {
                            self.log(
                                "showItemInFolder",
                                vec![json!(selection.path().to_string_lossy())],
                            );
                            Ok(())
                        },
                    )
                }),
        );
    }
    fn reveal_written_publication(
        &self,
        output: ContractSavedPublication,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let extra: Vec<_> = additional.iter().collect();
        let mut accepted = false;
        let result = self
            .effects("Synthetic export reveal authority unavailable")
            .and_then(|effects| {
                output.with_effect(
                    effects.as_ref(),
                    &participants,
                    &cancel,
                    &pending,
                    &extra,
                    &mut || {
                        accepted = true;
                        Ok(())
                    },
                )
            });
        if let Err(error) = result {
            return done(Err(error));
        }
        if !accepted {
            return done(Err("Synthetic export reveal was not admitted".into()));
        }
        let world = self.0.w();
        if world.fails("revealWritten") {
            drop(world);
            return done(Err("Synthetic export reveal failed".into()));
        }
        world.log(vec![
            json!("showItemInFolder"),
            json!(output.path().to_string_lossy()),
        ]);
        drop(world);
        done(Ok(()));
    }
    fn rollback_generated_seed_owned(&self, view: ViewId, expected: &RendererGeneration) {
        let mut world = self.0.w();
        if world
            .generated_epochs
            .get(&view)
            .is_some_and(|epoch| epoch.same_generation(expected))
        {
            world.generated.remove(&view);
            world.generated_tokens.remove(&view);
            world.generated_epochs.remove(&view);
            world.generated_epoch_tokens.remove(&view);
            world.generated_placements.remove(&view);
            world.log(vec![json!("dropGenerateHandoff"), json!(view.0)]);
        }
    }
    no_probe_opener! {
        open_opener_startup(super::activation::StartupRecoveryConstraint, super::activation::OwnedLoadedTabView);
    }
    no_probe_opener! { with_tokens
        open_opener_owned(NativeRequestOwner, super::activation::OwnedLoadedTabView);
        open_opener_native_command(NativeInvocationOperation, super::activation::OwnedLoadedTabView);
        opener_needs_user_owned(NativeRequestOwner, bool);
    }
    fn reveal_view_owned(
        &self,
        view: ViewId,
        expected: &RendererGeneration,
        owner: NativeRequestOwner,
        cancel: CancelToken,
        then: Box<dyn FnOnce(TabResult<()>)>,
    ) {
        if !expected.is_active()
            || cancel.is_cancelled()
            || owner
                .context
                .renderer()
                .is_none_or(|renderer| !renderer.is_active())
        {
            then(Err(TabError(
                "Renderer document is no longer available.".into(),
            )));
        } else {
            self.log("ownedReveal", vec![json!(view.0)]);
            then(Ok(()));
        }
    }
    fn reveal_captured_many(
        &self,
        authority: TabActivationAuthority,
        target: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        done: TabUiDone,
    ) {
        if self.0.view_destroyed(target.view) {
            return done(Err("Synthetic target view is unavailable".into()));
        }
        let effects = match self.effects("Synthetic ownership service unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(Err(error)),
        };
        let view = target.view;
        participants.push(target);
        let fake = self.0.clone();
        self.post_activation_ui(
            effects,
            authority,
            participants,
            cancel,
            pending,
            done,
            Box::new(move || {
                fake.w().log(vec![json!("ownedReveal"), json!(view.0)]);
                Ok(())
            }),
        );
    }
    fn adopt_recovery_view_owned(
        &self,
        shell: ShellWindow,
        authority: TabActivationAuthority,
        target: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        done: TabUiDone,
    ) {
        let effects = match self.effects("Synthetic ownership service unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(Err(error)),
        };
        if self.0.view_destroyed(target.view)
            || self
                .1
                .views
                .sender_of(shell.view)
                .is_none_or(|sender| sender.window != shell.window)
        {
            return done(Err("Synthetic recovery view or shell is unavailable".into()));
        }
        let shell_owner = match self
            .1
            .views
            .renderer_generation(shell.view)
            .ok_or_else(|| "Synthetic recovery shell is unavailable".to_owned())
            .and_then(|generation| effects.capture_owner(shell.view, &generation))
        {
            Ok(owner) => owner,
            Err(error) => return done(Err(error)),
        };
        let view = target.view;
        participants.extend([target, shell_owner]);
        let fake = self.0.clone();
        self.post_activation_ui(
            effects,
            authority,
            participants,
            cancel,
            pending,
            done,
            Box::new(move || {
                // the adoption is one UI action; its calls in Electron's order
                // (tab-manager.ts: addChildView, then setVisible(false))
                fake.add_child_view(shell.window, view);
                fake.view_set_visible(view, false);
                fake.view_listen(view, ViewListen::HtmlFullScreen);
                fake.view_listen(view, ViewListen::PaneFocus);
                Ok(())
            }),
        );
    }
    fn prepare_reopen_owned(
        &self,
        path: String,
        owner: NativeRequestOwner,
        destination: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        then: Box<
            dyn FnOnce(Result<(String, Option<String>, NativeRequestOwner, CancelToken), String>),
        >,
    ) {
        if cancel.is_cancelled()
            || pending.is_cancelled()
            || destination
                .loss_token()
                .is_none_or(|loss| loss.is_cancelled())
        {
            then(Err("Renderer document is no longer available.".into()));
        } else {
            then(Ok((path, None, owner, cancel)));
        }
    }
    fn prepare_reopen_existing_document(
        &self,
        output: ContractSavedPublication,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        then: Box<dyn FnOnce(Result<shell_contract::ipc::NativeDriveReopen, String>)>,
    ) {
        let extra: Vec<_> = additional.iter().collect();
        let result = self
            .effects("Native reopen effects are unavailable")
            .and_then(|effects| {
                output.with_effect(
                    effects.as_ref(),
                    &participants,
                    &cancel,
                    &pending,
                    &extra,
                    &mut || {
                        if output.commit().path() != output.path() {
                            return Err("The committed output does not match its selection".into());
                        }
                        Ok(())
                    },
                )
            });
        then(result.map(|()| shell_contract::ipc::NativeDriveReopen::Unchanged(output)));
    }
    fn read_saved_input(
        &self,
        output: ContractSavedPublication,
        path: NativeSavedPath,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        then: Box<dyn FnOnce(Result<NativeSavedInput, String>)>,
    ) {
        let done = crate::home_files::back_to_core(self.1.core.clone(), then);
        self.1.workers.spawn(Box::new(move || {
            use shell_contract::ipc::{NativeSavedInput, NativeSavedPath};
            let result = (|| -> Result<NativeSavedInput, String> {
                if !path.matches_publication(&output) {
                    return Err("The saved source does not match the committed output".into());
                }
                match &path {
                    NativeSavedPath::Selected(_) => output
                        .read_input(usize::MAX, &participants, &cancel, &pending, &additional)
                        .map_err(|error| error.to_string()),
                    NativeSavedPath::DriveMoved(receipt)
                    | NativeSavedPath::DriveFallback(receipt) => {
                        let mut controls = vec![cancel, pending];
                        controls.extend(additional);
                        controls.extend(output.loss_tokens()?);
                        for owner in &participants {
                            controls.push(
                                owner
                                    .loss_token()
                                    .ok_or("The saved-source participant is unavailable")?,
                            );
                            controls.push(
                                owner
                                    .context
                                    .renderer()
                                    .ok_or("The saved-source renderer is unavailable")?
                                    .loss_token(),
                            );
                        }
                        let read = receipt
                            .read_committed_reopen(
                                matches!(&path, NativeSavedPath::DriveMoved(_)),
                                usize::MAX,
                                &controls,
                            )
                            .map_err(|error| error.to_string())?;
                        Ok(NativeSavedInput::from_drive_committed_read(output, read))
                    }
                }
            })();
            done(result);
        }));
    }
    fn sheets_pending_edit_count(&self, wc_id: i64) -> f64 {
        self.log("sheetsPendingEditCount", vec![json!(wc_id)]);
        self.0.w().view(wc_id as u32).pending
    }
    fn family_is_dirty(&self, kind: TabKind, wc_id: i64) -> TabResult<bool> {
        self.log("isDirty", vec![json!(kind.as_str()), json!(wc_id)]);
        let mut world = self.0.w();
        let view = world.view(wc_id as u32);
        if view.query_fails {
            return Err(TabError("dirty query failed".into()));
        }
        Ok(view.dirty)
    }
    fn hwp_memo_modal_open(&self, wc_id: i64) -> bool {
        self.log("hwpMemoModalOpen", vec![json!(wc_id)]);
        self.0.w().view(wc_id as u32).memo
    }
    fn docs_query_dirty(&self, view: ViewId, then: Then<bool>) {
        self.log("docsQueryDirty", vec![json!(view.0)]);
        let answer = {
            let mut w = self.0.w();
            let state = w.view(view.0);
            if state.query_fails {
                Err(IpcError {
                    name: Some("Error".into()),
                    message: "query failed".into(),
                })
            } else {
                Ok(state.dirty)
            }
        };
        then(answer);
    }
    fn docs_query_dirty_owned(
        &self,
        view: ViewId,
        owner: NativeRequestOwner,
        cancel: CancelToken,
        then: Then<bool>,
    ) {
        if let Err(error) = self.with_request_owner(&owner, &cancel, &mut || Ok(())) {
            then(Err(error));
            return;
        }
        self.docs_query_dirty(view, then);
    }
    fn docs_query_dirty_captured_many(
        &self,
        view: ViewId,
        origin: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        destination: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        self.with_docs_captured_many(
            view,
            origin,
            participants,
            destination,
            cancel,
            pending,
            "synthetic query not admitted",
            then,
            |world| {
                world.log(vec![json!("docsQueryDirty"), json!(view.0)]);
                let state = world.view(view.0);
                if state.destroyed {
                    Err(probe_saved_error("synthetic Docs view destroyed"))
                } else if state.query_fails {
                    Err(probe_saved_error("query failed"))
                } else {
                    Ok(state.dirty)
                }
            },
        );
    }

    fn docs_request_close_captured_many(
        &self,
        view: ViewId,
        parent: Option<WindowId>,
        origin: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        destination: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        self.with_docs_captured_many(
            view,
            origin,
            participants,
            destination,
            cancel,
            pending,
            "synthetic close not admitted",
            then,
            |world| {
                if world.view(view.0).destroyed {
                    return Err(probe_saved_error("synthetic Docs view destroyed"));
                }
                let kind = world.kinds.get(&view.0).map_or("docs", |k| k.as_str());
                let label = world.label_of(parent);
                world.log(vec![
                    json!("requestClose"),
                    json!(kind),
                    json!(view.0),
                    label,
                ]);
                match world.close_answers.pop_front() {
                    Some(Value::String(s)) if s == "throws" => {
                        Err(probe_saved_error("prompt failed"))
                    }
                    Some(Value::Bool(b)) => Ok(b),
                    _ => Ok(true),
                }
            },
        );
    }
    fn with_request_owner(
        &self,
        owner: &NativeRequestOwner,
        cancel: &CancelToken,
        effect: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let loss = owner.loss_token();
        let generation = owner
            .context
            .renderer()
            .ok_or_else(|| probe_saved_error("synthetic request owner is unbound"))?;
        RendererGeneration::with_active_all(
            [Some(generation), owner.context.document_lease()],
            || CancelToken::with_active_all([Some(cancel), loss.as_ref()], effect),
        )
        .flatten()
        .ok_or_else(|| probe_saved_error("Renderer document is no longer available."))?
    }
    fn set_active_docs_resolver(&self, view: Option<ViewId>, null_if_destroyed: bool) {
        let id = match view {
            Some(v) if !(null_if_destroyed && self.0.w().view(v.0).destroyed) => json!(v.0),
            _ => Value::Null,
        };
        self.log("setActiveDocsResolver", vec![id]);
    }
    fn apply_menu_for(&self, _kind: TabKind) {}
    fn queue_docs_ai_content(&self, wc_id: i64, content: &Value) -> TabResult<()> {
        self.log("queueDocsAiContent", vec![json!(wc_id), content.clone()]);
        Ok(())
    }
    fn diagram_tab_identity(&self, wc_id: i64) -> Option<DiagramIdentity> {
        self.log("diagramTabIdentity", vec![json!(wc_id)]);
        None
    }
    log_hook! {
        set_active_sheets_web_contents(view: Option<ViewId>) => "setActiveSheetsWebContents" [view.map_or(Value::Null, |v| json!(v.0))];
        set_active_slides_web_contents(view: ViewId) => "setActiveSlidesWebContents" [json!(view.0)];
        teardown_docs_renderer(view: ViewId) => "teardownDocsRenderer" [json!(view.0)];
        release_closed_renderer(view: ViewId) => "releaseClosedRenderer" [json!(view.0)];
        mark_docs_new_blank(wc_id: i64) => "markDocsNewBlank" [json!(wc_id)];
        queue_docs_copy(wc_id: i64, path: &str, name: &str) => "queueDocsCopy" [json!(wc_id), json!(path), json!(name)];
        set_sheets_new_blank() => "setSheetsNewBlank" [];
        queue_workbook_for_view(view: ViewId, path: &str) => "queueWorkbookForView" [json!(view.0), json!(path)];
        nudge_queued_workbook(view: ViewId) => "nudgeQueuedWorkbook" [json!(view.0)];
        mark_pdf_untitled_copy(path: &str) => "markPdfUntitledCopy" [json!(path)];
        clear_pdf_dirty(wc_id: i64) => "clearPdfDirty" [json!(wc_id)];
        queue_markdown_seed_for(view: ViewId, text: &str) => "queueMarkdownSeedFor" [json!(view.0), json!(text)];
        queue_html_seed_for(view: ViewId, text: &str) => "queueHtmlSeedFor" [json!(view.0), json!(text)];
        queue_mindmap_seed_for(view: ViewId, bytes: &[u8]) => "queueMindmapSeedFor" [json!(view.0), json!(hex(bytes))];
        queue_slides_seed_for(view: ViewId, bytes: &[u8], suggested_name: &str) => "queueSlidesSeedFor" [json!(view.0), json!(hex(bytes)), json!({ "askPathOnFirstSave": true, "suggestedName": suggested_name })];
        queue_generate_handoff_for(view: ViewId, handoff: &Value) => "queueGenerateHandoffFor" [json!(view.0), handoff.clone()];
        queue_converted_content(view: ViewId, doc: &Value) => "queueConvertedContent" [json!(view.0), doc.clone()];
        drop_generate_handoff(wc_id: i64) => "dropGenerateHandoff" [json!(wc_id)];
        reset_sheets_shutting_down() => "resetSheetsShuttingDown" [];
        cancel_update_restart() => "cancelUpdateRestart" [];
        resume_discarded_copies() => "resumeDiscardedCopies" [];
        pdf_close_cancelled(view: ViewId) => "pdfCloseCancelled" [json!(view.0)];
        warn(message: &str, error: &str) => "console" [json!(message), json!(error)];
        record_recent_file(path: &str) => "recordRecentFile" [json!(path)];
        show_error_dialog(title: &str, error: &str) => "showErrorDialog" [json!(title), json!(error)];
        open_agent_window() => "openAgentWindow" [];
        open_file_via_dialog() => "openFileViaDialog" [];
    }

    fn ui_scale(&self) -> f64 {
        self.0.w().case["shell"]["scale"].as_f64().unwrap_or(1.0)
    }
    fn no_spare_view_env(&self) -> bool {
        false
    }
    fn renderer_dev_url(&self) -> Option<String> {
        None
    }
    fn tm(&self, key: &str) -> String {
        self.0.w().string(key)
    }
    fn tm_params(&self, key: &str, params: &[(&str, &str)]) -> String {
        let mut text = self.0.w().string(key);
        for (name, value) in params {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
    fn random_uuid(&self) -> String {
        let mut w = self.0.w();
        let n = w.next_uuid;
        w.next_uuid += 1;
        format!("00000000-0000-4000-8000-{n:012}")
    }

    fn tabs_changed(&self, _changed: &TabsChanged) {}
    fn prepare_saved_publication_owned(
        &self,
        origin: NativeRequestOwner,
        destination: NativeRequestOwner,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    ) -> Result<super::owned_saved::SavedPublication, String> {
        participants.push(destination);
        self.prepare_saved_pub(
            SavedPubAuth::Owned(origin),
            participants,
            cancel,
            pending,
            additional,
            effects,
            true,
        )
    }
    fn prepare_saved_publication_existing_document(
        &self,
        destination: NativeSaveDestination,
        mut participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    ) -> Result<super::owned_saved::SavedPublication, String> {
        participants.push(destination.binding().owner().clone());
        self.prepare_saved_pub(
            SavedPubAuth::Existing(destination),
            participants,
            cancel,
            pending,
            additional,
            effects,
            true,
        )
    }
    fn prepare_saved_publication_saved_document(
        &self,
        document: NativeSavedDocument,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    ) -> Result<super::owned_saved::SavedPublication, String> {
        self.prepare_saved_pub(
            SavedPubAuth::SavedDocument(document),
            participants,
            cancel,
            pending,
            additional,
            effects,
            true,
        )
    }
    fn prepare_saved_publication_recovery(
        &self,
        receipt: RecoverySeedReceipt,
        receiver: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        effects: OwnedEffectsHost,
    ) -> Result<super::owned_saved::SavedPublication, String> {
        self.prepare_saved_pub(
            SavedPubAuth::Recovery { receipt, receiver },
            Vec::new(),
            cancel,
            pending,
            Vec::new(),
            effects,
            false,
        )
    }
    fn split_changed(&self, _state: Option<&SplitViewState>) {}
    fn detached_changed(&self) {}

    fn app_menu_popup(&self) -> Option<Vec<MenuEntry>> {
        let mut w = self.0.w();
        let menu = w.case["appMenu"].as_array()?.clone();
        w.app_labels.clear();
        let mut labels = Vec::new();
        fn build(items: &[Value], top: bool, labels: &mut Vec<String>) -> Vec<MenuEntry> {
            items
                .iter()
                .map(|item| {
                    let id = labels.len() as u32;
                    let label = item["label"].as_str().unwrap_or("").to_owned();
                    labels.push(label.clone());
                    let separator = item["type"].as_str() == Some("separator");
                    let sub = item["submenu"].as_array();
                    let submenu = sub.map(|s| build(s, false, labels)).unwrap_or_default();
                    MenuEntry {
                        id,
                        kind: if separator {
                            MenuEntryKind::Separator
                        } else {
                            MenuEntryKind::Normal
                        },
                        label,
                        // a menu that has a submenu is listed by its label alone
                        enabled: if top && sub.is_some() {
                            true
                        } else {
                            item["enabled"].as_bool().unwrap_or(true)
                        },
                        checked: false,
                        icon: None,
                        submenu,
                    }
                })
                .collect()
        }
        let mut entries = build(&menu, true, &mut labels);
        let push_item = |entries: &mut Vec<MenuEntry>,
                         labels: &mut Vec<String>,
                         kind: MenuEntryKind,
                         label: String| {
            let id = labels.len() as u32;
            labels.push(label.clone());
            entries.push(MenuEntry {
                id,
                kind,
                label,
                enabled: true,
                checked: false,
                icon: None,
                submenu: Vec::new(),
            });
        };
        push_item(
            &mut entries,
            &mut labels,
            MenuEntryKind::Separator,
            String::new(),
        );
        let check = w.string("menuCheckUpdates");
        push_item(&mut entries, &mut labels, MenuEntryKind::Normal, check);
        w.app_labels = labels;
        Some(entries)
    }
    fn app_menu_activate(&self, id: u32, _cx: shell_contract::ipc::CallContext) {
        let label = self.0.w().app_labels.get(id as usize).cloned();
        if let Some(label) = label {
            self.log("appMenu.click", vec![json!(label)]);
        }
    }
    fn visible_home_kinds(&self) -> Vec<String> {
        self.0.w().case["homeKinds"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn drive_reopen(&self, _path: &str) -> bool {
        false
    }
    fn issue_native_command(
        &self,
        command: NativeEditorCommand,
        cancel: CancelToken,
    ) -> Result<NativeInvocationOperation, String> {
        const GONE: &str = "The native command is no longer available.";
        if cancel.is_cancelled() {
            return Err(GONE.into());
        }
        let operation = shell_contract::ipc::NativeInvocationIssuer::new(CancelToken::default())
            .issue_command(command, cancel);
        operation.with_active(|| ()).ok_or(GONE)?;
        Ok(operation)
    }
    native_open_hook! {
        record_recent_file_native(path: String => (), Some(&path), "Synthetic recent path does not match the native command", "Synthetic recent file was not admitted", |s| s.log("recordRecentFile", vec![json!(path)]));
        notify_unsupported_file_native(path: String => (), Some(&path), "Synthetic warning path does not match the native command", "Synthetic warning was not admitted", |s| s.notify_unsupported_file(&path));
        show_app_warning_native(message: String, detail: Option<String> => (), None, "Synthetic warning does not match the native command", "Synthetic warning was not admitted", |s| s.show_app_warning(&message, detail.as_deref()));
        diagram_open_refusal_native(path: String => Option<String>, Some(&path), "Synthetic diagram path does not match the native command", "Synthetic refusal was not admitted", |s| s.diagram_refusal_for(&path));
    }
    owned_many_hook! {
        show_app_warning_owned(message: String, detail: Option<String> => (), "Synthetic warning was not admitted", |s| s.show_app_warning(&message, detail.as_deref()));
        diagram_open_refusal_owned(path: String => Option<String>, "Synthetic refusal was not admitted", |s| s.diagram_refusal_for(&path));
    }
    fn notify_unsupported_file(&self, path: &str) {
        let ext = std::path::Path::new(path)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let ext = if ext.is_empty() {
            path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
        } else {
            ext
        };
        let message = self.tm_params("errUnsupportedExt", &[("ext", &ext)]);
        self.show_app_warning(&message, None);
    }
    fn show_app_warning(&self, message: &str, detail: Option<&str>) {
        let w = self.0.w();
        let shell = w.shell.window.0;
        let mut options = Map::new();
        options.insert("type".into(), json!("warning"));
        options.insert("message".into(), json!(message));
        if let Some(detail) = detail.filter(|d| !d.is_empty()) {
            options.insert("detail".into(), json!(detail));
        }
        w.log(vec![json!("win"), json!(shell), json!("show")]);
        w.log(vec![json!("win"), json!(shell), json!("focus")]);
        w.log(vec![
            json!("dialog.showMessageBox"),
            json!(shell),
            Value::Object(options),
        ]);
    }
    fn start_queued_workbook_nudge(&self) {}
    fn default_save_dir(&self) -> String {
        self.0.w().case["defaultSaveDir"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    }
    fn blank_xlsx(&self) -> Result<Vec<u8>, String> {
        Ok(unhex(self.0.w().case["blankXlsx"].as_str().unwrap_or("")))
    }
    fn blank_pdf(&self) -> Vec<u8> {
        unhex(self.0.w().case["blankPdf"].as_str().unwrap_or(""))
    }
    fn unique_path_in(&self, dir: &str, name: &str) -> String {
        // docs-main's `uniquePathIn`
        let dot = name.rfind('.').filter(|i| *i > 0);
        let (base, ext) = match dot {
            Some(i) => (&name[..i], &name[i..]),
            None => (name, ""),
        };
        let mut candidate = format!("{dir}/{name}");
        let mut i = 2;
        while std::path::Path::new(&candidate).exists() {
            candidate = format!("{dir}/{base}-{i}{ext}");
            i += 1;
        }
        candidate
    }
    fn sheets_suggested_path_taken(&self, path: &str) -> bool {
        self.0.w().suggested.contains(path)
    }
    fn mark_sheets_unsaved_new(&self, _backing: &str, suggested: &str, _temp_dir: &str) {
        self.0.w().suggested.insert(suggested.to_owned());
    }
    fn unmark_sheets_unsaved_new(&self, _backing: &str) {}
    fn mark_sheets_untitled_path(&self, _path: &str) {}
    fn mark_pdf_untitled_path(&self, _path: &str) {}
    fn drop_skill_file(&self, _path: &str, then: Box<dyn FnOnce(bool)>) {
        then(false);
    }
    fn drop_no_skills_found(&self) {}
    fn is_inside_root(&self, root: &str, path: &str) -> bool {
        path == root || path.starts_with(&format!("{root}/"))
    }
    fn tab_document_action(
        &self,
        kind: TabKind,
        view: ViewId,
        tab_id: &str,
        file_path: Option<&str>,
        action: DocAction,
    ) {
        self.log(
            "tabDocumentAction",
            vec![
                json!(kind.as_str()),
                json!(view.0),
                json!(tab_id),
                opt_str(file_path),
                json!(format!("{action:?}")),
            ],
        );
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The editors of the world: every view made by a `create*View` call
struct Editors(Fake, Surface);

fn probe_saved_error(message: impl Into<String>) -> IpcError {
    shell_ipc_common::value::thrown(message)
}

struct ProbeSavedActor {
    fake: Fake,
    target: NativeSavedTarget,
    token: Arc<()>,
    committed: std::cell::Cell<bool>,
    retired: std::cell::Cell<bool>,
}

impl ProbeSavedActor {
    fn retire(&self) -> Result<(), IpcError> {
        if !self.committed.get() || self.retired.get() {
            return Err(probe_saved_error("Synthetic saved actor is not live"));
        }
        let mut world = self.fake.w();
        let view = self.target.view();
        if !world
            .saved_barriers
            .get(&view)
            .is_some_and(|(target, token)| {
                target.same_target(&self.target) && Arc::ptr_eq(token, &self.token)
            })
        {
            return Err(probe_saved_error("Synthetic saved actor was replaced"));
        }
        world.saved_barriers.remove(&view);
        world.kinds.remove(&view.0);
        self.retired.set(true);
        Ok(())
    }
}

impl shell_contract::editors::SavedActorRegistration for ProbeSavedActor {
    fn retire_closed(&self, receipt: NativeClosureReceipt, then: Then<()>) {
        if !receipt.matches(
            self.target.reservation(),
            self.target.view(),
            self.target.created(),
        ) {
            return then(Err(probe_saved_error(
                "Synthetic saved actor close proof does not match",
            )));
        }
        then(self.retire());
    }
    fn retire_superseded(&self, proof: NativeBrowserSuperseded, then: Then<()>) {
        if !proof.matches(self.target.reservation(), self.target.browser()) {
            return then(Err(probe_saved_error(
                "Synthetic saved actor replacement proof does not match",
            )));
        }
        then(self.retire());
    }
    fn rollback(&self, then: Then<()>) {
        if self.committed.get() {
            return then(Err(probe_saved_error(
                "Committed synthetic saved actor requires retirement proof",
            )));
        }
        self.retired.set(true);
        then(Ok(()));
    }
}

struct ProbePreparedSavedActor {
    receipt: Rc<ProbeSavedActor>,
    kind: TabKind,
}

impl Drop for ProbePreparedSavedActor {
    fn drop(&mut self) {
        if !self.receipt.committed.get() {
            self.receipt.retired.set(true);
        }
    }
}

impl shell_contract::editors::PreparedSavedDocument for ProbePreparedSavedActor {
    fn with_validated(
        &mut self,
        transition: &NativeBrowserTransition<'_>,
        next: &mut dyn FnMut() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        let receipt = &self.receipt;
        if receipt.committed.get()
            || receipt.retired.get()
            || !transition.matches(receipt.target.reservation())
            || !transition.matches_owner(receipt.target.browser())
        {
            return Err(probe_saved_error(
                "Synthetic saved actor transition changed",
            ));
        }
        {
            let world = receipt.fake.w();
            if world.kinds.contains_key(&receipt.target.view().0)
                || world.saved_barriers.contains_key(&receipt.target.view())
            {
                return Err(probe_saved_error(
                    "Synthetic saved actor is already installed",
                ));
            }
        }
        next()?;
        let mut world = receipt.fake.w();
        world.kinds.insert(receipt.target.view().0, self.kind);
        world.saved_barriers.insert(
            receipt.target.view(),
            (receipt.target.clone(), receipt.token.clone()),
        );
        receipt.committed.set(true);
        Ok(())
    }
    fn finish(self: Box<Self>) -> Rc<dyn shell_contract::editors::SavedActorRegistration> {
        self.receipt.clone()
    }
}

struct ProbeSavedActorRollback(Rc<dyn shell_contract::editors::SavedActorRegistration>);
impl ProbeSavedActorRollback {
    fn map_done(done: Box<dyn FnOnce(Result<(), String>)>) -> Then<()> {
        Box::new(move |r| done(r.map_err(|e| e.message)))
    }
}
impl EditorSeedRollback for ProbeSavedActorRollback {
    fn retire_closed(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        self.0.retire_closed(receipt, Self::map_done(done));
    }
    fn retire_adopted(
        &self,
        receipt: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        self.retire_closed(receipt, done);
    }
    fn retire_superseded(
        &self,
        proof: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        self.0.retire_superseded(proof, Self::map_done(done));
    }
    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        self.0.rollback(Self::map_done(done));
    }
}

impl Editors {
    fn owners(&self) -> Result<OwnedEffectsHost, String> {
        self.0
            .w()
            .owners
            .clone()
            .ok_or_else(|| "Synthetic ownership service unavailable".to_owned())
    }

    fn admit_native_save(
        &self,
        view: ViewId,
        binding: &NativeExistingDocumentBinding,
        cancel: &CancelToken,
        pending: &CancelToken,
        matches_selection: impl Fn(&shell_contract::ipc::NativeSaveSelection) -> bool,
    ) -> Result<(), String> {
        self.owners()?.with_existing_document_save_effect(
            binding,
            &[],
            cancel,
            pending,
            &mut || {
                let ok = matches!(
                    binding.operation().selection(),
                    NativeInvocationSelection::NativeCommand(
                        NativeEditorCommand::SaveDocument {
                            view: selected,
                            selection,
                            ..
                        }
                    ) if *selected == view && matches_selection(selection)
                );
                if !ok || !self.owns(view) {
                    return Err("Synthetic editor save selection changed".into());
                }
                Ok(())
            },
        )
    }
}

impl DocumentEditors for Editors {
    fn saved_surface(&self) -> Surface {
        self.1
    }
    fn owns(&self, view: ViewId) -> bool {
        self.0
            .w()
            .kinds
            .get(&view.0)
            .is_some_and(|kind| fixture_surface(*kind) == self.1)
    }
    fn capture_document_owner(
        &self,
        _view: ViewId,
        native: NativeRequestOwner,
    ) -> Result<NativeRequestOwner, IpcError> {
        Ok(native)
    }
    fn prepare_saved_document(
        &self,
        target: NativeSavedTarget,
    ) -> Result<Box<dyn shell_contract::editors::PreparedSavedDocument>, IpcError> {
        if target.surface() != self.1 {
            return Err(probe_saved_error("Synthetic saved actor surface changed"));
        }
        let kind = match target.surface() {
            Surface::Docs => TabKind::Docs,
            Surface::Sheets => TabKind::Sheets,
            Surface::Slides => TabKind::Slides,
            Surface::Pdf => TabKind::Pdf,
            Surface::Markdown => TabKind::Markdown,
            Surface::Html => TabKind::Html,
            Surface::Mindmap => TabKind::Mindmap,
            Surface::Hwp => TabKind::Hwp,
            Surface::Epub => TabKind::Epub,
            Surface::Diagram => TabKind::Diagram,
            _ => {
                return Err(probe_saved_error(
                    "Unsupported synthetic saved actor surface",
                ));
            }
        };
        {
            let mut world = self.0.w();
            if world.kinds.contains_key(&target.view().0)
                || world.saved_barriers.contains_key(&target.view())
            {
                return Err(probe_saved_error("Synthetic saved actor already exists"));
            }
            world
                .kinds
                .try_reserve(1)
                .map_err(|error| probe_saved_error(error.to_string()))?;
            world
                .saved_barriers
                .try_reserve(1)
                .map_err(|error| probe_saved_error(error.to_string()))?;
        }
        let receipt = Rc::new(ProbeSavedActor {
            fake: self.0.clone(),
            target,
            token: Arc::new(()),
            committed: std::cell::Cell::new(false),
            retired: std::cell::Cell::new(false),
        });
        Ok(Box::new(ProbePreparedSavedActor { receipt, kind }))
    }

    fn load_saved_document(
        &self,
        document: NativeSavedDocument,
        then: Then<SavedDocumentLoadOutcome>,
    ) {
        let effects = self.0.w().owners.clone();
        let Some(effects) = effects else {
            return then(Err(probe_saved_error(
                "Synthetic saved authority unavailable",
            )));
        };
        let target = document.target();
        let additional: Vec<_> = target.additional().iter().collect();
        let mut outcome = None;
        let result = effects.with_native_saved_document_input(
            &document,
            &[],
            target.cancel(),
            target.pending(),
            &additional,
            &mut |input| {
                let mut world = self.0.w();
                if !world
                    .saved_barriers
                    .get(&target.view())
                    .is_some_and(|(captured, _)| captured.same_target(target))
                {
                    return Err("Synthetic saved input barrier was replaced".into());
                }
                let answer = world.saved_load_answers.pop_front();
                world.log(vec![
                    json!("savedInput"),
                    json!(target.view().0),
                    json!(input.bytes().len()),
                ]);
                outcome = Some(match answer {
                    Some(Value::String(answer)) if answer == "applied" => {
                        Ok(SavedDocumentLoadOutcome::Applied)
                    }
                    Some(Value::String(answer)) if answer == "recovery" => {
                        Ok(SavedDocumentLoadOutcome::RecoveryApplied)
                    }
                    Some(Value::String(answer)) if answer == "throws" => {
                        Err("Synthetic saved input failed".to_owned())
                    }
                    _ => Err("Synthetic saved input requires a scripted completion".to_owned()),
                });
                Ok(())
            },
        );
        then(
            result
                .and_then(|()| {
                    outcome.ok_or_else(|| "Synthetic saved input was not admitted".to_owned())?
                })
                .map_err(probe_saved_error),
        );
    }
    fn request_save(&self, _view: ViewId, _mode: SaveMode, then: Then<bool>) {
        then(Ok(true))
    }
    fn request_save_owned(
        &self,
        v: ViewId,
        m: SaveMode,
        _: NativeRequestOwner,
        _: CancelToken,
        then: Then<bool>,
    ) {
        self.request_save(v, m, then)
    }
    fn request_save_native(
        &self,
        view: ViewId,
        mode: SaveMode,
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        let r = self.admit_native_save(
            view,
            &binding,
            &cancel,
            &pending,
            |s| matches!(s, shell_contract::ipc::NativeSaveSelection::Mode(m) if *m == mode),
        );
        then(r.map(|()| true).map_err(probe_saved_error));
    }
    fn request_close(&self, view: ViewId, parent: Option<WindowId>, then: Then<bool>) {
        let answer = {
            let mut w = self.0.w();
            let kind = w.kinds.get(&view.0).map_or("docs", |k| k.as_str());
            let label = w.label_of(parent);
            w.log(vec![
                json!("requestClose"),
                json!(kind),
                json!(view.0),
                label,
            ]);
            w.close_answers.pop_front()
        };
        then(match answer {
            Some(Value::String(s)) if s == "throws" => Err(probe_saved_error("prompt failed")),
            Some(Value::Bool(b)) => Ok(b),
            _ => Ok(true),
        });
    }
    fn request_close_owned(
        &self,
        v: ViewId,
        p: Option<WindowId>,
        _: NativeRequestOwner,
        _: CancelToken,
        then: Then<bool>,
    ) {
        self.request_close(v, p, then)
    }
    fn read_text(&self, _view: ViewId, then: Then<String>) {
        then(Ok(String::new()))
    }
    fn save_to_path(&self, _view: ViewId, _path: std::path::PathBuf, then: Then<()>) {
        then(Ok(()))
    }
    fn save_to_path_owned(
        &self,
        v: ViewId,
        p: std::path::PathBuf,
        _: NativeRequestOwner,
        _: CancelToken,
        then: Then<()>,
    ) {
        self.save_to_path(v, p, then)
    }
    fn save_to_path_native(
        &self,
        view: ViewId,
        path: std::path::PathBuf,
        binding: NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<()>,
    ) {
        let r = self.admit_native_save(
            view,
            &binding,
            &cancel,
            &pending,
            |s| matches!(s, shell_contract::ipc::NativeSaveSelection::ExactPath(p) if p == &path),
        );
        then(r.map_err(probe_saved_error));
    }
    fn file_renamed(&self, _view: ViewId, _old: &std::path::Path, _new: &std::path::Path) {}
    fn file_renamed_owned(
        &self,
        v: ViewId,
        old: &std::path::Path,
        new: &std::path::Path,
        _: &NativeRequestOwner,
        _: &NativeRequestOwner,
        _: &CancelToken,
        _: &CancelToken,
        then: Then<()>,
    ) {
        self.file_renamed(v, old, new);
        then(Ok(()))
    }
    fn file_renamed_many_owned_extra(
        &self,
        view: ViewId,
        old_path: &std::path::Path,
        new_path: &std::path::Path,
        origin: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<()>,
    ) {
        let mut captured = Vec::with_capacity(participants.len() + 1);
        captured.push(destination.clone());
        captured.extend_from_slice(participants);
        let extra: Vec<_> = additional.iter().collect();
        let result = self.owners().and_then(|effects| {
            effects.with_owned_effect_many_extra(
                origin,
                &captured,
                cancel,
                pending,
                &extra,
                &mut || {
                    self.file_renamed(view, old_path, new_path);
                    Ok(())
                },
            )
        });
        then(result.map_err(shell_ipc_common::value::thrown));
    }
    fn file_renamed_existing_document(
        &self,
        view: ViewId,
        old: &std::path::Path,
        new: &std::path::Path,
        authority: &NativeSaveRevisionAuthority,
        expected_path: &std::path::Path,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<Option<NativeSaveRevisionReceipt>>,
    ) {
        let mut captured = participants.to_vec();
        captured.push(destination.clone());
        let additional: Vec<_> = additional.iter().collect();
        let result = authority.snapshot().and_then(|snapshot| {
            let effects = self.owners()?;
            if snapshot.selection().path() != expected_path {
                return Err("The native save path changed".into());
            }
            effects.with_native_save_revision_snapshot_effect(
                &snapshot,
                &captured,
                cancel,
                pending,
                &additional,
                &mut || {
                    if destination.view != view || !self.owns(view) {
                        return Err("Synthetic editor was replaced".into());
                    }
                    self.file_renamed(view, old, new);
                    Ok(())
                },
            )
        });
        then(
            result
                .map(|()| None)
                .map_err(shell_ipc_common::value::thrown),
        );
    }
    fn file_renamed_recovery(
        &self,
        view: ViewId,
        old: &std::path::Path,
        new: &std::path::Path,
        receipt: &RecoverySeedReceipt,
        receiver: &NativeRequestOwner,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        then: Then<()>,
    ) {
        let mut captured = participants.to_vec();
        captured.push(destination.clone());
        let result = synthetic::with_recovery_open_many(
            receipt,
            receiver,
            &captured,
            cancel,
            pending,
            &mut || {
                self.file_renamed(view, old, new);
                Ok(())
            },
        );
        then(result.map_err(shell_ipc_common::value::thrown));
    }
    fn export_request(&self, _view: ViewId, _format: &str) {}
    fn document_path(&self, _view: ViewId) -> Option<std::path::PathBuf> {
        None
    }
}

/// What `probe_hosts` leaves for `register`: the world of this case
struct WorldBox(Fake);

/// Inserts the world as the batch's [`WindowsHost`], answering from `case`
pub fn probe_hosts(hosts: &mut Hosts, case: &Value) {
    let log = hosts.get::<ProbeLog>().cloned().unwrap_or_default();
    let fake = Fake(Arc::new(Mutex::new(World::new(case, log))));
    let windows: WindowsHostRef = Arc::new(fake.clone());
    hosts.insert(windows);
    hosts.insert(Arc::new(WorldBox(fake)));
}

/// What `register` adds for the shell: the hooks and the editors of the world
pub(super) fn provide_hooks(provided: &Rc<Provided>, services: &Services) {
    if !provided.all::<dyn TabHooks>().is_empty() {
        return;
    }
    let Some(world) = services.hosts.get::<Arc<WorldBox>>() else {
        return;
    };
    {
        let mut fake = world.0.w();
        fake.registrar = services.hosts.get::<ProbeViewRegistrar>().cloned();
        fake.owners = services.hosts.get::<OwnedEffectsHost>().cloned();
    }
    provided.add::<dyn TabHooks>(Rc::new(Hooks(world.0.clone(), services.clone())));
    for surface in [
        Surface::Shell,
        Surface::Docs,
        Surface::Sheets,
        Surface::Slides,
        Surface::Pdf,
        Surface::Markdown,
        Surface::Html,
        Surface::Mindmap,
        Surface::Hwp,
        Surface::Epub,
        Surface::Diagram,
    ] {
        provided.add::<dyn DocumentEditors>(Rc::new(Editors(world.0.clone(), surface)));
    }
}

fn install_registered_shell(
    state: &super::TabsState,
    views: &dyn shell_contract::runtime::Views,
    effects: &OwnedEffectsHost,
    world: &WorldBox,
    sender: Sender,
    generation: RendererGeneration,
) -> Result<(), String> {
    let (shell, shutdown, installed) = {
        let fake = world.0.w();
        (
            fake.shell,
            fake.cleanup_lifetime.clone(),
            fake.startup_generation.clone(),
        )
    };
    if sender.view != shell.view
        || sender.window != shell.window
        || sender.surface != Surface::Shell
    {
        return Err("The synthetic first shell registration does not match".into());
    }
    let current = views
        .sender_of(sender.view)
        .ok_or("The synthetic shell registration was removed")?;
    if current.view != sender.view
        || current.window != sender.window
        || current.surface != sender.surface
        || !views
            .renderer_generation(sender.view)
            .is_some_and(|current| current.same_generation(&generation))
    {
        return Err("The synthetic first shell registration was replaced".into());
    }
    if let Some(installed) = installed {
        return if installed.same_generation(&generation) {
            Ok(())
        } else {
            Err("The synthetic first shell generation changed".into())
        };
    }
    let owner = effects.capture_owner(sender.view, &generation)?;
    let issuer = Arc::new(shell_contract::ipc::NativeInvocationIssuer::new(shutdown));
    let root = issuer.issue_startup(Vec::new(), false, owner, CancelToken::default());
    state.install_spare_creator_authority(root)?;
    let mut fake = world.0.w();
    fake.startup_issuer = Some(issuer);
    fake.startup_generation = Some(generation);
    Ok(())
}

pub(super) fn install_first_shell(
    state: &Rc<super::TabsState>,
    services: &Services,
) -> Result<(), String> {
    let Some(world) = services.hosts.get::<Arc<WorldBox>>().cloned() else {
        return Ok(());
    };
    let shell = world.0.w().shell;
    if let Some(sender) = services.views.sender_of(shell.view)
        && sender.window == shell.window
        && sender.surface == Surface::Shell
    {
        let effects = services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or("Synthetic ownership unavailable")?;
        let generation = services
            .views
            .renderer_generation(shell.view)
            .ok_or("The synthetic shell generation is unavailable")?;
        return install_registered_shell(
            state,
            services.views.as_ref(),
            &effects,
            &world,
            sender,
            generation,
        );
    }
    let Some(events) = services.hosts.get::<Arc<ProbeShellRegistration>>().cloned() else {
        return Ok(());
    };
    let effects = services
        .hosts
        .get::<OwnedEffectsHost>()
        .cloned()
        .ok_or("Synthetic ownership unavailable")?;
    let weak = Rc::downgrade(state);
    let views = services.views.clone();
    let weak_world = Arc::downgrade(&world);
    let callback = crate::home_files::back_to_core(
        services.core.clone(),
        move |event: Option<ProbeShellEvent>| {
            let Some((sender, generation)) = event else {
                return;
            };
            if let (Some(state), Some(world)) = (weak.upgrade(), weak_world.upgrade())
                && let Err(error) = install_registered_shell(
                    &state,
                    views.as_ref(),
                    &effects,
                    &world,
                    sender,
                    generation,
                )
            {
                world.0.w().startup_error = Some(error);
            }
        },
    );
    events.arm(shell.view, shell.window, callback)?;
    if let Some(sender) = services.views.sender_of(shell.view)
        && sender.window == shell.window
        && sender.surface == Surface::Shell
        && let Some(generation) = services.views.renderer_generation(shell.view)
    {
        events.registered(sender, generation);
    }
    Ok(())
}

pub fn probe_state(
    services: &Services,
    provided: Rc<Provided>,
) -> Result<Rc<super::TabsState>, shell_contract::ipc::RegisterError> {
    provide_hooks(&provided, services);
    let windows = services
        .hosts
        .need::<WindowsHostRef>(shell_contract::Batch::W)?;
    let hooks = provided.all::<dyn TabHooks>().into_iter().next().ok_or(
        shell_contract::ipc::RegisterError::MissingHost {
            batch: shell_contract::Batch::W,
            host: "shell_ipc_w::tabs::TabHooks",
        },
    )?;
    let state = super::TabsState::new(services, windows, hooks, provided.clone());
    install_first_shell(&state, services).map_err(|message| {
        shell_contract::ipc::RegisterError::Initialization {
            batch: shell_contract::Batch::W,
            host: "shell_ipc_w::tabs::probe::first_shell",
            message,
        }
    })?;
    provided.add::<super::TabsState>(state.clone());
    Ok(state)
}

#[cfg(test)]
mod command_tests {
    use super::*;
    use main_core::packages::electron_utils::generate_handoff::GenerateHandoffTarget;
    use shell_contract::Surface;
    use shell_contract::hosts::OwnedEffectsHost;
    use shell_contract::ipc::{
        NativeBrowserRetirement, NativeClosureIssuer, NativeClosureReservation,
        NativeEditorCommand, NativeInvocationIssuer, NativeRequestOwner, Sender,
    };
    use shell_contract::runtime::{CancelToken, RendererGeneration, Thread, Views};
    use shell_ipc_common::testkit::{
        FakeEvents, FakeViews, FlatPaths, InlineThread, InlineWorkers,
    };
    use std::cell::{Cell, RefCell};

    /// A retirement is a terminal close of exactly this reservation, view and generation.
    fn closed_matches(
        retirement: &NativeBrowserRetirement,
        reservation: &NativeClosureReservation,
        view: ViewId,
        generation: &RendererGeneration,
    ) -> bool {
        matches!(
            retirement,
            NativeBrowserRetirement::Closed(receipt)
                if receipt.matches(reservation, view, generation)
        )
    }

    fn empty_fake() -> Fake {
        Fake(Arc::new(Mutex::new(World::new(&json!({}), Arc::default()))))
    }

    fn rc_slot<T>() -> (Rc<RefCell<Option<T>>>, impl FnOnce(T)) {
        let slot = Rc::new(RefCell::new(None));
        let sink = slot.clone();
        (slot, move |value| *sink.borrow_mut() = Some(value))
    }

    #[allow(clippy::type_complexity)]
    fn sync_slot<T: Send + 'static>() -> (Arc<Mutex<Option<T>>>, Box<dyn FnOnce(T) + Send>) {
        let slot = Arc::new(Mutex::new(None));
        let sink = slot.clone();
        (
            slot,
            Box::new(move |value| *sink.lock().unwrap() = Some(value)),
        )
    }

    #[derive(Default)]
    struct QueuedUi(Mutex<Vec<Box<dyn FnOnce() + Send>>>);
    impl Thread for QueuedUi {
        fn post(&self, job: Box<dyn FnOnce() + Send>) {
            self.0.lock().unwrap().push(job);
        }
        fn is_current(&self) -> bool {
            false
        }
    }
    impl QueuedUi {
        fn run(&self) {
            let jobs = std::mem::take(&mut *self.0.lock().unwrap());
            for job in jobs {
                job();
            }
        }
    }

    fn insert_view(views: &FakeViews, sender: Sender, generation: RendererGeneration) {
        let mut list = views.views.lock().unwrap();
        list.retain(|s| s.view != sender.view);
        list.push(sender);
        drop(list);
        views
            .generations
            .lock()
            .unwrap()
            .insert(sender.view, generation);
    }

    fn views_registrar(views: &Arc<FakeViews>) -> ProbeViewRegistrar {
        let views = views.clone();
        Arc::new(move |sender, generation| {
            insert_view(&views, sender, generation);
            Ok(())
        })
    }

    fn unused_cleanup() -> ViewCreationCleanup {
        Arc::new(|done| done(Err("unused cleanup".into())))
    }

    struct ProbeFixture {
        services: Services,
        provided: Rc<Provided>,
        state: Rc<super::super::TabsState>,
        fake: Fake,
        effects: OwnedEffectsHost,
        views: Arc<FakeViews>,
        ui: Arc<QueuedUi>,
        shell: super::super::host::ShellWindow,
        shell_generation: RendererGeneration,
    }

    impl ProbeFixture {
        fn build(
            case: Value,
            queued_ui: bool,
            register_shell: bool,
            setup_hosts: impl FnOnce(&mut Hosts),
            setup_views: impl FnOnce(&FakeViews),
        ) -> Self {
            let views = Arc::new(FakeViews::default());
            setup_views(&views);
            let mut hosts = Hosts::default();
            probe_hosts(&mut hosts, &case);
            hosts.insert(views_registrar(&views));
            setup_hosts(&mut hosts);
            let ui = Arc::new(QueuedUi::default());
            let ui_thread: Arc<dyn Thread> = if queued_ui {
                ui.clone()
            } else {
                Arc::new(InlineThread::current())
            };
            let services = synthetic::SyntheticOwnedEffects::install(Services {
                ui: ui_thread,
                core: Arc::new(InlineThread::current()),
                workers: Arc::new(InlineWorkers),
                events: Arc::new(FakeEvents::default()),
                views: views.clone(),
                paths: Arc::new(FlatPaths(std::path::PathBuf::from("/synthetic"))),
                hosts: Arc::new(hosts),
            });
            let fake = services.hosts.get::<Arc<WorldBox>>().unwrap().0.clone();
            let shell = fake.w().shell;
            let shell_generation = RendererGeneration::new();
            if register_shell {
                insert_view(
                    &views,
                    Sender {
                        view: shell.view,
                        window: shell.window,
                        surface: Surface::Shell,
                    },
                    shell_generation.clone(),
                );
            }
            let provided = Rc::new(Provided::default());
            let state = probe_state(&services, provided.clone()).unwrap();
            let effects = services.hosts.get::<OwnedEffectsHost>().unwrap().clone();
            Self {
                services,
                provided,
                state,
                fake,
                effects,
                views,
                ui,
                shell,
                shell_generation,
            }
        }

        fn new(case: Value, queued_ui: bool, register_shell: bool) -> Self {
            Self::build(case, queued_ui, register_shell, |_| {}, |_| {})
        }

        fn queued() -> Self {
            Self::new(json!({}), true, true)
        }

        fn owner(&self) -> NativeRequestOwner {
            self.effects
                .capture_owner(self.shell.view, &self.shell_generation)
                .unwrap()
        }

        #[cfg(unix)]
        fn captured_saved_shell(&self) -> Rc<dyn super::super::host::CapturedSavedShell> {
            let hooks = self
                .provided
                .all::<dyn TabHooks>()
                .into_iter()
                .next()
                .unwrap();
            hooks.capture_saved_shell(self.shell, self.owner()).unwrap()
        }

        #[cfg(unix)]
        fn commit_saved_fixture(
            &self,
            surface: Surface,
            filename: &str,
            bytes: &[u8],
        ) -> (
            shell_ipc_common::testkit::TempDir,
            ContractSavedPublication,
            NativeSavedInput,
            CancelToken,
            CancelToken,
        ) {
            use shell_contract::ipc::{
                NativeSaveDestination, NativeSaveSelection, NativeSavedInput,
            };
            let dir = shell_ipc_common::testkit::TempDir::new("probe-saved", filename);
            let path = dir.path().join(filename);
            let mut document_owner = self.owner();
            document_owner.context = document_owner
                .context
                .with_document_lease(RendererGeneration::new());
            let binding = NativeInvocationIssuer::new(CancelToken::default())
                .issue_existing_document_save(
                    surface,
                    self.shell.view,
                    NativeSaveSelection::ExactPath(path.clone()),
                    document_owner,
                    CancelToken::default(),
                )
                .unwrap();
            let selection = NativeSaveDestination::from_exact_selection(binding).unwrap();
            let cancel = CancelToken::default();
            let pending = CancelToken::default();
            let parent = std::fs::File::open(dir.path()).unwrap();
            let write = self
                .effects
                .begin_native_direct_write(
                    &selection,
                    &[],
                    &cancel,
                    &pending,
                    &[],
                    file_commit::prepare_direct(&parent, &path).unwrap(),
                )
                .unwrap();
            let written = match write.write_owned(bytes.to_vec()) {
                Ok(written) => written,
                Err(_) => panic!("fixture write failed"),
            };
            let (output, snapshot) = match written.finish(self.effects.as_ref()) {
                shell_contract::ipc::DirectWriteCompletion::Committed {
                    publication,
                    snapshot,
                } => (publication, snapshot),
                _ => panic!("fixture publication failed"),
            };
            let input = NativeSavedInput::from_written_snapshot(output.clone(), snapshot).unwrap();
            (dir, output, input, cancel, pending)
        }
        #[cfg(unix)]
        fn make_spare(
            &self,
        ) -> (
            super::RetainedSpareBinding,
            ViewId,
            Arc<FixtureClosure>,
            Rc<ProbeSpareActor>,
        ) {
            let view = self.fake.w().make_view();
            let generation = RendererGeneration::new();
            let closure = fixture_reserve(&self.fake, view, generation.clone());
            closure
                .reservation
                .with_initial_owner(&closure.owner, |_| Ok(()))
                .unwrap();
            let owner =
                fixture_register_owner(&self.fake, view, &generation, Surface::Sheets).unwrap();
            let token = Arc::new(());
            {
                let mut w = self.fake.w();
                w.generated_epochs.insert(view, generation.clone());
                w.generated_epoch_tokens.insert(view, token.clone());
            }
            let actor = Rc::new(ProbeSpareActor {
                fake: self.fake.clone(),
                view,
                reservation: closure.reservation.clone(),
                epoch: generation,
                token,
                owner: Rc::new(RefCell::new(Some(closure.owner.clone()))),
                state: Rc::new(RefCell::new(ProbeSpareState {
                    owner: closure.owner.clone(),
                    closing: false,
                })),
            });
            let mut ready = fixture_ready(&self.fake, view, ());
            ready.reservation.registration = super::NativeBrowserRegistration::Registered(owner);
            let spare = super::RetainedSpareBinding::new(
                ready.reservation,
                Rc::default(),
                Some(actor.clone()),
            );
            (spare, view, closure, actor)
        }
    }

    #[test]
    fn first_shell_registration_delivers_only_the_exact_event_once() {
        let events = ProbeShellRegistration::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let result = seen.clone();
        events
            .arm(
                ViewId(7),
                WindowId(3),
                Box::new(move |event| {
                    if let Some(event) = event {
                        result.lock().unwrap().push(event);
                    }
                }),
            )
            .unwrap();
        let generation = RendererGeneration::new();
        events.registered(
            Sender {
                view: ViewId(7),
                window: WindowId(3),
                surface: Surface::Docs,
            },
            generation.clone(),
        );
        events.registered(
            Sender {
                view: ViewId(8),
                window: WindowId(3),
                surface: Surface::Shell,
            },
            generation.clone(),
        );
        assert!(seen.lock().unwrap().is_empty());
        let sender = Sender {
            view: ViewId(7),
            window: WindowId(3),
            surface: Surface::Shell,
        };
        events.registered(sender, generation.clone());
        events.registered(sender, RendererGeneration::new());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0.view, sender.view);
        assert!(seen[0].1.same_generation(&generation));
    }

    #[test]
    fn generated_open_cancelled_before_admission_starts_no_view() {
        let f = ProbeFixture::queued();
        let owner = f.owner();
        let next_view = f.fake.w().next_view;
        let cancel = CancelToken::default();
        cancel.cancel();
        let (result, done) = rc_slot();
        f.state.open_generated_editor_owned(
            super::super::open::GeneratedEditorOpen::Generate {
                target: GenerateHandoffTarget::Slides,
                handoff: json!({"text": "fixture"}),
                opener: Some(main_core::shell::projects::new_documents::NewDocumentOpener::Home),
            },
            owner.clone(),
            cancel,
            Box::new(move |reply| done(reply.map(|tab| tab.view()))),
        );
        f.ui.run();
        assert!(
            matches!(&*result.borrow(), Some(Err(error)) if error == "The initialized tab operation is no longer active")
        );
        assert_eq!(f.fake.w().next_view, next_view);
        assert!(f.fake.w().generated.is_empty());

        let pending = CancelToken::default();
        pending.cancel();
        let (result, done) = rc_slot();
        f.state.open_initialized_editor_owned(
            main_core::shell::tab_manager::EditorOpen::Slides { path: None },
            owner,
            Vec::new(),
            CancelToken::default(),
            pending,
            Some(main_core::shell::projects::new_documents::NewDocumentOpener::Home),
            Box::new(move |reply| done(reply.map(|tab| tab.view()))),
        );
        f.ui.run();
        assert!(
            matches!(&*result.borrow(), Some(Err(error)) if error == "The initialized tab operation is no longer active")
        );
        assert_eq!(f.fake.w().next_view, next_view);
        assert!(f.fake.w().generated.is_empty());
    }

    #[test]
    fn canceled_generated_open_retires_its_view_and_preserves_existing_tab() {
        let f = ProbeFixture::queued();
        let owner = f.owner();
        let request = || super::super::open::GeneratedEditorOpen::Generate {
            target: GenerateHandoffTarget::Slides,
            handoff: json!({"text": "fixture"}),
            opener: None,
        };
        let (first, first_done) = rc_slot();
        f.state.open_generated_editor_owned(
            request(),
            owner.clone(),
            CancelToken::default(),
            Box::new(move |result| {
                first_done(result.map(|tab| (tab.tab_id().to_owned(), tab.view())))
            }),
        );
        for _ in 0..64 {
            if first.borrow().is_some() {
                break;
            }
            f.ui.run();
        }
        let (existing_id, existing_view) = first.borrow_mut().take().unwrap().unwrap();
        let existing_generation = f.services.views.renderer_generation(existing_view).unwrap();
        let cancel = CancelToken::default();
        let (second, second_done) = rc_slot();
        f.state.open_generated_editor_owned(
            request(),
            owner,
            cancel.clone(),
            Box::new(move |result| second_done(result.map(|tab| tab.view()))),
        );
        let generated = {
            let inner = f.state.inner.borrow();
            let manager = inner.manager.as_ref().unwrap();
            let active = manager.list().into_iter().find(|tab| tab.active).unwrap();
            assert_ne!(active.id, existing_id);
            manager.web_contents_for_tab(&active.id).unwrap()
        };
        assert!(second.borrow().is_none());
        cancel.cancel();
        for _ in 0..64 {
            f.ui.run();
            f.state.drain_creation_cleanups();
        }
        assert!(matches!(&*second.borrow(), Some(Err(_))));
        assert!(f.fake.view_destroyed(generated));
        assert!(!f.fake.w().generated.contains_key(&generated));
        let inner = f.state.inner.borrow();
        let manager = inner.manager.as_ref().unwrap();
        assert!(
            manager
                .list()
                .iter()
                .all(|tab| manager.web_contents_for_tab(&tab.id) != Some(generated))
        );
        assert_eq!(
            manager.web_contents_for_tab(&existing_id),
            Some(existing_view)
        );
        assert!(existing_generation.is_active());
        assert!(!f.fake.view_destroyed(existing_view));
    }

    #[test]
    fn help_open_cancelled_before_admission_starts_no_view() {
        let f = ProbeFixture::queued();
        let owner = f.owner();
        let next_view = f.fake.w().next_view;
        let cancel = CancelToken::default();
        cancel.cancel();
        let (result, done) = rc_slot();
        f.state.open_help_owned(
            Some("diagram".into()),
            owner,
            cancel,
            CancelToken::default(),
            Box::new(move |reply| done(reply.map_err(|error| error.0))),
        );
        f.ui.run();
        assert!(matches!(&*result.borrow(), Some(Err(_))));
        assert_eq!(f.fake.w().next_view, next_view);
    }

    #[cfg(unix)]
    #[test]
    fn saved_creator_adopts_then_registers_before_scripted_input_completion() {
        use shell_contract::ipc::NativeSavedPath;
        let f = ProbeFixture::new(json!({"savedLoadAnswers":["applied"]}), false, true);
        let (_dir, output, input, cancel, pending) =
            f.commit_saved_fixture(Surface::Docs, "saved.docx", b"synthetic saved input");
        let captured = f.captured_saved_shell();
        let rollback: super::EditorSeedRollbackStore = Rc::default();
        let prepared = captured
            .prepare_fresh(
                &ViewSpec::Docs { path: None },
                input.clone(),
                NativeSavedPath::Selected(output.clone()),
                vec![],
                cancel,
                pending.clone(),
                vec![],
                rollback.clone(),
            )
            .unwrap();
        let view = prepared.target.view();
        assert!(!f.fake.w().kinds.contains_key(&view.0));
        let adopted = Rc::new(Cell::new(false));
        let registered = Rc::new(Cell::new(false));
        let (adopted_cb, registered_cb) = (adopted.clone(), registered.clone());
        let (fake_adopt, fake_reg) = (f.fake.clone(), f.fake.clone());
        let (result, done) = rc_slot();
        (prepared.start)(
            Box::new(move |target, transition, actor| {
                assert_eq!(target.view(), view);
                assert!(transition.matches(target.reservation()));
                actor(&mut || {
                    assert!(!fake_adopt.w().kinds.contains_key(&view.0));
                    adopted_cb.set(true);
                    Ok(())
                })
            }),
            Box::new(move |target, owner, transition, register| {
                assert_eq!(target.view(), owner.view);
                assert!(transition.matches(target.reservation()));
                assert!(fake_reg.w().kinds.contains_key(&view.0));
                registered_cb.set(true);
                register()
            }),
            unused_cleanup(),
            Box::new(done),
        );
        assert!(adopted.get() && registered.get());
        let ready = match result.borrow_mut().take() {
            Some(Ok(ready)) => ready,
            _ => panic!("fixture saved load did not complete"),
        };
        assert!(matches!(
            ready.view.outcome,
            SavedDocumentLoadOutcome::Applied
        ));
        assert_eq!(ready.view.document.target().view(), view);
        assert_eq!(rollback.borrow().len(), 1);
        let cancelled = CancelToken::default();
        let refused = captured
            .prepare_fresh(
                &ViewSpec::Docs { path: None },
                input,
                NativeSavedPath::Selected(output),
                vec![],
                cancelled.clone(),
                pending,
                vec![],
                rollback,
            )
            .unwrap();
        let refused_view = refused.target.view();
        cancelled.cancel();
        let denied = Rc::new(Cell::new(false));
        let denied_slot = denied.clone();
        (refused.start)(
            Box::new(|_, _, _| panic!("cancelled adoption must not run")),
            Box::new(|_, _, _, _| panic!("cancelled registration must not run")),
            unused_cleanup(),
            Box::new(move |value| denied_slot.set(value.is_err())),
        );
        assert!(denied.get());
        assert!(!f.fake.w().kinds.contains_key(&refused_view.0));
    }

    #[cfg(unix)]
    #[test]
    fn saved_spare_replaces_its_browser_owner_and_installs_the_barrier_before_load() {
        use shell_contract::ipc::NativeSavedPath;
        let f = ProbeFixture::new(json!({"savedLoadAnswers":["applied"]}), false, true);
        let (_dir, output, input, cancel, pending) =
            f.commit_saved_fixture(Surface::Sheets, "saved.xlsx", b"synthetic saved workbook");
        let captured = f.captured_saved_shell();
        let (spare, view, closure, actor) = f.make_spare();
        let original_browser = closure.owner.clone();
        let rollback: super::EditorSeedRollbackStore = Rc::default();
        let prepared = captured
            .prepare_spare(
                &spare,
                input.clone(),
                NativeSavedPath::Selected(output.clone()),
                vec![],
                cancel,
                pending.clone(),
                vec![],
                rollback.clone(),
            )
            .unwrap();
        let target = prepared.target.clone();
        assert_eq!(target.view(), view);
        assert!(prepared.spare_actor.is_some());
        assert!(!target.browser().same_owner(&original_browser));
        assert!(prepared.binding.owner.same_owner(target.browser()));
        assert!(!f.fake.w().saved_barriers.contains_key(&view));
        assert!(rollback.borrow().is_empty());
        let (adopted, registered) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (adopted_cb, registered_cb) = (adopted.clone(), registered.clone());
        let (fake_adopt, fake_reg) = (f.fake.clone(), f.fake.clone());
        let transition_original = original_browser.clone();
        let (result, done) = rc_slot();
        (prepared.start)(
            Box::new(move |target, transition, actor| {
                assert!(transition.matches_owner(&transition_original));
                assert!(transition.proposes_owner(target.browser()));
                assert!(!fake_adopt.w().saved_barriers.contains_key(&view));
                actor(&mut || {
                    adopted_cb.set(true);
                    Ok(())
                })
            }),
            Box::new(move |target, owner, transition, register| {
                assert_eq!(owner.view, view);
                assert!(transition.matches_owner(target.browser()));
                assert!(fake_reg.w().saved_barriers.contains_key(&view));
                registered_cb.set(true);
                register()
            }),
            unused_cleanup(),
            Box::new(done),
        );
        assert!(adopted.get() && registered.get());
        let Some(Ok(ready)) = result.borrow_mut().take() else {
            panic!("fixture saved spare load did not complete");
        };
        assert!(matches!(
            ready.view.outcome,
            SavedDocumentLoadOutcome::Applied
        ));
        assert!(ready.view.document.target().same_target(&target));
        assert!(ready.reservation.owner.same_owner(target.browser()));
        assert!(matches!(
            ready.reservation.registration,
            super::NativeBrowserRegistration::Registered(_)
        ));
        assert!(actor.state.borrow().owner.same_owner(target.browser()));
        assert!(f.fake.w().saved_barriers.contains_key(&view));
        assert_eq!(rollback.borrow().len(), 2);

        let (spare, refused_view, refused_closure, refused_actor) = f.make_spare();
        let cancelled = CancelToken::default();
        let refused_rollback: super::EditorSeedRollbackStore = Rc::default();
        let refused = captured
            .prepare_spare(
                &spare,
                input,
                NativeSavedPath::Selected(output),
                vec![],
                cancelled.clone(),
                pending,
                vec![],
                refused_rollback.clone(),
            )
            .unwrap();
        cancelled.cancel();
        let (denied, denied_done) = rc_slot();
        (refused.start)(
            Box::new(|_, _, _| panic!("cancelled spare adoption must not run")),
            Box::new(|_, _, _, _| panic!("cancelled spare registration must not run")),
            unused_cleanup(),
            Box::new(denied_done),
        );
        let Some(Err(failure)) = denied.borrow_mut().take() else {
            panic!("cancelled spare must fail without cleanup");
        };
        assert!(matches!(
            failure.cleanup,
            ViewCreationCleanupState::Complete
        ));
        assert!(!f.fake.w().saved_barriers.contains_key(&refused_view));
        assert!(refused_rollback.borrow().is_empty());
        assert!(
            refused_actor
                .state
                .borrow()
                .owner
                .same_owner(&refused_closure.owner)
        );
        assert!(
            refused_closure
                .reservation
                .with_owner(&refused_closure.owner, |_| Ok(()))
                .is_ok()
        );
    }

    #[test]
    fn late_registered_shell_installs_only_its_original_startup() {
        let registration = Arc::new(ProbeShellRegistration::default());
        let reg = registration.clone();
        let f = ProbeFixture::build(json!({}), false, false, |h| h.insert(reg), |_| {});
        assert!(f.state.spare_creator_authority.borrow().is_none());
        let sender = Sender {
            view: ViewId(1),
            window: WindowId(1),
            surface: Surface::Shell,
        };
        let generation = RendererGeneration::new();
        insert_view(&f.views, sender, generation.clone());
        registration.registered(sender, generation.clone());
        let root = f.state.spare_creator_authority.borrow().clone().unwrap();
        assert!(
            root.startup_owner()
                .unwrap()
                .context
                .renderer()
                .unwrap()
                .same_generation(&generation)
        );
        let world = f.services.hosts.get::<Arc<WorldBox>>().unwrap();
        assert!(
            install_registered_shell(
                &f.state,
                f.views.as_ref(),
                &f.effects,
                world,
                sender,
                generation.clone()
            )
            .is_ok()
        );
        assert!(
            install_registered_shell(
                &f.state,
                f.views.as_ref(),
                &f.effects,
                world,
                sender,
                RendererGeneration::new()
            )
            .is_err()
        );
        assert!(
            root.startup_owner()
                .unwrap()
                .context
                .renderer()
                .unwrap()
                .same_generation(&generation)
        );
    }

    #[test]
    fn real_tabs_cleanup_waits_for_async_retry_and_reports_each_drain() {
        let f = ProbeFixture::new(json!({}), false, false);
        let state = f.state;
        type CloseDone = Box<dyn FnOnce(Result<NativeBrowserRetirement, String>) + Send>;
        type RollbackDone = Box<dyn FnOnce(Result<(), String>)>;
        let close = Arc::new(Mutex::new(None::<CloseDone>));
        let close_slot = close.clone();
        let cleanup: ViewCreationCleanup =
            Arc::new(move |done| *close_slot.lock().unwrap() = Some(done));
        let generation = RendererGeneration::new();
        let (issuer, reservation) = NativeClosureIssuer::new(ViewId(88), generation.clone());
        let rollback = Rc::new(RefCell::new(None::<RollbackDone>));
        let rollback_slot = rollback.clone();
        let rollback_fn = Rc::new(
            move |proof: Option<NativeBrowserRetirement>, done: RollbackDone| {
                assert!(proof.as_ref().is_some_and(|proof| closed_matches(
                    proof,
                    &reservation,
                    ViewId(88),
                    &generation
                )));
                *rollback_slot.borrow_mut() = Some(done);
            },
        );
        let replies = Rc::new(Cell::new(0));
        let (replied, completed) = (replies.clone(), replies.clone());
        state.retain_creation_cleanup_with_rollback(
            Some(cleanup),
            None,
            Some(rollback_fn),
            Box::new(move |_: &str| {
                if replied.get() == 0 {
                    replied.set(1);
                }
            }),
            Box::new(move || {
                if completed.get() == 0 {
                    completed.set(1);
                }
            }),
        );
        let (first, sink) = rc_slot();
        state.cancel_creations_and_drain(Box::new(sink));
        assert!(first.borrow().is_none());
        close.lock().unwrap().take().unwrap()(Err("close failed".into()));
        assert!(matches!(&*first.borrow(), Some(Err(_))));
        assert_eq!(replies.get(), 1);
        let (second, sink) = rc_slot();
        state.cancel_creations_and_drain(Box::new(sink));
        close.lock().unwrap().take().unwrap()(Ok(NativeBrowserRetirement::Closed(issuer.closed())));
        assert!(second.borrow().is_none());
        rollback.borrow_mut().take().unwrap()(Err("rollback failed".into()));
        assert!(matches!(&*second.borrow(), Some(Err(_))));
        let (third, sink) = rc_slot();
        state.cancel_creations_and_drain(Box::new(sink));
        assert!(third.borrow().is_none());
        rollback.borrow_mut().take().unwrap()(Ok(()));
        assert!(matches!(&*third.borrow(), Some(Ok(()))));
        assert_eq!(replies.get(), 1);
    }

    #[test]
    fn generated_preclose_joins_callers_and_retries_after_failure() {
        type BarrierDone = Box<dyn FnOnce(Result<(), String>) + Send>;
        let fake = empty_fake();
        let view = ViewId(97);
        let generation = RendererGeneration::new();
        let created = fixture_reserve(&fake, view, generation.clone());
        let gate = Arc::new(FixturePreclose::default());
        let cleanup = fixture_preclose_cleanup(&fake, view, gate.clone());
        let pending = Arc::new(Mutex::new(None::<BarrierDone>));
        let slot = pending.clone();
        let barrier: super::GeneratedPrecloseBarrier =
            Arc::new(move |done| *slot.lock().unwrap() = Some(done));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let observed = failures.clone();
        let retry = gate
            .install(
                fixture_cleanup(&fake, view),
                barrier,
                Arc::new(move |error| observed.lock().unwrap().push(error)),
            )
            .unwrap();
        let results = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..2 {
            let results = results.clone();
            cleanup(Box::new(move |result| results.lock().unwrap().push(result)));
        }
        assert!(results.lock().unwrap().is_empty());
        pending.lock().unwrap().take().unwrap()(Err("drain failed".into()));
        assert_eq!(results.lock().unwrap().len(), 2);
        assert!(results.lock().unwrap().iter().all(Result::is_err));
        assert_eq!(failures.lock().unwrap().as_slice(), &["drain failed"]);
        let (observed, sink) = sync_slot();
        created.subscribe(sink);
        retry();
        assert!(observed.lock().unwrap().is_none());
        pending.lock().unwrap().take().unwrap()(Ok(()));
        assert!(observed.lock().unwrap().as_ref().unwrap().matches(
            &created.reservation,
            view,
            &generation
        ));
    }

    #[test]
    fn fixture_close_replays_original_receipt_after_terminal() {
        let fake = empty_fake();
        let view = ViewId(99);
        let generation = RendererGeneration::new();
        let state = fixture_reserve(&fake, view, generation.clone());
        let ready = fixture_ready(&fake, view, view);
        let (received, sink) = sync_slot();
        (ready.cleanup)(Box::new(move |result| sink(result.unwrap())));
        let (replay, sink) = sync_slot();
        (ready.closure)(sink).unwrap();
        let original = received.lock().unwrap();
        let later = replay.lock().unwrap();
        assert!(closed_matches(
            original.as_ref().unwrap(),
            &state.reservation,
            view,
            &generation
        ));
        assert!(closed_matches(
            later.as_ref().unwrap(),
            &state.reservation,
            view,
            &generation
        ));
        let (_, forged) = NativeClosureIssuer::new(view, generation.clone());
        assert!(!closed_matches(
            later.as_ref().unwrap(),
            &forged,
            view,
            &generation
        ));
    }

    #[test]
    fn unstarted_saved_reservation_closes_only_its_own_fixture() {
        let fake = empty_fake();
        let view = fake.w().make_view();
        let generation = RendererGeneration::new();
        let closure = fixture_reserve(&fake, view, generation.clone());
        let (observed, sink) = sync_slot();
        closure.subscribe(sink);
        drop(ProbeUnstartedSaved {
            fake: fake.clone(),
            view,
            closure: closure.clone(),
            armed: true,
        });
        assert!(!generation.is_active());
        assert!(observed.lock().unwrap().as_ref().unwrap().matches(
            &closure.reservation,
            view,
            &generation
        ));
        assert!(!fake.w().closures.contains_key(&view));

        let reused = fake.w().make_view();
        let stale = fixture_reserve(&fake, reused, RendererGeneration::new());
        let successor = fixture_reserve(&fake, reused, RendererGeneration::new());
        drop(ProbeUnstartedSaved {
            fake: fake.clone(),
            view: reused,
            closure: stale,
            armed: true,
        });
        assert!(
            fake.w()
                .closures
                .get(&reused)
                .is_some_and(|current| Arc::ptr_eq(current, &successor))
        );
        assert!(successor.created.is_active());
    }

    #[test]
    fn generated_seed_commits_only_after_manager_and_rolls_back_exact_token() {
        use super::super::host::SpareSeedPlan;
        let fake = empty_fake();
        let view = fake.w().make_view();
        let generation = RendererGeneration::new();
        let closure = fixture_reserve(&fake, view, generation.clone());
        let rollback: super::EditorSeedRollbackStore = Rc::default();
        let mut plan = prepare_probe_seed(
            &fake,
            view,
            &generation,
            &closure.reservation,
            Some(EditorSeed::Generate(json!({"fixture": true}))),
            None,
            None,
            &rollback,
        )
        .unwrap();
        assert!(
            closure
                .reservation
                .with_initial_owner(&closure.owner, |transition| {
                    plan.with_validated(transition, &closure.owner, &mut || {
                        Err("manager rejected".into())
                    })
                })
                .is_err()
        );
        assert!(!fake.w().generated.contains_key(&view));
        closure
            .reservation
            .with_initial_owner(&closure.owner, |transition| {
                plan.with_validated(transition, &closure.owner, &mut || {
                    assert!(!fake.w().generated.contains_key(&view));
                    Ok(())
                })
            })
            .unwrap();
        plan.after_commit(&CancelToken::default()).unwrap();
        assert!(fake.w().generated.contains_key(&view));
        let (done, sink) = rc_slot();
        rollback.borrow()[0].rollback(Box::new(sink));
        assert!(matches!(&*done.borrow(), Some(Ok(()))));
        assert!(!fake.w().generated.contains_key(&view));
    }

    #[test]
    fn superseded_cleanup_retains_failed_receipt_for_retry() {
        struct Receipt {
            reservation: NativeClosureReservation,
            owner: NativeBrowserOwner,
            calls: Rc<Cell<usize>>,
        }
        impl super::EditorSeedRollback for Receipt {
            fn retire_closed(
                &self,
                _: NativeClosureReceipt,
                done: Box<dyn FnOnce(Result<(), String>)>,
            ) {
                done(Err("wrong path".into()));
            }
            fn retire_adopted(
                &self,
                _: NativeClosureReceipt,
                done: Box<dyn FnOnce(Result<(), String>)>,
            ) {
                done(Err("wrong path".into()));
            }
            fn retire_superseded(
                &self,
                proof: NativeBrowserSuperseded,
                done: Box<dyn FnOnce(Result<(), String>)>,
            ) {
                if !proof.matches(&self.reservation, &self.owner) {
                    return done(Err("wrong proof".into()));
                }
                self.calls.set(self.calls.get() + 1);
                done(if self.calls.get() == 1 {
                    Err("retry".into())
                } else {
                    Ok(())
                });
            }
            fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
                done(Err("wrong path".into()));
            }
        }
        let (_issuer, reservation, owner) =
            NativeClosureIssuer::new_with_owner(ViewId(77), RendererGeneration::new());
        reservation.with_initial_owner(&owner, |_| Ok(())).unwrap();
        let (_, proof, ()) = reservation
            .prepare_replacement(&owner)
            .unwrap()
            .commit(|_, _| Ok(()))
            .unwrap();
        let calls = Rc::new(Cell::new(0));
        let receipt = Rc::new(Receipt {
            reservation,
            owner,
            calls: calls.clone(),
        });
        let drain = ProbeSupersededDrain {
            state: Rc::new(RefCell::new(ProbeSupersededState {
                receipts: vec![receipt],
                proof: Some(proof),
                running: false,
            })),
        };
        let (first, first_done) = rc_slot();
        drain.begin(Box::new(first_done));
        assert!(matches!(&*first.borrow(), Some(Err(_))));
        assert_eq!(drain.state.borrow().receipts.len(), 1);
        let (second, second_done) = rc_slot();
        drain.begin(Box::new(second_done));
        assert!(matches!(&*second.borrow(), Some(Ok(()))));
        assert!(drain.state.borrow().receipts.is_empty());
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn fixture_old_cleanup_cannot_close_a_replaced_view() {
        let fake = empty_fake();
        let view = ViewId(98);
        fixture_reserve(&fake, view, RendererGeneration::new());
        let old_close = fixture_cleanup(&fake, view);
        let successor = fixture_reserve(&fake, view, RendererGeneration::new());
        let (result, sink) = sync_slot();
        old_close(sink);
        assert!(matches!(&*result.lock().unwrap(), Some(Err(_))));
        assert!(!fake.view_destroyed(view));
        assert!(successor.state.lock().unwrap().receipt.is_none());
    }

    #[test]
    fn fixture_window_observation_rejects_changed_revision() {
        let proof = FixtureWindowProof::new(WindowId(7), "before".into());
        let reservation = super::WindowReservation::new(WindowId(7), proof);
        let (observed, sink) = sync_slot();
        reservation.observe(Box::new(move |result| sink(result.unwrap())));
        let observed = observed.lock().unwrap().take().unwrap();
        assert!(
            super::super::window_snapshot::with_window_observations(
                std::slice::from_ref(&observed),
                || ()
            )
            .is_ok()
        );
        reservation.set_title("after").unwrap();
        assert!(
            super::super::window_snapshot::with_window_observations(&[observed], || ()).is_err()
        );
    }

    #[test]
    fn saved_detached_slides_title_uses_the_slides_policy() {
        use main_core::shell::detached_windows::DetachedWindowOptions;
        let sender = Sender {
            view: ViewId(42),
            window: WindowId(2),
            surface: Surface::Slides,
        };
        let f = ProbeFixture::build(json!({}), true, false, |_| {}, |v| v.add_sender(sender));
        let generation = f.views.renderer_generation(sender.view).unwrap();
        let state = f.state;
        let services = f.services;
        let ui = f.ui;
        {
            let mut inner = state.inner.borrow_mut();
            let super::super::state::Inner {
                detached, bridge, ..
            } = &mut *inner;
            detached.create(
                bridge,
                DetachedWindowOptions {
                    view: sender.view,
                    binding: super::RetainedSpareBinding::new(
                        fixture_ready(&empty_fake(), sender.view, ()).reservation,
                        Rc::default(),
                        None,
                    ),
                    kind: TabKind::Slides,
                    title: "Before".into(),
                    file_path: Some("/saved.pptx".into()),
                    tear_off_at: None,
                },
            );
        }
        let windows = services.hosts.get::<WindowsHostRef>().unwrap().clone();
        let effects = services.hosts.get::<OwnedEffectsHost>().unwrap().clone();
        let owner = effects.capture_owner(sender.view, &generation).unwrap();
        let set_title = |slides: bool, title: &str| {
            let (result, sink) = rc_slot();
            if slides {
                state.set_slides_document_title_owned(
                    title.into(),
                    owner.clone(),
                    owner.clone(),
                    CancelToken::default(),
                    CancelToken::default(),
                    effects.clone(),
                    Box::new(sink),
                );
            } else {
                state.set_document_title_owned(
                    title.into(),
                    owner.clone(),
                    owner.clone(),
                    CancelToken::default(),
                    CancelToken::default(),
                    effects.clone(),
                    Box::new(sink),
                );
            }
            result
        };
        assert!(matches!(
            &*set_title(false, "Regular").borrow(),
            Some(Ok(()))
        ));
        assert_eq!(windows.window_state(WindowId(2)).title, "Before");
        let result = set_title(true, "Slides");
        assert!(result.borrow().is_none());
        ui.run();
        assert!(matches!(&*result.borrow(), Some(Ok(()))));
        assert_eq!(windows.window_state(WindowId(2)).title, "Slides");
        let result = set_title(true, "Stale");
        let world = services.hosts.get::<Arc<WorldBox>>().unwrap();
        {
            let mut world = world.0.w();
            let window = world.windows.get_mut(&2).unwrap();
            window.proof.update(|state| state.destroyed = true);
            window.proof = FixtureWindowProof::new(WindowId(2), "Successor".into());
        }
        ui.run();
        assert!(matches!(&*result.borrow(), Some(Err(_))));
        assert_eq!(windows.window_state(WindowId(2)).title, "Successor");
    }

    #[test]
    fn fixture_command_requires_the_selected_surface_and_path() {
        let spec = ViewSpec::Docs {
            path: Some("/selected.docx"),
        };
        let selected = NativeEditorCommand::OpenFile {
            surface: Surface::Docs,
            path: "/selected.docx".into(),
        };
        let wrong_path = NativeEditorCommand::OpenFile {
            surface: Surface::Docs,
            path: "/other.docx".into(),
        };
        let wrong_surface = NativeEditorCommand::OpenFile {
            surface: Surface::Slides,
            path: "/selected.docx".into(),
        };
        assert!(fixture_command_matches(&spec, &selected));
        assert!(!fixture_command_matches(&spec, &wrong_path));
        assert!(!fixture_command_matches(&spec, &wrong_surface));
    }

    #[test]
    fn sheets_creation_does_not_guess_the_workbook_path() {
        let spec = ViewSpec::Sheets {
            opening_workbook: Some(true),
        };
        assert!(fixture_command_matches(
            &spec,
            &NativeEditorCommand::OpenFile {
                surface: Surface::Sheets,
                path: "/selected.xlsx".into(),
            }
        ));
        assert!(!fixture_command_matches(
            &spec,
            &NativeEditorCommand::NewDocument {
                surface: Surface::Sheets,
                directory: None,
            }
        ));
    }

    #[test]
    fn canceled_native_command_does_not_create_a_probe_view() {
        let fake = empty_fake();
        let shutdown = CancelToken::default();
        let cancel = CancelToken::default();
        let command = NativeEditorCommand::NewDocument {
            surface: Surface::Docs,
            directory: None,
        };
        let operation =
            NativeInvocationIssuer::new(shutdown).issue_command(command.clone(), cancel.clone());
        cancel.cancel();
        let called = Cell::new(false);
        let result = fixture_native_command(
            &fake,
            &operation,
            &command,
            &RendererGeneration::new(),
            &[],
            &cancel,
            &CancelToken::default(),
            || {
                called.set(true);
                Ok(ViewId(99))
            },
            Box::new(|_, _, _, _| Ok(())),
        );
        assert!(result.is_err());
        assert!(!called.get());
    }
}
