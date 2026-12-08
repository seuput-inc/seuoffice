//! A shell without Tauri for this crate's tests: the registry checks every
//! registration as the shell's start-up check does. The core queue is pumped
//! until asynchronous work replies, events are recorded, and userData is fresh.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

use serde_json::{Value, json};
use shell_contract::channels::Surface;
use shell_contract::editors::{DocumentEditors, SaveMode, Then};
use shell_contract::hosts::{
    Contents, ContentsHost, Dialogs, DialogsHost, FileDialog, MainWindow, MainWindowHost,
    MessageBox, MessageBoxAnswer, OsShell, OsShellHost,
};
use shell_contract::ipc::{CallContext, Reply, Responder, Sender, Target};
use shell_contract::runtime::{CancelToken, Services, Thread};
use shell_contract::{Hosts, IpcError, IpcValue, RequestId, ViewId, WindowId};
use shell_ipc_common::testkit::{
    FakeEvents, FakeViews, FolderPaths, InlineThread, InlineWorkers, temp_dir,
};

pub use shell_ipc_common::testkit::TestRegistry as FakeRegistry;

use crate::handler::error;
use crate::probe::{self, ProbeLog};

/// The shared hosts (batch W's in the shell), faked from the same config:
/// `savePath` answers a save dialog (null cancels), `contentsPrint`
/// `{ "ok": bool, "error": string }` and `pdf` the sender's own print calls,
/// `mainView` the shell window's view
struct Shared {
    config: Value,
    log: ProbeLog,
}

impl Shared {
    fn log(&self, line: Value) {
        self.log.lock().unwrap().push(line)
    }
}

impl Dialogs for Shared {
    shell_contract::synthetic_dialog_methods!();

    fn open(&self, _parent: Option<WindowId>, _options: &FileDialog) -> Option<Vec<PathBuf>> {
        None
    }

    fn save(&self, _parent: Option<WindowId>, options: &FileDialog) -> Option<PathBuf> {
        let default_path = options
            .default_path
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.log(json!(["saveDialog", default_path]));
        self.config
            .get("savePath")
            .and_then(Value::as_str)
            .map(PathBuf::from)
    }

    fn message(&self, _parent: Option<WindowId>, options: &MessageBox) -> MessageBoxAnswer {
        self.log(json!(["messageBox", options.message]));
        MessageBoxAnswer {
            response: 0,
            checkbox_checked: false,
        }
    }

    fn error(&self, title: &str, content: &str) {
        self.log(json!(["errorBox", title, content]))
    }
}

impl OsShell for Shared {
    fn open_external(&self, url: &str) -> Result<(), String> {
        self.log(json!(["openExternal", url]));
        Ok(())
    }

    fn open_path(&self, path: &Path) -> String {
        self.log(json!(["openPath", path.display().to_string()]));
        self.config
            .get("openPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }

    fn show_item_in_folder(&self, path: &Path) {
        self.log(json!(["showItemInFolder", path.display().to_string()]))
    }

    fn trash_item(&self, _path: &Path) -> Result<(), String> {
        Ok(())
    }

    fn trash_item_authorized(
        &self,
        path: &Path,
        admit: &mut dyn FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
    ) -> Result<(), String> {
        admit(&mut || self.trash_item(path))
    }
}

impl Contents for Shared {
    shell_contract::synthetic_owned_contents_methods!();

    fn window_of(&self, view: ViewId) -> Option<WindowId> {
        Some(WindowId(view.0))
    }

    fn capture_png(&self, _view: ViewId) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }

    fn print_to_pdf(&self, view: ViewId, options: IpcValue) -> Result<Vec<u8>, String> {
        self.log(json!([
            "contentsPrintToPDF",
            view.0,
            format!("{options:?}")
        ]));
        match self.config.get("pdfError").and_then(Value::as_str) {
            Some(err) => Err(err.to_owned()),
            None => Ok(b"%PDF-fake".to_vec()),
        }
    }

    fn print(&self, view: ViewId, options: IpcValue) -> Result<bool, String> {
        self.log(json!(["contentsPrint", view.0, format!("{options:?}")]));
        let print = self.config.get("print");
        let success = print
            .and_then(|p| p.get("success"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let reason = print
            .and_then(|p| p.get("failureReason"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match (success, reason) {
            (true, _) => Ok(true),
            (false, "") => Ok(false),
            (false, reason) => Err(reason.to_owned()),
        }
    }

    fn zoom_factor(&self, _view: ViewId) -> f64 {
        1.0
    }

    fn set_zoom_factor(&self, _view: ViewId, _factor: f64) {}

    fn focus(&self, view: ViewId) {
        self.log(json!(["focus", view.0]))
    }

    fn close_window(&self, _window: WindowId) {}
}

impl MainWindow for Shared {
    fn view(&self) -> Option<ViewId> {
        self.config
            .get("mainView")
            .and_then(Value::as_u64)
            .map(|v| ViewId(v as u32))
    }

    fn window(&self) -> Option<WindowId> {
        self.view().map(|v| WindowId(v.0))
    }
}

/// The document batches' editors as the tests need them, from the config:
/// `sheetsViews` (views with a workbook), `htmlPaths` and `hwpPaths` (a
/// view's document file), `hwpGrants` (a view's Save As PDF path, taken
/// once) and `tornDown` (docs views whose writer is gone)
struct FakeEditors(
    Rc<Value>,
    Rc<std::cell::RefCell<Vec<u32>>>,
    Surface,
    shell_contract::hosts::synthetic::SyntheticSavedActors,
    shell_contract::hosts::OwnedEffectsHost,
);

impl FakeEditors {
    fn by_view(&self, key: &str, view: ViewId) -> Option<&Value> {
        self.0.get(key)?.get(view.0.to_string())
    }

    fn listed(&self, key: &str, view: ViewId) -> bool {
        self.0
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|v| v.as_u64() == Some(u64::from(view.0))))
    }

    fn admit_native_save(
        &self,
        view: ViewId,
        binding: &shell_contract::ipc::NativeExistingDocumentBinding,
        cancel: &CancelToken,
        pending: &CancelToken,
        matches_selection: impl Fn(&shell_contract::ipc::NativeSaveSelection) -> bool,
    ) -> Result<(), String> {
        self.4
            .with_existing_document_save_effect(binding, &[], cancel, pending, &mut || {
                let ok = matches!(
                    binding.operation().selection(),
                    shell_contract::ipc::NativeInvocationSelection::NativeCommand(
                        shell_contract::ipc::NativeEditorCommand::SaveDocument {
                            view: selected,
                            selection,
                            ..
                        }
                    ) if *selected == view && matches_selection(selection)
                );
                if !ok || !self.owns(view) {
                    return Err("The synthetic editor save selection changed".into());
                }
                Ok(())
            })
    }
}

impl DocumentEditors for FakeEditors {
    fn saved_surface(&self) -> Surface {
        self.2
    }

    fn prepare_saved_document(
        &self,
        target: shell_contract::ipc::NativeSavedTarget,
    ) -> Result<Box<dyn shell_contract::editors::PreparedSavedDocument>, IpcError> {
        if target.surface() != self.2 {
            return Err(error("The saved target has another editor family"));
        }
        self.3.prepare(target)
    }

    fn load_saved_document(
        &self,
        document: shell_contract::ipc::NativeSavedDocument,
        then: Then<shell_contract::editors::SavedDocumentLoadOutcome>,
    ) {
        self.3.load(document, &self.4, then);
    }

    fn owns(&self, view: ViewId) -> bool {
        self.3.owns(view)
            || match self.2 {
                Surface::Sheets => self.listed("sheetsViews", view),
                Surface::Docs => self.listed("tornDown", view),
                Surface::Hwp => {
                    self.listed("hwpNativePending", view)
                        || ["hwpPaths", "hwpGrants"]
                            .iter()
                            .any(|key| self.by_view(key, view).is_some())
                }
                Surface::Html => self.by_view("htmlPaths", view).is_some(),
                _ => false,
            }
    }

    fn capture_document_owner(
        &self,
        _view: ViewId,
        native: shell_contract::ipc::NativeRequestOwner,
    ) -> Result<shell_contract::ipc::NativeRequestOwner, IpcError> {
        Ok(native)
    }

    fn request_save(&self, _view: ViewId, _mode: SaveMode, then: Then<bool>) {
        then(Ok(true))
    }

    fn request_save_owned(
        &self,
        view: ViewId,
        mode: SaveMode,
        _origin: shell_contract::ipc::NativeRequestOwner,
        _cancel: CancelToken,
        then: Then<bool>,
    ) {
        self.request_save(view, mode, then)
    }

    fn request_save_native(
        &self,
        view: ViewId,
        mode: SaveMode,
        binding: shell_contract::ipc::NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<bool>,
    ) {
        let result = self.admit_native_save(
            view,
            &binding,
            &cancel,
            &pending,
            |s| matches!(s, shell_contract::ipc::NativeSaveSelection::Mode(m) if *m == mode),
        );
        match result {
            Ok(()) => self.request_save(view, mode, then),
            Err(message) => then(Err(error(message))),
        }
    }

    fn request_close(&self, _view: ViewId, _parent: Option<WindowId>, then: Then<bool>) {
        then(Ok(true))
    }

    fn request_close_owned(
        &self,
        view: ViewId,
        parent: Option<WindowId>,
        _origin: shell_contract::ipc::NativeRequestOwner,
        _cancel: CancelToken,
        then: Then<bool>,
    ) {
        self.request_close(view, parent, then)
    }

    fn read_text(&self, _view: ViewId, then: Then<String>) {
        then(Ok(String::new()))
    }

    fn save_to_path(&self, _view: ViewId, _path: PathBuf, then: Then<()>) {
        then(Ok(()))
    }

    fn save_to_path_owned(
        &self,
        view: ViewId,
        path: PathBuf,
        _origin: shell_contract::ipc::NativeRequestOwner,
        _cancel: CancelToken,
        then: Then<()>,
    ) {
        self.save_to_path(view, path, then)
    }

    fn save_to_path_native(
        &self,
        view: ViewId,
        path: PathBuf,
        binding: shell_contract::ipc::NativeExistingDocumentBinding,
        cancel: CancelToken,
        pending: CancelToken,
        then: Then<()>,
    ) {
        let result = self.admit_native_save(
            view,
            &binding,
            &cancel,
            &pending,
            |s| matches!(s, shell_contract::ipc::NativeSaveSelection::ExactPath(p) if p == &path),
        );
        match result {
            Ok(()) => self.save_to_path(view, path, then),
            Err(message) => then(Err(error(message))),
        }
    }

    fn file_renamed(&self, _view: ViewId, _old_path: &Path, _new_path: &Path) {}

    fn file_renamed_owned(
        &self,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        _origin: &shell_contract::ipc::NativeRequestOwner,
        _destination: &shell_contract::ipc::NativeRequestOwner,
        _cancel: &CancelToken,
        _pending: &CancelToken,
        then: Then<()>,
    ) {
        self.file_renamed(view, old_path, new_path);
        then(Ok(()))
    }

    fn file_renamed_many_owned_extra(
        &self,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        origin: &shell_contract::ipc::NativeRequestOwner,
        destination: &shell_contract::ipc::NativeRequestOwner,
        participants: &[shell_contract::ipc::NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<()>,
    ) {
        let mut captured = participants.to_vec();
        captured.push(destination.clone());
        let additional = additional.iter().collect::<Vec<_>>();
        let result = shell_contract::hosts::synthetic::with_owned_effect_many_extra(
            origin,
            &captured,
            cancel,
            pending,
            &additional,
            &mut || {
                self.file_renamed(view, old_path, new_path);
                Ok(())
            },
        );
        then(result.map_err(error));
    }

    fn file_renamed_existing_document(
        &self,
        view: ViewId,
        old: &Path,
        new: &Path,
        authority: &shell_contract::ipc::NativeSaveRevisionAuthority,
        expected_path: &Path,
        destination: &shell_contract::ipc::NativeRequestOwner,
        participants: &[shell_contract::ipc::NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<Option<shell_contract::ipc::NativeSaveRevisionReceipt>>,
    ) {
        let mut captured = participants.to_vec();
        captured.push(destination.clone());
        let additional = additional.iter().collect::<Vec<_>>();
        let result = authority.snapshot().and_then(|snapshot| {
            if snapshot.selection().path() != expected_path {
                return Err("The native save path changed".into());
            }
            self.4.with_native_save_revision_snapshot_effect(
                &snapshot,
                &captured,
                cancel,
                pending,
                &additional,
                &mut || {
                    if destination.view != view || !self.owns(view) {
                        return Err("The synthetic editor was replaced".into());
                    }
                    self.file_renamed(view, old, new);
                    Ok(())
                },
            )
        });
        then(result.map(|()| None).map_err(error));
    }

    fn file_renamed_recovery(
        &self,
        view: ViewId,
        old: &Path,
        new: &Path,
        receipt: &shell_contract::ipc::RecoverySeedReceipt,
        receiver: &shell_contract::ipc::NativeRequestOwner,
        destination: &shell_contract::ipc::NativeRequestOwner,
        participants: &[shell_contract::ipc::NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        then: Then<()>,
    ) {
        let mut captured = participants.to_vec();
        captured.push(destination.clone());
        let result = shell_contract::hosts::synthetic::with_recovery_open_many(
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
        then(result.map_err(error));
    }

    fn export_request(&self, _view: ViewId, _format: &str) {}

    fn document_path(&self, view: ViewId) -> Option<PathBuf> {
        ["htmlPaths", "hwpPaths"]
            .iter()
            .find_map(|key| self.by_view(key, view)?.as_str())
            .map(PathBuf::from)
    }

    fn take_pdf_grant(&self, view: ViewId) -> Option<PathBuf> {
        let mut taken_views = self.1.borrow_mut();
        let taken = taken_views.contains(&view.0);
        taken_views.push(view.0);
        if taken {
            return None;
        }
        self.by_view("hwpGrants", view)?.as_str().map(PathBuf::from)
    }

    fn take_native_headless_pdf_grant(
        &self,
        view: ViewId,
        _native: Option<&shell_contract::ipc::NativeContext>,
    ) -> Result<Option<shell_contract::editors::NativeHeadlessPdfGrant>, String> {
        if self.listed("hwpNativePending", view) {
            Err("hwp: native headless request is not authenticated".into())
        } else {
            Ok(None)
        }
    }

    fn torn_down(&self, view: ViewId) -> bool {
        self.listed("tornDown", view)
    }
}

/// Core thread queue with condvar wakeup so worker threads can unblock `Probe::call_many`.
#[derive(Default)]
struct CoreThread {
    queue: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    wake: Condvar,
}

impl Thread for CoreThread {
    fn post(&self, job: Box<dyn FnOnce() + Send>) {
        self.queue.lock().unwrap().push(job);
        self.wake.notify_one();
    }

    fn is_current(&self) -> bool {
        true
    }
}

impl CoreThread {
    fn drain(&self) {
        loop {
            let jobs = std::mem::take(&mut *self.queue.lock().unwrap());
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                job()
            }
        }
    }
}

/// One test's shell with batch M registered
pub struct Probe {
    pub registry: FakeRegistry,
    pub events: Arc<FakeEvents>,
    pub services: Services,
    /// the case's host log: the M fakes' lines and the shared hosts'
    pub log: ProbeLog,
    core: Arc<CoreThread>,
    dir: PathBuf,
}

/// The sender of a call: view `n` in window `n`, of `surface`
pub fn sender(n: u32, surface: Surface) -> Sender {
    Sender {
        view: ViewId(n),
        window: WindowId(n),
        surface,
    }
}

impl Probe {
    /// A shell whose M hosts answer from `config` (the `hosts.m` object of
    /// probe.rs), with these views open, and batch M registered
    pub fn new(config: Value, views: Vec<Sender>) -> Self {
        let dir = temp_dir("shell-ipc-m", "probe");
        for sub in ["userData", "temp", "home", "documents"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let mut hosts = Hosts::default();
        let log = probe::insert(&mut hosts, &config);
        let shared = Arc::new(Shared {
            config: config.clone(),
            log: log.clone(),
        });
        hosts.insert::<DialogsHost>(shared.clone());
        hosts.insert::<OsShellHost>(shared.clone());
        hosts.insert::<ContentsHost>(shared.clone());
        hosts.insert::<MainWindowHost>(shared);
        let core = Arc::new(CoreThread::default());
        let events = Arc::new(FakeEvents::default());
        let fake_views = Arc::new(FakeViews::default());
        for s in views {
            fake_views.add_sender(s);
        }
        let services = shell_contract::hosts::synthetic::SyntheticOwnedEffects::install(Services {
            ui: Arc::new(InlineThread::non_current()),
            core: core.clone(),
            workers: Arc::new(InlineWorkers),
            events: events.clone(),
            views: fake_views,
            paths: Arc::new(FolderPaths(dir.clone())),
            hosts: Arc::new(hosts),
        });
        let mut registry = FakeRegistry::default();
        let config = Rc::new(config);
        let effects = services
            .hosts
            .get::<shell_contract::hosts::OwnedEffectsHost>()
            .expect("synthetic ownership service is installed")
            .clone();
        let grants = Rc::new(std::cell::RefCell::new(Vec::new()));
        for surface in [Surface::Sheets, Surface::Docs, Surface::Hwp, Surface::Html] {
            registry
                .provided
                .add::<dyn DocumentEditors>(Rc::new(FakeEditors(
                    config.clone(),
                    grants.clone(),
                    surface,
                    shell_contract::hosts::synthetic::SyntheticSavedActors::default(),
                    effects.clone(),
                )));
        }
        crate::register(&mut registry, &services).expect("batch M registers");
        Probe {
            registry,
            events,
            services,
            log,
            core,
            dir,
        }
    }

    /// The host log so far, one line per call, and forget it: a line's
    /// strings as they are, a list of strings joined by spaces, any other
    /// value as JSON, all joined by spaces
    pub fn take_calls(&self) -> Vec<String> {
        let lines = std::mem::take(&mut *self.log.lock().unwrap());
        render(&lines)
    }

    /// As [`Probe::take_calls`], keeping the log
    pub fn peek_calls(&self) -> Vec<String> {
        render(&self.log.lock().unwrap())
    }

    pub fn user_data(&self) -> PathBuf {
        self.dir.join("userData")
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }

    /// Calls `channel` as `from` would and returns the answer once every job
    /// the call posted has run. A handler that never answered panics.
    pub fn call(&self, from: Sender, channel: &str, args: Vec<IpcValue>) -> Reply {
        self.call_many(from, channel, vec![args]).pop().unwrap()
    }

    pub fn call_many(&self, from: Sender, channel: &str, calls: Vec<Vec<IpcValue>>) -> Vec<Reply> {
        let (_, handler) = self
            .registry
            .handlers
            .get(channel)
            .unwrap_or_else(|| panic!("no handler for {channel}"));
        let mut slots = Vec::with_capacity(calls.len());
        for args in calls {
            let slot: Arc<Mutex<Option<Reply>>> = Arc::default();
            let answer = slot.clone();
            let core = self.core.clone();
            let cx = CallContext {
                sender: from,
                request: Some(RequestId(1)),
                cancel: CancelToken::default(),
                native: None,
            };
            handler.call(
                &cx,
                args,
                Responder::new(move |reply| {
                    let previous = answer.lock().unwrap().replace(reply);
                    assert!(previous.is_none(), "answered twice");
                    let _guard = core.queue.lock().unwrap();
                    core.wake.notify_one();
                }),
            );
            slots.push(slot);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            self.core.drain();
            let queue = self.core.queue.lock().unwrap();
            if slots.iter().all(|slot| slot.lock().unwrap().is_some()) {
                return slots
                    .into_iter()
                    .map(|slot| slot.lock().unwrap().take().unwrap())
                    .collect();
            }
            let now = std::time::Instant::now();
            assert!(now < deadline, "{channel} did not answer");
            if queue.is_empty() {
                drop(self.core.wake.wait_timeout(queue, deadline - now).unwrap());
            }
        }
    }

    /// The events emitted so far, and forget them
    pub fn take_events(&self) -> Vec<(Target, &'static str, Vec<IpcValue>)> {
        self.events.take()
    }
}

fn render(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            let items = line.as_array().cloned().unwrap_or_default();
            items
                .iter()
                .map(|item| match item {
                    Value::String(s) => s.clone(),
                    Value::Array(list) if list.iter().all(Value::is_string) => list
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
