//! Fakes for the batch's tests and for `ipc-probe`: a registry that applies
//! the shell's start rules, the contract's hosts recording what handlers
//! asked of them, and a call helper that waits for the reply.

use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use main_core::packages::electron_utils::default_save_dir::SaveDirState;
use main_core::packages::electron_utils::dialog_memory::DialogMemory;
use main_core::packages::i18n::Lang;
use shell_contract::hosts::{
    Contents, Dialogs, FileDialog, Hosts, MessageBox, MessageBoxAnswer, OsShell,
};
use shell_contract::ipc::{
    CallContext, ChannelKind, Handler, RegisterError, Registry, Responder, Sender, Target,
};
use shell_contract::provided::Provided;
use shell_contract::runtime::{AppPaths, CancelToken, PathName, Services, Views};
use shell_contract::{
    Batch, ClipboardHost, ContentsHost, DialogsHost, IpcError, IpcValue, MainWindowHost,
    OsShellHost, Surface, ViewId, WindowId,
};

pub use shell_ipc_common::testkit::{
    FakeClipboard, FakeEvents as Events, FakeMainWindow, FakeNativeRetirements, FakeViews,
    HeldWorkers, InlineThread as Inline,
};

use crate::host::{Locale, LocaleHost, RecoveryStateHost};

/// The shell's start rules (contract section 5), with the handlers kept.
#[derive(Default)]
pub struct TestRegistry {
    pub handlers: BTreeMap<&'static str, (ChannelKind, Rc<dyn Handler>)>,
    /// What the batch added for the other batches (its document editors).
    pub provided: Rc<Provided>,
    views: Option<Arc<FakeViews>>,
    owned: Option<shell_contract::hosts::OwnedEffectsHost>,
}

impl Registry for TestRegistry {
    fn register(
        &mut self,
        by: Batch,
        channel: &'static str,
        kind: ChannelKind,
        handler: Rc<dyn Handler>,
    ) -> Result<(), RegisterError> {
        shell_ipc_common::testkit::validate_register(
            by,
            channel,
            kind,
            self.handlers.contains_key(channel),
            true,
        )?;
        self.handlers.insert(channel, (kind, handler));
        Ok(())
    }

    fn provided(&self) -> Rc<Provided> {
        self.provided.clone()
    }
}

impl TestRegistry {
    /// What the shell attaches to a call of a view that has a document: the
    /// native context its owned effects capture for the view's renderer.
    fn captured_context(&self, view: ViewId) -> Option<shell_contract::ipc::NativeContext> {
        let generation = self.views.as_ref()?.renderer_generation(view)?;
        let owner = self.owned.as_ref()?.capture_owner(view, &generation).ok()?;
        Some(owner.context)
    }
}

/// `app.getPath` under one folder: `<root>/<name>` (lowercase, matching D1 tests).
pub struct FolderPaths(pub PathBuf);

impl AppPaths for FolderPaths {
    fn path(&self, name: PathName) -> PathBuf {
        self.0.join(format!("{name:?}").to_lowercase())
    }
}

/// What a fake host was asked, in order, as text.
pub type Log = Arc<Mutex<Vec<String>>>;

/// Dialogs that answer from queues the case fills; an empty queue cancels.
#[derive(Default)]
pub struct FakeDialogs {
    pub log: Log,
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

/// `shell.*` that records into the shared kit log and succeeds.
#[derive(Default)]
pub struct FakeOsShell {
    pub log: Log,
}

impl OsShell for FakeOsShell {
    fn open_external(&self, url: &str) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("openExternal {url}"));
        Ok(())
    }

    fn open_path(&self, path: &Path) -> String {
        self.log
            .lock()
            .unwrap()
            .push(format!("openPath {}", path.display()));
        String::new()
    }

    fn show_item_in_folder(&self, path: &Path) {
        self.log
            .lock()
            .unwrap()
            .push(format!("showItemInFolder {}", path.display()));
    }

    fn trash_item(&self, path: &Path) -> Result<(), String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("trashItem {}", path.display()));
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

/// Web contents: every view sits in the window the case declared for it.
pub struct FakeContents {
    pub log: Log,
    pub views: Arc<FakeViews>,
}

impl Contents for FakeContents {
    shell_contract::synthetic_owned_contents_methods!();

    fn window_of(&self, view: ViewId) -> Option<WindowId> {
        self.views.sender_of(view).map(|s| s.window)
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
        Ok(b"%PDF-1.7".to_vec())
    }

    fn print(&self, view: ViewId, options: IpcValue) -> Result<bool, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("print {view:?} {options:?}"));
        Ok(true)
    }

    fn zoom_factor(&self, _view: ViewId) -> f64 {
        1.0
    }

    fn set_zoom_factor(&self, view: ViewId, factor: f64) {
        self.log
            .lock()
            .unwrap()
            .push(format!("zoom {view:?} {factor}"));
    }

    fn focus(&self, view: ViewId) {
        self.log.lock().unwrap().push(format!("focus {view:?}"));
    }

    fn close_window(&self, window: WindowId) {
        self.log.lock().unwrap().push(format!("close {window:?}"));
    }
}

pub struct FixedLocale(pub Lang);

impl Locale for FixedLocale {
    fn ui_lang(&self) -> Lang {
        self.0
    }
}

/// One test's services and the fakes behind them.
pub struct Kit {
    pub services: Services,
    pub events: Arc<Events>,
    pub views: Arc<FakeViews>,
    pub retirements: Arc<FakeNativeRetirements>,
    pub dialogs: Arc<FakeDialogs>,
    pub os_shell: Arc<FakeOsShell>,
    pub clipboard: Arc<FakeClipboard>,
    pub log: Log,
    pub workers: Arc<HeldWorkers>,
    pub root: PathBuf,
}

impl Kit {
    /// The contract's hosts as fakes, `app.getPath` under `root`, English,
    /// plus whatever `more` inserts (an app's own hosts).
    pub fn new(root: &Path, more: impl FnOnce(&mut Hosts)) -> Kit {
        let log: Log = Arc::default();
        let views = Arc::new(FakeViews::default());
        let retirements = Arc::new(FakeNativeRetirements::default());
        let events = Arc::new(Events::with_views(views.clone()));
        let dialogs = Arc::new(FakeDialogs {
            log: log.clone(),
            ..FakeDialogs::default()
        });
        let os_shell = Arc::new(FakeOsShell { log: log.clone() });
        let clipboard = Arc::new(FakeClipboard::default());
        let mut hosts = Hosts::default();
        hosts.insert::<shell_contract::runtime::NativeViewRetirementsHost>(retirements.clone());
        hosts.insert::<DialogsHost>(dialogs.clone());
        hosts.insert::<OsShellHost>(os_shell.clone());
        hosts.insert::<ClipboardHost>(clipboard.clone());
        hosts.insert::<ContentsHost>(Arc::new(FakeContents {
            log: log.clone(),
            views: views.clone(),
        }));
        hosts.insert::<MainWindowHost>(Arc::new(FakeMainWindow::default()));
        hosts.insert::<LocaleHost>(Arc::new(FixedLocale(Lang::En)));
        hosts.insert::<Arc<Mutex<DialogMemory>>>(Arc::default());
        hosts.insert::<Arc<Mutex<SaveDirState>>>(Arc::default());
        hosts.insert::<RecoveryStateHost>(Arc::new(Mutex::new(
            main_core::packages::electron_utils::recovery_store::SharedRecoveryState::new(
                "0123456789abcdef",
            ),
        )));
        more(&mut hosts);
        let workers = Arc::new(HeldWorkers::default());
        let services = shell_contract::hosts::synthetic::SyntheticOwnedEffects::install(Services {
            ui: Arc::new(Inline::non_current()),
            core: Arc::new(Inline::current()),
            workers: workers.clone(),
            events: events.clone(),
            views: views.clone(),
            paths: Arc::new(FolderPaths(root.to_path_buf())),
            hosts: Arc::new(hosts),
        });
        Kit {
            services,
            events,
            views,
            retirements,
            dialogs,
            os_shell,
            clipboard,
            log,
            workers,
            root: root.to_path_buf(),
        }
    }

    /// A host the kit or `more` inserted, to script or inspect it.
    pub fn host<T: Any + Send + Sync + Clone>(&self) -> T {
        self.services
            .hosts
            .get::<T>()
            .cloned()
            .expect("the kit has this host")
    }

    /// Declares view `id` in window `id` with `surface`.
    pub fn view(&self, id: u32, surface: Surface) -> Sender {
        let sender = Sender {
            view: ViewId(id),
            window: WindowId(id),
            surface,
        };
        {
            let mut views = self.views.views.lock().unwrap();
            views.retain(|existing| existing.view != sender.view);
            views.push(sender);
        }
        let old = self.views.generations.lock().unwrap().insert(
            sender.view,
            shell_contract::runtime::RendererGeneration::new(),
        );
        if let Some(old) = old {
            old.revoke();
            let listeners = self.views.replacements.lock().unwrap().clone();
            for listener in listeners {
                listener(sender.view, old.clone());
            }
        }
        sender
    }

    /// The view is gone: its listeners run, as the shell runs them.
    pub fn destroy(&self, view: ViewId) {
        self.views.destroy(view);
    }

    /// Takes the events emitted so far.
    pub fn take_events(&self) -> Vec<(Target, &'static str, Vec<IpcValue>)> {
        self.events.take()
    }

    /// Takes what the fake hosts were asked so far.
    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    /// From now on a worker's job waits for [`Kit::release_workers`].
    pub fn hold_workers(&self) {
        self.workers.hold();
    }

    /// Runs the held jobs in the order they were spawned; workers run at once again.
    pub fn release_workers(&self) {
        self.workers.release();
    }
}

/// Calls `channel` as `sender` would; the reply arrives on the receiver,
/// at once or after the held workers ran.
pub fn start(
    registry: &TestRegistry,
    sender: Sender,
    channel: &str,
    args: Vec<IpcValue>,
) -> mpsc::Receiver<Result<IpcValue, IpcError>> {
    let cx = CallContext {
        sender,
        request: None,
        cancel: CancelToken::default(),
        native: match sender.surface {
            Surface::Slides => registry
                .views
                .as_ref()
                .and_then(|views| views.renderer_generation(sender.view))
                .map(|generation| {
                    shell_contract::ipc::NativeContext::with_renderer((), generation)
                }),
            Surface::Mindmap => registry.captured_context(sender.view),
            _ => None,
        },
    };
    start_with_context(registry, cx, channel, args)
}

/// Invoke with an explicitly captured synthetic origin, never native attestation.
pub fn start_with_owner(
    registry: &TestRegistry,
    sender: Sender,
    channel: &str,
    args: Vec<IpcValue>,
    owner: &shell_contract::ipc::NativeRequestOwner,
    cancel: CancelToken,
) -> mpsc::Receiver<Result<IpcValue, IpcError>> {
    assert_eq!(sender.view, owner.view, "synthetic sender and owner differ");
    assert!(
        owner
            .context
            .authority_ref::<shell_contract::hosts::synthetic::SyntheticNativeOrigin>()
            .is_some(),
        "an explicitly synthetic origin is required"
    );
    let cx = CallContext {
        sender,
        request: None,
        cancel,
        native: Some(owner.context.clone()),
    };
    start_with_context(registry, cx, channel, args)
}

fn start_with_context(
    registry: &TestRegistry,
    cx: CallContext,
    channel: &str,
    args: Vec<IpcValue>,
) -> mpsc::Receiver<Result<IpcValue, IpcError>> {
    let (_, handler) = registry
        .handlers
        .get(channel)
        .unwrap_or_else(|| panic!("no handler for {channel}"));
    let (tx, rx) = mpsc::channel();
    handler.call(
        &cx,
        args,
        Responder::new(move |reply| {
            let _ = tx.send(reply);
        }),
    );
    rx
}

/// Calls `channel` as `sender` would and returns its reply; panics when the
/// handler kept the responder without answering (workers run inline here).
pub fn call(
    registry: &TestRegistry,
    sender: Sender,
    channel: &str,
    args: Vec<IpcValue>,
) -> Result<IpcValue, IpcError> {
    let kind = registry
        .handlers
        .get(channel)
        .map(|(kind, _)| *kind)
        .unwrap_or_else(|| panic!("no handler for {channel}"));
    let reply = start(registry, sender, channel, args)
        .try_recv()
        .unwrap_or_else(|_| panic!("{channel} did not answer"));
    if kind == ChannelKind::Send {
        assert_eq!(reply.as_ref().ok(), Some(&IpcValue::Undefined));
    }
    reply
}

/// The registry after `register` ran over `kit`.
pub fn registered(kit: &Kit) -> TestRegistry {
    let mut registry = TestRegistry {
        views: Some(kit.views.clone()),
        owned: kit
            .services
            .hosts
            .get::<shell_contract::hosts::OwnedEffectsHost>()
            .cloned(),
        ..Default::default()
    };
    crate::register(&mut registry, &kit.services).expect("D1 registers");
    registry
}

/// A fresh empty folder under the system temp folder.
pub fn temp_dir(name: &str) -> PathBuf {
    shell_ipc_common::testkit::temp_dir("shell-ipc-d1", name)
}

/// Admit a fake host effect over `origin`, `destination`, and `participants`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn admit_owned_many(
    effects: &shell_contract::hosts::OwnedEffectsHost,
    origin: &shell_contract::ipc::NativeRequestOwner,
    destination: Option<&shell_contract::ipc::NativeRequestOwner>,
    participants: &[shell_contract::ipc::NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[CancelToken],
    mut f: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let mut owners = participants.to_vec();
    if let Some(dest) = destination {
        owners.push(dest.clone());
    }
    let extra: Vec<_> = additional.iter().collect();
    effects.with_owned_effect_many_extra(origin, &owners, cancel, pending, &extra, &mut f)
}

/// Admit a fake host effect over a `NativeSaveRevisionAuthority` snapshot whose path must match.
#[allow(clippy::too_many_arguments)]
pub(crate) fn admit_save_revision(
    effects: &shell_contract::hosts::OwnedEffectsHost,
    revision: &shell_contract::ipc::NativeSaveRevisionAuthority,
    expected_path: &Path,
    participants: &[shell_contract::ipc::NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[CancelToken],
    mismatch_error: &str,
    mut f: impl FnMut(&shell_contract::ipc::NativeSaveRevisionSnapshot) -> Result<(), String>,
) -> Result<(), String> {
    let snapshot = revision.snapshot()?;
    if snapshot.selection().path() != expected_path {
        return Err(mismatch_error.into());
    }
    let extra: Vec<_> = additional.iter().collect();
    effects.with_native_save_revision_snapshot_effect(
        &snapshot,
        participants,
        cancel,
        pending,
        &extra,
        &mut || f(&snapshot),
    )
}

/// Admit a fake host effect over an existing-document `NativeSaveDestination`.
pub(crate) fn admit_existing_document(
    effects: &shell_contract::hosts::OwnedEffectsHost,
    destination: &shell_contract::ipc::NativeSaveDestination,
    participants: &[shell_contract::ipc::NativeRequestOwner],
    cancel: &CancelToken,
    pending: &CancelToken,
    additional: &[CancelToken],
    mut f: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let extra: Vec<_> = additional.iter().collect();
    effects.with_existing_document_destination_effect(
        destination,
        destination.path(),
        participants,
        cancel,
        pending,
        &extra,
        &mut f,
    )
}

#[cfg(test)]
pub(crate) type TestSlot<T, E = IpcError> = std::rc::Rc<std::cell::RefCell<Option<Result<T, E>>>>;

#[cfg(test)]
#[allow(clippy::type_complexity)]
pub(crate) fn outcome_slot<T: 'static, E: 'static>()
-> (TestSlot<T, E>, Box<dyn FnOnce(Result<T, E>)>) {
    let slot: TestSlot<T, E> = std::rc::Rc::default();
    let sink = slot.clone();
    (
        slot,
        Box::new(move |result| *sink.borrow_mut() = Some(result)),
    )
}

#[cfg(test)]
pub(crate) fn capture_root(kit: &Kit, view: ViewId) -> shell_contract::ipc::NativeRequestOwner {
    let generation = kit.services.views.renderer_generation(view).unwrap();
    kit.host::<Arc<shell_contract::hosts::synthetic::SyntheticOwnedEffects>>()
        .capture_invocation_root(
            view,
            &generation,
            &shell_contract::hosts::synthetic::SyntheticNativeOrigin::new(),
        )
        .unwrap()
}

#[cfg(test)]
pub(crate) fn capture_owner(kit: &Kit, view: ViewId) -> shell_contract::ipc::NativeRequestOwner {
    let generation = kit.services.views.renderer_generation(view).unwrap();
    kit.host::<shell_contract::hosts::OwnedEffectsHost>()
        .capture_owner(view, &generation)
        .unwrap()
}

#[cfg(test)]
pub(crate) fn new_closure(
    kit: &Kit,
    view: ViewId,
) -> (
    shell_contract::runtime::RendererGeneration,
    shell_contract::ipc::NativeClosureIssuer,
    shell_contract::ipc::NativeClosureReservation,
    shell_contract::ipc::NativeBrowserOwner,
) {
    let generation = kit.services.views.renderer_generation(view).unwrap();
    let (issuer, reservation, owner) =
        shell_contract::ipc::NativeClosureIssuer::new_with_owner(view, generation.clone());
    (generation, issuer, reservation, owner)
}

#[cfg(test)]
pub(crate) fn bind_recovery_target(
    kit: &Kit,
    view: ViewId,
    source: shell_contract::ipc::NativeRequestOwner,
    participants: Vec<shell_contract::ipc::NativeRequestOwner>,
) -> (
    shell_contract::ipc::NativeClosureIssuer,
    shell_contract::ipc::RecoveryOpenTarget,
) {
    let (generation, issuer, reservation, browser_owner) = new_closure(kit, view);
    let cancel = CancelToken::default();
    let target = shell_contract::ipc::RecoveryOpenTarget::bind(
        shell_contract::ipc::RecoveryOpenContext::Renderer {
            source,
            participants,
            cancel: cancel.clone(),
            pending: cancel,
        },
        view,
        generation,
        reservation,
        browser_owner,
    )
    .unwrap();
    (issuer, target)
}

#[cfg(test)]
pub(crate) struct TestRenderer {
    pub sender: Sender,
    pub origin: shell_contract::ipc::NativeRequestOwner,
}

#[cfg(test)]
impl TestRenderer {
    pub(crate) fn new(kit: &Kit, sender: Sender) -> Self {
        Self {
            origin: capture_root(kit, sender.view),
            sender,
        }
    }

    pub(crate) fn call(
        &self,
        registry: &TestRegistry,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Result<IpcValue, IpcError> {
        start_with_owner(
            registry,
            self.sender,
            channel,
            args,
            &self.origin,
            CancelToken::default(),
        )
        .try_recv()
        .unwrap()
    }
}

#[cfg(test)]
pub(crate) fn collect_non_meta_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if !path.to_string_lossy().ends_with(".meta.json") {
                found.push(path);
            }
        }
    }
    found
}

#[cfg(test)]
pub(crate) fn events_on(kit: &Kit, channel: &str) -> Vec<Vec<IpcValue>> {
    kit.take_events()
        .into_iter()
        .filter(|(_, name, _)| *name == channel)
        .map(|(_, _, args)| args)
        .collect()
}

#[cfg(all(test, unix))]
pub(crate) fn saved_input(
    kit: &Kit,
    surface: Surface,
    existing: &shell_contract::ipc::NativeRequestOwner,
    path: &Path,
    bytes: &[u8],
) -> (
    shell_contract::ipc::NativeSavedInput,
    shell_contract::ipc::NativeSavedPath,
) {
    use shell_contract::ipc::{
        NativeInvocationIssuer, NativeSaveDestination, NativeSaveSelection, NativeSavedInput,
        NativeSavedPath,
    };
    let effects = kit.host::<shell_contract::hosts::OwnedEffectsHost>();
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = issuer
        .issue_existing_document_save(
            surface,
            existing.view,
            NativeSaveSelection::ExactPath(path.to_path_buf()),
            existing.clone(),
            CancelToken::default(),
        )
        .unwrap();
    let selection = NativeSaveDestination::from_exact_selection(binding).unwrap();
    let parent = std::fs::File::open(path.parent().unwrap()).unwrap();
    let directory = file_commit::PrivateDirectory::create(&parent).unwrap();
    let stage = directory
        .create_stage(0o600)
        .unwrap()
        .quarantine()
        .ok()
        .unwrap()
        .write_owned(bytes.to_vec())
        .ok()
        .unwrap();
    let name = std::ffi::CString::new(path.file_name().unwrap().to_str().unwrap()).unwrap();
    let stage = stage
        .prepare(&parent, &name, path, file_commit::PublicationMode::Replace)
        .ok()
        .unwrap();
    let (publication, snapshot) = effects
        .publish_native_staged_write(
            &selection,
            &[],
            &CancelToken::default(),
            &CancelToken::default(),
            &[],
            stage,
        )
        .ok()
        .unwrap();
    let input = NativeSavedInput::from_written_snapshot(publication.clone(), snapshot).unwrap();
    (input, NativeSavedPath::Selected(publication))
}
