//! Shared test harness fakes and helpers for `shell-ipc-a` unit tests.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use shell_contract::hosts::{Dialogs, FileDialog, MessageBox, MessageBoxAnswer};
use shell_contract::ipc::{CallContext, Responder, Sender, Target};
use shell_contract::runtime::{
    AppPaths, CancelToken, PathName, RendererGeneration, Thread, Views, Workers,
};
use shell_contract::{IpcError, IpcValue, Surface, ViewId, WindowId};
pub use shell_ipc_common::testkit::*;

pub use crate::secrets::FakeSafeStorage;

/// `mpsc`-backed [`Thread`] whose posted jobs are pumped by the paired [`JobPump`].
pub struct ChannelThread {
    jobs: mpsc::Sender<Job>,
    owner: Option<ThreadId>,
}

/// Receiver half of a [`ChannelThread`].
pub struct JobPump(pub mpsc::Receiver<Job>);

impl ChannelThread {
    pub fn pair() -> (Arc<Self>, JobPump) {
        let (jobs, rx) = mpsc::channel();
        (
            Arc::new(Self {
                jobs,
                owner: Some(thread::current().id()),
            }),
            JobPump(rx),
        )
    }

    pub fn pair_non_current() -> (Arc<Self>, JobPump) {
        let (jobs, rx) = mpsc::channel();
        (Arc::new(Self { jobs, owner: None }), JobPump(rx))
    }
}

impl Thread for ChannelThread {
    fn post(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    fn is_current(&self) -> bool {
        self.owner.is_some_and(|id| thread::current().id() == id)
    }
}

impl JobPump {
    pub fn try_recv(&self) -> Result<Job, mpsc::TryRecvError> {
        self.0.try_recv()
    }

    pub fn drain(&self) {
        while let Ok(job) = self.0.try_recv() {
            job();
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<Job> {
        self.0.recv_timeout(timeout).ok()
    }

    pub fn wait_until(&self, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + timeout;
        loop {
            self.drain();
            if done() {
                return true;
            }
            let now = Instant::now();
            if now >= end {
                return false;
            }
            let step = (end - now).min(Duration::from_millis(10));
            if let Ok(job) = self.0.recv_timeout(step) {
                job();
            }
        }
    }

    pub fn run_until(&self, timeout: Duration, done: impl FnMut() -> bool) {
        assert!(self.wait_until(timeout, done), "timed out");
    }
}

/// Queue implementing both [`Thread`] and [`Workers`] with condvar wakeups.
pub struct CondvarQueue {
    pub queue: Mutex<VecDeque<Job>>,
    pub wake: Condvar,
    owner: Option<ThreadId>,
    always_current: bool,
}

impl CondvarQueue {
    pub fn current_thread() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            owner: Some(thread::current().id()),
            always_current: false,
        }
    }

    pub fn always_current() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            owner: None,
            always_current: true,
        }
    }

    pub fn non_current() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            owner: None,
            always_current: false,
        }
    }

    pub fn run_next(&self) -> bool {
        let job = self.queue.lock().unwrap().pop_front();
        match job {
            Some(job) => {
                job();
                true
            }
            None => false,
        }
    }

    pub fn run_all(&self) {
        while self.run_next() {}
    }

    pub fn len(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    pub fn pump_until(&self, ms: u64, mut until: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.run_all();
            if until() {
                return true;
            }
            let now = Instant::now();
            if now >= end {
                return false;
            }
            let guard = self.queue.lock().unwrap();
            if guard.is_empty() {
                let _ = self
                    .wake
                    .wait_timeout(guard, (end - now).min(Duration::from_millis(20)))
                    .unwrap();
            }
        }
    }
}

impl Thread for CondvarQueue {
    fn post(&self, job: Job) {
        self.queue.lock().unwrap().push_back(job);
        self.wake.notify_all();
    }

    fn is_current(&self) -> bool {
        self.always_current || self.owner.is_some_and(|id| thread::current().id() == id)
    }
}

impl Workers for CondvarQueue {
    fn spawn(&self, job: Job) {
        self.post(job);
    }
}

/// [`Workers`] spawning real OS threads while counting live tasks.
#[derive(Default)]
pub struct CountedWorkers(pub Arc<AtomicUsize>);

impl Workers for CountedWorkers {
    fn spawn(&self, job: Job) {
        let busy = self.0.clone();
        busy.fetch_add(1, Ordering::SeqCst);
        thread::spawn(move || {
            job();
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

/// Configurable subfolder [`AppPaths`] matching per-module test directory layouts.
pub struct SubPaths {
    pub root: PathBuf,
    home: Option<&'static str>,
    user_data: Option<&'static str>,
    temp: Option<&'static str>,
    downloads: Option<PathBuf>,
    fallback: Option<&'static str>,
}

impl SubPaths {
    fn new(
        root: PathBuf,
        home: Option<&'static str>,
        user_data: Option<&'static str>,
        temp: Option<&'static str>,
        downloads: Option<PathBuf>,
        fallback: Option<&'static str>,
    ) -> Self {
        Self {
            root,
            home,
            user_data,
            temp,
            downloads,
            fallback,
        }
    }

    pub fn tmp(root: PathBuf) -> Self {
        Self::new(root, None, None, Some("tmp"), None, None)
    }
    pub fn tmp_user_data(root: PathBuf) -> Self {
        Self::new(root, None, Some("userData"), Some("tmp"), None, None)
    }
    pub fn home_tmp(root: PathBuf) -> Self {
        Self::new(root, Some("home"), None, Some("tmp"), None, None)
    }
    pub fn home_tmp_user_data(root: PathBuf) -> Self {
        Self::new(
            root,
            Some("home"),
            Some("userData"),
            Some("tmp"),
            None,
            None,
        )
    }
    pub fn temp_user_data(root: PathBuf) -> Self {
        Self::new(root, None, Some("userData"), Some("temp"), None, None)
    }
    pub fn skills(root: PathBuf) -> Self {
        Self::new(
            root,
            Some("home"),
            Some("data"),
            Some("temp"),
            None,
            Some("other"),
        )
    }
    pub fn downloads(user_data: PathBuf, downloads: PathBuf) -> Self {
        Self::new(user_data, None, None, None, Some(downloads), None)
    }
}

impl AppPaths for SubPaths {
    fn path(&self, name: PathName) -> PathBuf {
        let fallback = || {
            self.fallback
                .map_or_else(|| self.root.clone(), |s| self.root.join(s))
        };
        let sub = |s: Option<&'static str>| s.map_or_else(fallback, |s| self.root.join(s));
        match name {
            PathName::Home => sub(self.home),
            PathName::UserData => sub(self.user_data),
            PathName::Temp => sub(self.temp),
            PathName::Downloads => self.downloads.clone().unwrap_or_else(fallback),
            _ => fallback(),
        }
    }
}

type ViewListener = Box<dyn Fn(ViewId) + Send + Sync>;
type ReplaceListener = Box<dyn Fn(ViewId, RendererGeneration) + Send + Sync>;

/// Open-world [`Views`] where every view is live until [`OpenViews::destroy`] is called.
pub struct OpenViews {
    window: WindowId,
    surface: Surface,
    gone: Mutex<HashSet<ViewId>>,
    cancels: Mutex<HashMap<u32, CancelToken>>,
    listeners: Mutex<Vec<ViewListener>>,
    generations: Mutex<HashMap<ViewId, RendererGeneration>>,
    replacements: Mutex<Vec<ReplaceListener>>,
}

impl OpenViews {
    pub fn new(window: WindowId, surface: Surface) -> Self {
        Self {
            window,
            surface,
            gone: Mutex::new(HashSet::new()),
            cancels: Mutex::new(HashMap::new()),
            listeners: Mutex::new(Vec::new()),
            generations: Mutex::new(HashMap::new()),
            replacements: Mutex::new(Vec::new()),
        }
    }

    pub fn cancel_of(&self, view: u32) -> CancelToken {
        self.cancels
            .lock()
            .unwrap()
            .entry(view)
            .or_default()
            .clone()
    }

    pub fn destroy(&self, view: ViewId) {
        self.gone.lock().unwrap().insert(view);
        if let Some(generation) = self.generations.lock().unwrap().remove(&view) {
            generation.revoke();
        }
        self.cancel_of(view.0).cancel();
        for listener in self.listeners.lock().unwrap().iter() {
            listener(view);
        }
    }
}

impl Views for OpenViews {
    fn sender_of(&self, view: ViewId) -> Option<Sender> {
        (!self.gone.lock().unwrap().contains(&view)).then_some(Sender {
            view,
            window: self.window,
            surface: self.surface,
        })
    }

    fn all(&self) -> Vec<Sender> {
        Vec::new()
    }

    fn on_destroyed(&self, listener: ViewListener) {
        self.listeners.lock().unwrap().push(listener);
    }

    fn renderer_generation(&self, view: ViewId) -> Option<RendererGeneration> {
        if self.gone.lock().unwrap().contains(&view) {
            return None;
        }
        Some(
            self.generations
                .lock()
                .unwrap()
                .entry(view)
                .or_default()
                .clone(),
        )
    }

    fn on_renderer_replaced(&self, listener: ReplaceListener) {
        self.replacements.lock().unwrap().push(listener);
    }
}

/// Fake [`crate::shell_ai_prefs::ShellUi`] with mutable locale and home-tab counter.
pub struct FakeShellUi {
    pub locale: Mutex<String>,
    pub shown: Mutex<u32>,
}

impl FakeShellUi {
    pub fn new(locale: impl Into<String>) -> Self {
        Self {
            locale: Mutex::new(locale.into()),
            shown: Mutex::new(0),
        }
    }
}

impl crate::shell_ai_prefs::ShellUi for FakeShellUi {
    fn document_locale(&self) -> String {
        self.locale.lock().unwrap().clone()
    }

    fn show_home_tab(&self) {
        *self.shown.lock().unwrap() += 1;
    }
}

/// Scripted [`Dialogs`] that records structured open/save/message calls.
#[derive(Default)]
pub struct RecordingDialogs {
    pub opens: Mutex<VecDeque<Option<Vec<PathBuf>>>>,
    pub saves: Mutex<VecDeque<Option<PathBuf>>>,
    pub message_response: usize,
    pub seen_open: Mutex<Vec<(Option<WindowId>, FileDialog)>>,
    pub seen_save: Mutex<Vec<(Option<WindowId>, FileDialog)>>,
    pub seen_message: Mutex<Vec<(Option<WindowId>, MessageBox)>>,
}

impl Dialogs for RecordingDialogs {
    shell_contract::synthetic_dialog_methods!();

    fn open(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<Vec<PathBuf>> {
        self.seen_open
            .lock()
            .unwrap()
            .push((parent, options.clone()));
        self.opens.lock().unwrap().pop_front().flatten()
    }

    fn save(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<PathBuf> {
        self.seen_save
            .lock()
            .unwrap()
            .push((parent, options.clone()));
        self.saves.lock().unwrap().pop_front().flatten()
    }

    fn message(&self, parent: Option<WindowId>, options: &MessageBox) -> MessageBoxAnswer {
        self.seen_message
            .lock()
            .unwrap()
            .push((parent, options.clone()));
        MessageBoxAnswer {
            response: self.message_response,
            checkbox_checked: false,
        }
    }

    fn error(&self, _: &str, _: &str) {}
}

/// Build a basic [`CallContext`] for a view/window/surface.
pub fn call_context(view: u32, window: u32, surface: Surface) -> CallContext {
    CallContext {
        sender: Sender {
            view: ViewId(view),
            window: WindowId(window),
            surface,
        },
        request: None,
        cancel: CancelToken::default(),
        native: None,
    }
}

/// Shared slot holding a single asynchronous IPC reply.
pub type ReplySlot = Arc<Mutex<Option<Result<IpcValue, IpcError>>>>;

/// Create a [`Responder`] paired with a mutex slot receiving its reply.
pub fn capture_reply() -> (Responder, ReplySlot) {
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let responder = Responder::new(Box::new(move |result| {
        *out.lock().unwrap() = Some(result);
    }));
    (responder, slot)
}

/// Invoke a synchronous handler with a synthetic [`CallContext`] and return its reply.
pub fn call_sync(
    view: u32,
    window: u32,
    surface: Surface,
    f: impl FnOnce(&CallContext, Responder),
) -> Result<IpcValue, IpcError> {
    let cx = call_context(view, window, surface);
    let (responder, slot) = capture_reply();
    f(&cx, responder);
    slot.lock().unwrap().take().expect("answered")
}

pub fn obj(entries: &[(&str, IpcValue)]) -> IpcValue {
    IpcValue::Object(
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    )
}

pub fn s(text: &str) -> IpcValue {
    IpcValue::String(text.to_owned())
}

pub fn b(on: bool) -> IpcValue {
    IpcValue::Bool(on)
}

pub fn n(value: f64) -> IpcValue {
    IpcValue::Number(value)
}

pub fn field_of(value: &IpcValue, key: &str) -> Option<IpcValue> {
    match value {
        IpcValue::Object(entries) => entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone()),
        _ => None,
    }
}

/// Filter recorded [`FakeEvents`] for one channel.
pub fn events_on(events: &FakeEvents, channel: &str) -> Vec<(Target, Vec<IpcValue>)> {
    events
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, name, _)| *name == channel)
        .map(|(target, _, args)| (*target, args.clone()))
        .collect()
}
