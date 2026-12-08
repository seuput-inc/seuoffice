//! Shared test & probe fakes for `shell-contract` runtime traits and shared hosts.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use shell_contract::hosts::{
    Clipboard, Contents, Dialogs, FileDialog, MainWindow, MessageBox, MessageBoxAnswer, OsShell,
};
use shell_contract::ipc::{
    ChannelKind, EventSink, Handler, RegisterError, Registry, Sender, Target,
};
use shell_contract::provided::Provided;
use shell_contract::runtime::{
    AppPaths, CancelToken, NativeViewRetirementSubscription, NativeViewRetirements,
    NativeViewTerminal, PathName, RendererGeneration, Thread, Views, Workers,
};
use shell_contract::{Batch, CHANNELS, IpcValue, Surface, ViewId, WindowId};

pub type Job = Box<dyn FnOnce() + Send>;
type ViewListener = Arc<dyn Fn(ViewId) + Send + Sync>;
type ReplacementListener = Arc<dyn Fn(ViewId, RendererGeneration) + Send + Sync>;
type TerminalListener = Arc<dyn Fn(NativeViewTerminal) -> Result<(), String> + Send + Sync>;

/// Validate contract start-up registration rules once across all test registries.
pub fn validate_register(
    by: Batch,
    channel: &'static str,
    kind: ChannelKind,
    already_registered: bool,
    reject_event_kind: bool,
) -> Result<(), RegisterError> {
    let spec = CHANNELS
        .iter()
        .find(|spec| spec.name == channel)
        .ok_or(RegisterError::Unknown(channel))?;
    if spec.batch != by {
        return Err(RegisterError::WrongBatch {
            channel,
            owner: spec.batch,
            by,
        });
    }
    if !spec.kinds.contains(&kind) || (reject_event_kind && kind == ChannelKind::Event) {
        return Err(RegisterError::WrongKind { channel, kind });
    }
    if already_registered {
        return Err(RegisterError::Twice(channel));
    }
    Ok(())
}

/// Shared contract-checked [`Registry`] for unit tests.
#[derive(Default)]
pub struct TestRegistry {
    pub handlers: BTreeMap<&'static str, (ChannelKind, Rc<dyn Handler>)>,
    pub provided: Rc<Provided>,
}

impl Registry for TestRegistry {
    fn register(
        &mut self,
        by: Batch,
        channel: &'static str,
        kind: ChannelKind,
        handler: Rc<dyn Handler>,
    ) -> Result<(), RegisterError> {
        validate_register(by, channel, kind, self.handlers.contains_key(channel), true)?;
        self.handlers.insert(channel, (kind, handler));
        Ok(())
    }

    fn provided(&self) -> Rc<Provided> {
        Rc::clone(&self.provided)
    }
}

/// Thread that runs posted jobs immediately on the caller's thread.
pub struct InlineThread {
    pub current: bool,
}

impl InlineThread {
    pub fn current() -> Self {
        Self { current: true }
    }

    pub fn non_current() -> Self {
        Self { current: false }
    }
}

impl Thread for InlineThread {
    fn post(&self, job: Job) {
        job();
    }

    fn is_current(&self) -> bool {
        self.current
    }
}

/// Thread that queues posted jobs until [`QueuedThread::drain`] runs them.
pub struct QueuedThread {
    thread: ThreadId,
    pub queue: Mutex<VecDeque<Job>>,
}

impl QueuedThread {
    pub fn current_thread() -> Self {
        Self {
            thread: std::thread::current().id(),
            queue: Mutex::new(VecDeque::new()),
        }
    }

    pub fn drain(&self) {
        loop {
            let job = self.queue.lock().unwrap().pop_front();
            match job {
                Some(job) => job(),
                None => break,
            }
        }
    }
}

impl Thread for QueuedThread {
    fn post(&self, job: Job) {
        self.queue.lock().unwrap().push_back(job);
    }

    fn is_current(&self) -> bool {
        std::thread::current().id() == self.thread
    }
}

/// Workers that run every spawned job immediately on the caller's thread.
#[derive(Default)]
pub struct InlineWorkers;

impl Workers for InlineWorkers {
    fn spawn(&self, job: Job) {
        job();
    }
}

/// Workers that spawn a real OS thread per job.
#[derive(Default)]
pub struct BackgroundWorkers;

impl Workers for BackgroundWorkers {
    fn spawn(&self, job: Job) {
        std::thread::spawn(job);
    }
}

/// Workers that drop every job without running it.
#[derive(Default)]
pub struct DiscardWorkers;

impl Workers for DiscardWorkers {
    fn spawn(&self, _job: Job) {}
}

/// Workers that queue every spawned job until explicitly drained.
#[derive(Default)]
pub struct DeferredWorkers(pub Mutex<VecDeque<Job>>);

impl DeferredWorkers {
    pub fn run_next(&self) -> bool {
        let job = self.0.lock().unwrap().pop_front();
        if let Some(job) = job {
            job();
            true
        } else {
            false
        }
    }

    pub fn run_all(&self) {
        while self.run_next() {}
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Workers for DeferredWorkers {
    fn spawn(&self, job: Job) {
        self.0.lock().unwrap().push_back(job);
    }
}

/// Workers that run jobs inline (or on a background thread when [`HeldWorkers::background`])
/// unless held via [`HeldWorkers::hold`].
#[derive(Default)]
pub struct HeldWorkers {
    held: Mutex<Option<Vec<Job>>>,
    background: bool,
}

impl HeldWorkers {
    pub fn background() -> Self {
        Self {
            held: Mutex::new(None),
            background: true,
        }
    }

    pub fn hold(&self) {
        *self.held.lock().unwrap() = Some(Vec::new());
    }

    pub fn release(&self) {
        let jobs = self.held.lock().unwrap().take().unwrap_or_default();
        for job in jobs {
            if self.background {
                let _ = std::thread::spawn(job);
            } else {
                job();
            }
        }
    }

    pub fn take_held(&self) -> Vec<Job> {
        self.held.lock().unwrap().take().unwrap_or_default()
    }
}

impl Workers for HeldWorkers {
    fn spawn(&self, job: Job) {
        let mut held = self.held.lock().unwrap();
        match held.as_mut() {
            Some(jobs) => jobs.push(job),
            None => {
                drop(held);
                if self.background {
                    let _ = std::thread::spawn(job);
                } else {
                    job();
                }
            }
        }
    }
}

/// No-op [`Views`] implementation for tests that do not track views.
#[derive(Default)]
pub struct NoViews;

impl Views for NoViews {
    fn sender_of(&self, _: ViewId) -> Option<Sender> {
        None
    }

    fn all(&self) -> Vec<Sender> {
        Vec::new()
    }

    fn on_destroyed(&self, _: Box<dyn Fn(ViewId) + Send + Sync>) {}

    fn renderer_generation(&self, _: ViewId) -> Option<RendererGeneration> {
        None
    }

    fn on_renderer_replaced(&self, _: Box<dyn Fn(ViewId, RendererGeneration) + Send + Sync>) {}
}

/// Full fake [`Views`] tracking senders, renderer generations, browser lifetimes,
/// destroy listeners, and renderer-replacement listeners.
#[derive(Default)]
pub struct FakeViews {
    pub views: Mutex<Vec<Sender>>,
    pub listeners: Mutex<Vec<ViewListener>>,
    pub generations: Mutex<HashMap<ViewId, RendererGeneration>>,
    pub browser_lifetimes: Mutex<HashMap<ViewId, CancelToken>>,
    pub replacements: Mutex<Vec<ReplacementListener>>,
}

impl FakeViews {
    pub fn add(&self, view: ViewId, window: WindowId, surface: Surface) -> Sender {
        let sender = Sender {
            view,
            window,
            surface,
        };
        let mut views = self.views.lock().unwrap();
        if !views.iter().any(|s| s.view == view) {
            views.push(sender);
        }
        drop(views);
        self.generations.lock().unwrap().entry(view).or_default();
        self.browser_lifetimes
            .lock()
            .unwrap()
            .entry(view)
            .or_default();
        sender
    }

    pub fn add_sender(&self, sender: Sender) {
        self.add(sender.view, sender.window, sender.surface);
    }

    pub fn destroy(&self, view: ViewId) {
        self.views.lock().unwrap().retain(|s| s.view != view);
        if let Some(generation) = self.generations.lock().unwrap().remove(&view) {
            generation.revoke();
        }
        if let Some(token) = self.browser_lifetimes.lock().unwrap().remove(&view) {
            token.cancel();
        }
        let listeners = self.listeners.lock().unwrap().clone();
        for listener in listeners {
            listener(view);
        }
    }

    pub fn replace_renderer(&self, view: ViewId) -> RendererGeneration {
        let next = RendererGeneration::new();
        let previous = self.generations.lock().unwrap().insert(view, next.clone());
        if let Some(previous) = previous {
            previous.revoke();
            let listeners = self.replacements.lock().unwrap().clone();
            for listener in listeners {
                listener(view, previous.clone());
            }
        }
        next
    }
}

impl Views for FakeViews {
    fn sender_of(&self, view: ViewId) -> Option<Sender> {
        self.views
            .lock()
            .unwrap()
            .iter()
            .find(|s| s.view == view)
            .copied()
    }

    fn all(&self) -> Vec<Sender> {
        self.views.lock().unwrap().clone()
    }

    fn on_destroyed(&self, listener: Box<dyn Fn(ViewId) + Send + Sync>) {
        self.listeners.lock().unwrap().push(Arc::from(listener));
    }

    fn renderer_generation(&self, view: ViewId) -> Option<RendererGeneration> {
        self.generations.lock().unwrap().get(&view).cloned()
    }

    fn on_renderer_replaced(
        &self,
        listener: Box<dyn Fn(ViewId, RendererGeneration) + Send + Sync>,
    ) {
        self.replacements.lock().unwrap().push(Arc::from(listener));
    }
}

/// Recorded IPC event stream supporting `emit_to_owner_checked` and optional failure injection.
pub struct FakeEvents {
    pub events: Mutex<Vec<(Target, &'static str, Vec<IpcValue>)>>,
    pub next_error: Mutex<Option<String>>,
    views: Option<Arc<dyn Views>>,
}

impl Default for FakeEvents {
    fn default() -> Self {
        Self::untracked()
    }
}

impl FakeEvents {
    pub fn untracked() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            next_error: Mutex::new(None),
            views: None,
        }
    }

    pub fn with_views(views: Arc<dyn Views>) -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            next_error: Mutex::new(None),
            views: Some(views),
        }
    }

    pub fn fail_next(&self, message: impl Into<String>) {
        *self.next_error.lock().unwrap() = Some(message.into());
    }

    pub fn take(&self) -> Vec<(Target, &'static str, Vec<IpcValue>)> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

impl EventSink for FakeEvents {
    fn emit(&self, target: Target, channel: &'static str, args: Vec<IpcValue>) {
        self.events.lock().unwrap().push((target, channel, args));
    }

    fn emit_to_owner_checked(
        &self,
        owner: &shell_contract::ipc::NativeRequestOwner,
        channel: &'static str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        let generation = owner
            .context
            .renderer()
            .filter(|generation| generation.is_active())
            .ok_or_else(|| "renderer generation unavailable".to_owned())?;
        if let Some(views) = &self.views
            && (views.sender_of(owner.view).is_none()
                || !views
                    .renderer_generation(owner.view)
                    .is_some_and(|current| {
                        current.is_active() && current.same_generation(generation)
                    }))
        {
            return Err("renderer generation does not own the view".into());
        }
        if let Some(error) = self.next_error.lock().unwrap().take() {
            return Err(error);
        }
        self.emit(Target::View(owner.view), channel, args);
        Ok(())
    }
}

/// Fake [`NativeViewRetirements`] host with queuing and retry-on-error semantics.
#[derive(Default)]
pub struct FakeNativeRetirements {
    listeners: Mutex<Vec<(Arc<AtomicBool>, TerminalListener)>>,
    pending: Mutex<VecDeque<NativeViewTerminal>>,
}

impl FakeNativeRetirements {
    pub fn emit(&self, event: NativeViewTerminal) {
        self.pending.lock().unwrap().push_back(event);
    }
}

impl NativeViewRetirements for FakeNativeRetirements {
    fn on_native_terminal(
        &self,
        listener: Box<dyn Fn(NativeViewTerminal) -> Result<(), String> + Send + Sync>,
    ) -> NativeViewRetirementSubscription {
        let subscription = NativeViewRetirementSubscription::new();
        self.listeners
            .lock()
            .unwrap()
            .push((subscription.state(), Arc::from(listener)));
        subscription
    }

    fn authenticated_browser_owner(
        &self,
        _: &shell_contract::ipc::NativeRequestOwner,
    ) -> Option<shell_contract::ipc::NativeBrowserOwner> {
        None
    }

    fn drain_native_terminals(&self) -> Result<usize, String> {
        let mut count = 0;
        loop {
            let Some(event) = self
                .pending
                .lock()
                .map_err(|_| "test terminal queue poisoned")?
                .pop_front()
            else {
                break;
            };
            let listeners = self
                .listeners
                .lock()
                .map_err(|_| "test terminal listeners poisoned")?
                .clone();
            for (active, listener) in listeners {
                if active.load(Ordering::Acquire)
                    && let Err(error) = listener(event.clone())
                {
                    self.pending
                        .lock()
                        .map_err(|_| "test terminal queue poisoned")?
                        .push_front(event);
                    return Err(error);
                }
            }
            count += 1;
        }
        Ok(count)
    }

    fn pending_native_terminals(&self) -> Result<usize, String> {
        self.pending
            .lock()
            .map(|pending| pending.len())
            .map_err(|_| "test terminal queue poisoned".into())
    }

    fn wake_native_terminals(&self) {
        let _ = self.drain_native_terminals();
    }
}

/// [`AppPaths`] rooted under a single test directory with standard subfolder names.
pub struct FolderPaths(pub PathBuf);

impl AppPaths for FolderPaths {
    fn path(&self, name: PathName) -> PathBuf {
        let sub = match name {
            PathName::Home => "home",
            PathName::AppData => "appData",
            PathName::UserData => "userData",
            PathName::Temp => "temp",
            PathName::Exe => "exe",
            PathName::Desktop => "desktop",
            PathName::Documents => "documents",
            PathName::Downloads => "downloads",
            PathName::Logs => "logs",
        };
        let dir = self.0.join(sub);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

/// [`AppPaths`] that maps every [`PathName`] directly to one directory (batch A style).
pub struct FlatPaths(pub PathBuf);

impl AppPaths for FlatPaths {
    fn path(&self, _: PathName) -> PathBuf {
        self.0.clone()
    }
}

/// Fake [`MainWindow`] holding an optional view/window id.
#[derive(Default)]
pub struct FakeMainWindow {
    pub view: Mutex<Option<ViewId>>,
    pub window: Mutex<Option<WindowId>>,
}

impl FakeMainWindow {
    pub fn fixed(view: ViewId, window: WindowId) -> Self {
        Self {
            view: Mutex::new(Some(view)),
            window: Mutex::new(Some(window)),
        }
    }
}

impl MainWindow for FakeMainWindow {
    fn view(&self) -> Option<ViewId> {
        *self.view.lock().unwrap()
    }

    fn window(&self) -> Option<WindowId> {
        *self.window.lock().unwrap()
    }
}

/// Fake [`OsShell`] recording every open/reveal/trash call.
#[derive(Default)]
pub struct FakeOsShell {
    pub opened_external: Mutex<Vec<String>>,
    pub opened_paths: Mutex<Vec<PathBuf>>,
    pub revealed: Mutex<Vec<PathBuf>>,
    pub trashed: Mutex<Vec<PathBuf>>,
    pub open_path_error: Mutex<Option<String>>,
    pub open_external_error: Mutex<Option<String>>,
}

impl OsShell for FakeOsShell {
    fn open_external(&self, url: &str) -> Result<(), String> {
        self.opened_external.lock().unwrap().push(url.to_owned());
        match self.open_external_error.lock().unwrap().clone() {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn open_path(&self, path: &std::path::Path) -> String {
        self.opened_paths.lock().unwrap().push(path.to_path_buf());
        self.open_path_error
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_default()
    }

    fn show_item_in_folder(&self, path: &std::path::Path) {
        self.revealed.lock().unwrap().push(path.to_path_buf());
    }

    fn trash_item(&self, path: &std::path::Path) -> Result<(), String> {
        self.trashed.lock().unwrap().push(path.to_path_buf());
        Ok(())
    }

    fn trash_item_authorized(
        &self,
        path: &std::path::Path,
        admit: &mut dyn FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
    ) -> Result<(), String> {
        admit(&mut || self.trash_item(path))
    }
}

/// Fake [`Clipboard`] holding in-memory text, html, and png bytes.
#[derive(Default)]
pub struct FakeClipboard {
    pub text: Mutex<String>,
    pub html: Mutex<String>,
    pub png: Mutex<Vec<u8>>,
}

impl Clipboard for FakeClipboard {
    fn read_text(&self) -> String {
        self.text.lock().unwrap().clone()
    }

    fn write_text(&self, text: &str) {
        *self.text.lock().unwrap() = text.to_owned();
    }

    fn read_html(&self) -> String {
        self.html.lock().unwrap().clone()
    }

    fn write_html(&self, html: &str, text: Option<&str>) {
        *self.html.lock().unwrap() = html.to_owned();
        if let Some(text) = text {
            *self.text.lock().unwrap() = text.to_owned();
        }
    }

    fn read_image_png(&self) -> Vec<u8> {
        self.png.lock().unwrap().clone()
    }

    fn write_image_png(&self, png: &[u8]) {
        *self.png.lock().unwrap() = png.to_vec();
    }

    fn available_formats(&self) -> Vec<String> {
        let mut formats = Vec::new();
        if !self.text.lock().unwrap().is_empty() {
            formats.push("text/plain".to_owned());
        }
        if !self.html.lock().unwrap().is_empty() {
            formats.push("text/html".to_owned());
        }
        if !self.png.lock().unwrap().is_empty() {
            formats.push("image/png".to_owned());
        }
        formats
    }
}

/// Fake [`Dialogs`] with scripted open/save/message queues and call log.
#[derive(Default)]
pub struct FakeDialogs {
    pub log: Mutex<Vec<String>>,
    pub opens: Mutex<VecDeque<Option<Vec<PathBuf>>>>,
    pub saves: Mutex<VecDeque<Option<PathBuf>>>,
    pub messages: Mutex<VecDeque<usize>>,
}

impl Dialogs for FakeDialogs {
    shell_contract::synthetic_dialog_methods!();

    fn open(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<Vec<PathBuf>> {
        self.log
            .lock()
            .unwrap()
            .push(format!("open {parent:?} {options:?}"));
        self.opens.lock().unwrap().pop_front().flatten()
    }

    fn save(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<PathBuf> {
        self.log
            .lock()
            .unwrap()
            .push(format!("save {parent:?} {options:?}"));
        self.saves.lock().unwrap().pop_front().flatten()
    }

    fn message(&self, parent: Option<WindowId>, options: &MessageBox) -> MessageBoxAnswer {
        self.log
            .lock()
            .unwrap()
            .push(format!("message {parent:?} {options:?}"));
        let response = self
            .messages
            .lock()
            .unwrap()
            .pop_front()
            .or(options.cancel_id)
            .unwrap_or(0);
        MessageBoxAnswer {
            response,
            checkbox_checked: false,
        }
    }

    fn error(&self, title: &str, content: &str) {
        self.log
            .lock()
            .unwrap()
            .push(format!("error {title:?} {content:?}"));
    }
}

/// Fake [`Contents`] using `synthetic_owned_contents_methods!()`.
#[derive(Default)]
pub struct FakeContents {
    pub log: Mutex<Vec<String>>,
    pub pdf: Mutex<Option<Vec<u8>>>,
    pub zoom: Mutex<HashMap<ViewId, f64>>,
    pub views: Option<Arc<FakeViews>>,
}

impl FakeContents {
    pub fn with_views(views: Arc<FakeViews>) -> Self {
        Self {
            views: Some(views),
            ..Default::default()
        }
    }
}

impl Contents for FakeContents {
    shell_contract::synthetic_owned_contents_methods!();

    fn window_of(&self, view: ViewId) -> Option<WindowId> {
        self.views
            .as_ref()
            .and_then(|v| v.sender_of(view).map(|s| s.window))
    }

    fn capture_png(&self, view: ViewId) -> Result<Vec<u8>, String> {
        self.log.lock().unwrap().push(format!("capture {view:?}"));
        Ok(b"\x89PNG".to_vec())
    }

    fn print_to_pdf(&self, view: ViewId, options: IpcValue) -> Result<Vec<u8>, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("printToPDF {view:?} {options:?}"));
        Ok(self
            .pdf
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| b"%PDF-1.4\n".to_vec()))
    }

    fn print(&self, view: ViewId, options: IpcValue) -> Result<bool, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("print {view:?} {options:?}"));
        Ok(true)
    }

    fn zoom_factor(&self, view: ViewId) -> f64 {
        *self.zoom.lock().unwrap().get(&view).unwrap_or(&1.0)
    }

    fn set_zoom_factor(&self, view: ViewId, factor: f64) {
        self.zoom.lock().unwrap().insert(view, factor);
    }

    fn focus(&self, view: ViewId) {
        self.log.lock().unwrap().push(format!("focus {view:?}"));
    }

    fn close_window(&self, window: WindowId) {
        self.log
            .lock()
            .unwrap()
            .push(format!("closeWindow {window:?}"));
    }
}

/// Create a fresh unique temporary directory under `std::env::temp_dir()`.
pub fn temp_dir(prefix: &str, name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

/// RAII temporary directory removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(prefix: &str, name: &str) -> Self {
        Self(temp_dir(prefix, name))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
