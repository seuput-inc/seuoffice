//! A shell for the handlers' unit tests: one core thread (the test's own),
//! workers that run at once and post back, a recorded event stream, scripted
//! shared hosts, and a registry that enforces the contract's rules. Timers run
//! on a fake clock the test advances.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use main_core::packages::electron_utils::default_save_dir::SaveDirState;
use main_core::packages::electron_utils::dialog_memory::DialogMemory;
use shell_contract::hosts::{
    Clipboard, ClipboardHost, Contents, ContentsHost, Dialogs, DialogsHost, FileDialog, MainWindow,
    MainWindowHost, MessageBox, MessageBoxAnswer, OsShell, OsShellHost,
};
use shell_contract::ipc::{
    CallContext, ChannelKind, NativeContext, RegisterError, Registry, Reply, Responder, Sender,
    Target,
};
use shell_contract::runtime::{CancelToken, RendererGeneration, Services, Views};
use shell_contract::{Batch, Hosts, IpcValue, Provided, RequestId, Surface, ViewId, WindowId};
use shell_ipc_common::testkit::{
    DeferredWorkers, FakeEvents, FakeViews, FolderPaths, InlineThread, InlineWorkers, QueuedThread,
    TestRegistry,
};

use crate::kit::{self, Entry};

mod pdf_reload;

/// One event as the renderer would receive it
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub target: Target,
    pub channel: &'static str,
    pub args: Vec<IpcValue>,
}

/// What the scripted shared hosts were asked
#[derive(Clone, Debug, PartialEq)]
pub enum HostCall {
    Open(Option<WindowId>, FileDialog),
    Save(Option<WindowId>, FileDialog),
    Message(Option<WindowId>, MessageBox),
    ErrorBox(String, String),
    OpenExternal(String),
    OpenPath(PathBuf),
    ShowItemInFolder(PathBuf),
    Trash(PathBuf),
    WriteText(String),
    WriteHtml(String),
    WriteImage(usize),
    Capture(ViewId),
    PrintToPdf(ViewId),
    Print(ViewId),
    ReloadPdf(ViewId),
    SetZoom(ViewId, f64),
    Focus(ViewId),
    CloseWindow(WindowId),
}

/// Answers the shared hosts give, queued by the test, and what they were asked
#[derive(Default)]
pub struct Script {
    pub calls: Vec<HostCall>,
    pub open: VecDeque<Option<Vec<PathBuf>>>,
    pub save: VecDeque<Option<PathBuf>>,
    pub message: VecDeque<usize>,
    pub clipboard_text: String,
    pub clipboard_html: String,
    pub clipboard_png: Vec<u8>,
    pub capture: Option<Vec<u8>>,
    pub pdf: Option<Vec<u8>>,
    pub pdf_reload: VecDeque<Result<(), String>>,
    pub pdf_reload_owner: Option<shell_contract::ipc::NativeRequestOwner>,
    pub zoom: HashMap<ViewId, f64>,
    pub main_view: Option<ViewId>,
}

#[derive(Clone, Default)]
pub struct Shared(pub Arc<Mutex<Script>>);

impl Shared {
    fn log(&self, call: HostCall) {
        self.0.lock().unwrap().calls.push(call)
    }
}

impl Dialogs for Shared {
    shell_contract::synthetic_dialog_methods!();

    fn open(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<Vec<PathBuf>> {
        self.log(HostCall::Open(parent, options.clone()));
        self.0.lock().unwrap().open.pop_front().flatten()
    }
    fn save(&self, parent: Option<WindowId>, options: &FileDialog) -> Option<PathBuf> {
        self.log(HostCall::Save(parent, options.clone()));
        self.0.lock().unwrap().save.pop_front().flatten()
    }
    fn message(&self, parent: Option<WindowId>, options: &MessageBox) -> MessageBoxAnswer {
        self.log(HostCall::Message(parent, options.clone()));
        let response = self.0.lock().unwrap().message.pop_front().unwrap_or(0);
        MessageBoxAnswer {
            response,
            checkbox_checked: false,
        }
    }
    fn error(&self, title: &str, content: &str) {
        self.log(HostCall::ErrorBox(title.into(), content.into()))
    }
}

impl OsShell for Shared {
    fn open_external(&self, url: &str) -> Result<(), String> {
        self.log(HostCall::OpenExternal(url.into()));
        Ok(())
    }
    fn open_path(&self, path: &std::path::Path) -> String {
        self.log(HostCall::OpenPath(path.into()));
        String::new()
    }
    fn show_item_in_folder(&self, path: &std::path::Path) {
        self.log(HostCall::ShowItemInFolder(path.into()))
    }
    fn trash_item(&self, path: &std::path::Path) -> Result<(), String> {
        self.log(HostCall::Trash(path.into()));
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

impl Clipboard for Shared {
    fn read_text(&self) -> String {
        self.0.lock().unwrap().clipboard_text.clone()
    }
    fn write_text(&self, text: &str) {
        self.log(HostCall::WriteText(text.into()));
        self.0.lock().unwrap().clipboard_text = text.into();
    }
    fn read_html(&self) -> String {
        self.0.lock().unwrap().clipboard_html.clone()
    }
    fn write_html(&self, html: &str, _text: Option<&str>) {
        self.log(HostCall::WriteHtml(html.into()));
        self.0.lock().unwrap().clipboard_html = html.into();
    }
    fn read_image_png(&self) -> Vec<u8> {
        self.0.lock().unwrap().clipboard_png.clone()
    }
    fn write_image_png(&self, png: &[u8]) {
        self.log(HostCall::WriteImage(png.len()));
        self.0.lock().unwrap().clipboard_png = png.to_vec();
    }
    fn available_formats(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Contents for Shared {
    shell_contract::synthetic_owned_contents_methods!();

    fn window_of(&self, view: ViewId) -> Option<WindowId> {
        Some(WindowId(view.0))
    }
    fn capture_png(&self, view: ViewId) -> Result<Vec<u8>, String> {
        self.log(HostCall::Capture(view));
        self.0
            .lock()
            .unwrap()
            .capture
            .clone()
            .ok_or_else(|| "capture failed".into())
    }
    fn print_to_pdf(&self, view: ViewId, _options: IpcValue) -> Result<Vec<u8>, String> {
        self.log(HostCall::PrintToPdf(view));
        self.0
            .lock()
            .unwrap()
            .pdf
            .clone()
            .ok_or_else(|| "printToPDF failed".into())
    }
    fn print(&self, view: ViewId, _options: IpcValue) -> Result<bool, String> {
        self.log(HostCall::Print(view));
        Ok(true)
    }
    fn zoom_factor(&self, view: ViewId) -> f64 {
        *self.0.lock().unwrap().zoom.get(&view).unwrap_or(&1.0)
    }
    fn set_zoom_factor(&self, view: ViewId, factor: f64) {
        self.log(HostCall::SetZoom(view, factor));
        self.0.lock().unwrap().zoom.insert(view, factor);
    }
    fn focus(&self, view: ViewId) {
        self.log(HostCall::Focus(view))
    }
    fn close_window(&self, window: WindowId) {
        self.log(HostCall::CloseWindow(window))
    }
}

impl MainWindow for Shared {
    fn view(&self) -> Option<ViewId> {
        self.0.lock().unwrap().main_view
    }
    fn window(&self) -> Option<WindowId> {
        self.view().map(|v| WindowId(v.0))
    }
}

/// The fake clock: now, and the timers due at each time
type Clock = (Duration, BTreeMap<(Duration, u64), ()>);

thread_local! {
    static CLOCK: RefCell<Clock> = RefCell::new(Default::default());
}

pub(crate) fn schedule(delay: Duration, id: u64) {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let due = clock.0 + delay;
        clock.1.insert((due, id), ());
    })
}

/// A test's shell
pub struct Rt {
    pub services: Services,
    pub shared: Shared,
    pub dir: PathBuf,
    core: Arc<QueuedThread>,
    events: Arc<FakeEvents>,
    views: Arc<FakeViews>,
    table: TestRegistry,
    next_request: u64,
}

impl Rt {
    /// A shell with the shared hosts and whatever `hosts` inserts (a module's
    /// fakes); a fresh folder stands for every `app.getPath` root
    pub fn new(hosts: impl FnOnce(&mut Hosts)) -> Self {
        Self::new_with_synthetic_effects(hosts, true)
    }

    pub fn without_synthetic_effects(hosts: impl FnOnce(&mut Hosts)) -> Self {
        Self::new_with_synthetic_effects(hosts, false)
    }

    fn new_with_synthetic_effects(hosts: impl FnOnce(&mut Hosts), install: bool) -> Self {
        let shared = Shared::default();
        let mut map = Hosts::default();
        map.insert::<DialogsHost>(Arc::new(shared.clone()));
        map.insert::<OsShellHost>(Arc::new(shared.clone()));
        map.insert::<ClipboardHost>(Arc::new(shared.clone()));
        map.insert::<ContentsHost>(Arc::new(shared.clone()));
        map.insert::<MainWindowHost>(Arc::new(shared.clone()));
        map.insert::<Arc<Mutex<DialogMemory>>>(Arc::default());
        map.insert::<Arc<Mutex<SaveDirState>>>(Arc::default());
        hosts(&mut map);
        let dir = std::env::temp_dir().join(format!(
            "shell-ipc-d2-{}-{}",
            std::process::id(),
            kit::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let core = Arc::new(QueuedThread::current_thread());
        let views: Arc<FakeViews> = Arc::default();
        let events = Arc::new(FakeEvents::with_views(views.clone()));
        let services = Services {
            ui: Arc::new(InlineThread::non_current()),
            core: core.clone(),
            workers: Arc::new(InlineWorkers),
            events: events.clone(),
            views: views.clone(),
            paths: Arc::new(FolderPaths(dir.clone())),
            hosts: Arc::new(map),
        };
        let mut services = if install {
            shell_contract::hosts::synthetic::SyntheticOwnedEffects::install(services)
        } else {
            services
        };
        if install {
            let reload: shell_contract::hosts::PdfReloadHost =
                Arc::new(pdf_reload::SyntheticPdfReload {
                    views: views.clone(),
                    shared: shared.clone(),
                });
            Arc::get_mut(&mut services.hosts)
                .expect("install synthetic PDF reload before sharing services")
                .insert(reload);
        }
        Rt {
            services,
            shared,
            dir,
            core,
            events,
            views,
            table: TestRegistry::default(),
            next_request: 0,
        }
    }

    /// Registers what a module's `entries` gives, as `register` does
    pub fn register(
        &mut self,
        entries: fn(&Services, &Rc<Provided>) -> Result<Vec<Entry>, RegisterError>,
    ) -> Result<(), RegisterError> {
        let provided = self.table.provided();
        for e in entries(&self.services, &provided)? {
            self.table
                .register(Batch::D2, e.channel, e.kind, e.handler)?;
        }
        Ok(())
    }

    pub fn registered(&self) -> Vec<(&'static str, ChannelKind)> {
        self.table
            .handlers
            .iter()
            .map(|(c, (k, _))| (*c, *k))
            .collect()
    }

    /// What the batches provided while registering
    pub fn provided(&self) -> Rc<Provided> {
        self.table.provided()
    }

    pub fn fail_next_checked_event(&self, message: &str) {
        self.events.fail_next(message);
    }

    /// Adds a view (its window has the same number)
    pub fn view(&self, id: u32, surface: Surface) -> Sender {
        self.views.add(ViewId(id), WindowId(id), surface)
    }

    /// Destroys a view: its listeners run on the core thread
    pub fn destroy(&mut self, view: ViewId) {
        self.views.destroy(view);
        self.drain();
    }

    pub fn replace_renderer(&mut self, view: ViewId) {
        self.views.replace_renderer(view);
        self.drain();
    }

    /// An owner of `view`'s current renderer under one fresh fixture-native
    /// origin. Clones of it, and contexts that only add a document lease to it,
    /// stay the same origin, as every request of one native browser does.
    pub fn native_root(&self, view: ViewId) -> shell_contract::ipc::NativeRequestOwner {
        let generation = self
            .views
            .renderer_generation(view)
            .expect("the view has a renderer");
        self.services
            .hosts
            .get::<Arc<shell_contract::hosts::synthetic::SyntheticOwnedEffects>>()
            .expect("the synthetic owned effects are installed")
            .capture_invocation_root(
                view,
                &generation,
                &shell_contract::hosts::synthetic::SyntheticNativeOrigin::new(),
            )
            .expect("the renderer is current")
    }

    /// Runs what was posted to the core thread, until nothing is
    pub fn drain(&mut self) {
        self.core.drain();
    }

    /// Runs every queued deferred worker job and drains core continuations after each.
    pub fn drain_workers(&mut self, workers: &DeferredWorkers) {
        while workers.run_next() {
            self.drain();
        }
    }

    /// Moves the fake clock on, firing the timers that come due, in order
    pub fn advance(&mut self, by: Duration) {
        let end = CLOCK.with(|c| c.borrow().0) + by;
        loop {
            let next = CLOCK.with(|c| {
                let mut c = c.borrow_mut();
                let first = c.1.keys().next().copied();
                match first {
                    Some((due, id)) if due <= end => {
                        c.1.remove(&(due, id));
                        c.0 = due;
                        Some(id)
                    }
                    _ => None,
                }
            });
            match next {
                Some(id) => {
                    kit::fire_timer(id);
                    self.drain();
                }
                None => break,
            }
        }
        CLOCK.with(|c| c.borrow_mut().0 = end);
    }

    fn dispatch(
        &mut self,
        kind: ChannelKind,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        mut native: Option<NativeContext>,
        cancel: CancelToken,
    ) -> Pending {
        let (registered, handler) = self
            .table
            .handlers
            .get(channel)
            .map(|(k, h)| (*k, Rc::clone(h)))
            .unwrap_or_else(|| panic!("no handler for {channel}"));
        assert_eq!(registered, kind, "{channel} is not registered as {kind:?}");
        let request = (kind == ChannelKind::Invoke).then(|| {
            self.next_request += 1;
            RequestId(self.next_request)
        });
        let mut reply_authority = None;
        if channel == "docs:consume-pending-open"
            && kind == ChannelKind::Invoke
            && let Some(effects) = self
                .services
                .hosts
                .get::<Arc<shell_contract::hosts::synthetic::SyntheticOwnedEffects>>()
                .cloned()
            && let Some(context) = native.take()
        {
            let (owner, authority) =
                shell_contract::hosts::synthetic::SyntheticReplyAuthority::attach(
                    shell_contract::ipc::NativeRequestOwner {
                        view: from.view,
                        context,
                    },
                    &cancel,
                );
            native = Some(owner.context);
            reply_authority = Some((effects, authority));
        }
        let cx = CallContext {
            sender: from,
            request,
            cancel,
            native,
        };
        let slot: Arc<Mutex<Option<Reply>>> = Arc::default();
        let answer = Arc::clone(&slot);
        handler.call(
            &cx,
            args,
            Responder::new(move |reply| {
                if let Some((effects, authority)) = reply_authority {
                    let _ = authority.deliver(&effects, || *answer.lock().unwrap() = Some(reply));
                } else {
                    *answer.lock().unwrap() = Some(reply);
                }
            }),
        );
        self.drain();
        Pending(slot)
    }

    fn call(
        &mut self,
        kind: ChannelKind,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
    ) -> Pending {
        let native = if matches!(
            channel,
            "docs:write-recovery-now-done" | "hwp:recovery-flushed"
        ) || (channel == "docs:close-check-result"
            && args
                .get(1)
                .is_some_and(|value| matches!(value, IpcValue::String(_))))
        {
            self.views
                .renderer_generation(from.view)
                .map(|generation| NativeContext::with_renderer((), generation))
        } else if from.surface == Surface::Docs || channel.starts_with("pdf:") {
            self.views
                .renderer_generation(from.view)
                .and_then(|generation| {
                    self.services
                        .hosts
                        .get::<shell_contract::hosts::OwnedEffectsHost>()
                        .and_then(|effects| {
                            effects
                                .capture_owner(from.view, &generation)
                                .ok()
                                .filter(|owner| {
                                    from.surface != Surface::Docs
                                        || effects.docs_document_identity(owner).is_some()
                                })
                        })
                        .map(|owner| owner.context)
                })
        } else {
            None
        };
        self.dispatch(kind, channel, from, args, native, CancelToken::default())
    }

    /// `ipcRenderer.invoke`; the reply may come later (see [`Pending`])
    pub fn invoke(&mut self, channel: &str, from: Sender, args: Vec<IpcValue>) -> Pending {
        self.call(ChannelKind::Invoke, channel, from, args)
    }

    pub fn invoke_native(
        &mut self,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        native: NativeContext,
        cancel: CancelToken,
    ) -> Pending {
        self.dispatch(
            ChannelKind::Invoke,
            channel,
            from,
            args,
            Some(native),
            cancel,
        )
    }

    pub fn send_native(
        &mut self,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        native: NativeContext,
        cancel: CancelToken,
    ) {
        if let Some(Err(error)) = self
            .dispatch(ChannelKind::Send, channel, from, args, Some(native), cancel)
            .take()
        {
            panic!("native send failed: {error}");
        }
    }

    /// `ipcRenderer.invoke` that must answer before the test goes on
    pub fn invoke_now(&mut self, channel: &str, from: Sender, args: Vec<IpcValue>) -> Reply {
        self.invoke(channel, from, args)
            .take()
            .unwrap_or_else(|| panic!("{channel} did not answer"))
    }

    /// `ipcRenderer.send`; panics when the listener threw
    pub fn send(&mut self, channel: &str, from: Sender, args: Vec<IpcValue>) {
        if let Some(Err(e)) = self.call(ChannelKind::Send, channel, from, args).take() {
            panic!("{channel} threw {e}")
        }
    }

    pub fn send_from_generation(
        &mut self,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        generation: RendererGeneration,
    ) {
        assert!(matches!(
            channel,
            "docs:write-recovery-now-done"
                | "hwp:recovery-flushed"
                | "docs:close-save-result"
                | "docs:close-check-result"
        ));
        let _ = self.dispatch(
            ChannelKind::Send,
            channel,
            from,
            args,
            Some(NativeContext::with_renderer((), generation)),
            CancelToken::default(),
        );
    }

    /// The events emitted since the last call
    pub fn events(&self) -> Vec<Event> {
        self.events
            .take()
            .into_iter()
            .map(|(target, channel, args)| Event {
                target,
                channel,
                args,
            })
            .collect()
    }

    pub fn script(&self) -> std::sync::MutexGuard<'_, Script> {
        self.shared.0.lock().unwrap()
    }

    pub fn effects(&self) -> shell_contract::hosts::OwnedEffectsHost {
        self.services
            .hosts
            .get::<shell_contract::hosts::OwnedEffectsHost>()
            .unwrap()
            .clone()
    }

    pub fn synthetic(&self) -> Arc<shell_contract::hosts::synthetic::SyntheticOwnedEffects> {
        self.services
            .hosts
            .get::<Arc<shell_contract::hosts::synthetic::SyntheticOwnedEffects>>()
            .unwrap()
            .clone()
    }

    pub fn generation(&self, view: ViewId) -> RendererGeneration {
        self.services.views.renderer_generation(view).unwrap()
    }

    pub fn capture_owner(&self, view: ViewId) -> shell_contract::ipc::NativeRequestOwner {
        let generation = self.generation(view);
        self.effects().capture_owner(view, &generation).unwrap()
    }

    pub fn invoke_native_now(
        &mut self,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        native: NativeContext,
    ) -> Reply {
        self.invoke_native(channel, from, args, native, CancelToken::default())
            .take()
            .unwrap_or_else(|| panic!("{channel} did not answer"))
    }

    pub fn invoke_native_ok(
        &mut self,
        channel: &str,
        from: Sender,
        args: Vec<IpcValue>,
        native: NativeContext,
    ) -> IpcValue {
        self.invoke_native_now(channel, from, args, native).unwrap()
    }

    pub fn native_context(&self, view: ViewId) -> NativeContext {
        let generation = self.generation(view);
        NativeContext::with_owner_loss((), generation.clone(), generation.loss_token())
    }

    pub fn closure(
        &self,
        view: ViewId,
    ) -> (
        RendererGeneration,
        shell_contract::ipc::NativeClosureIssuer,
        shell_contract::ipc::NativeClosureReservation,
        shell_contract::ipc::NativeBrowserOwner,
    ) {
        let generation = self.generation(view);
        let (issuer, reservation, browser) =
            shell_contract::ipc::NativeClosureIssuer::new_with_owner(view, generation.clone());
        (generation, issuer, reservation, browser)
    }

    pub fn bind_recovery_target(
        &self,
        source: shell_contract::ipc::NativeRequestOwner,
        view: ViewId,
    ) -> (
        shell_contract::ipc::NativeClosureIssuer,
        RendererGeneration,
        shell_contract::ipc::RecoveryOpenTarget,
    ) {
        self.bind_recovery_target_with(source, view, CancelToken::default(), CancelToken::default())
    }

    pub fn bind_recovery_target_with(
        &self,
        source: shell_contract::ipc::NativeRequestOwner,
        view: ViewId,
        cancel: CancelToken,
        pending: CancelToken,
    ) -> (
        shell_contract::ipc::NativeClosureIssuer,
        RendererGeneration,
        shell_contract::ipc::RecoveryOpenTarget,
    ) {
        let (created, issuer, closure, browser_owner) = self.closure(view);
        let target = shell_contract::ipc::RecoveryOpenTarget::bind(
            shell_contract::ipc::RecoveryOpenContext::Renderer {
                source,
                participants: Vec::new(),
                cancel,
                pending,
            },
            view,
            created.clone(),
            closure,
            browser_owner,
        )
        .unwrap();
        (issuer, created, target)
    }

    pub fn bind_startup_selection(
        &self,
        view: ViewId,
        selection: shell_contract::ipc::NativeInvocationSelection,
        commit_browser: bool,
    ) -> (
        shell_contract::ipc::NativeClosureIssuer,
        RendererGeneration,
        shell_contract::ipc::RecoveryOpenTarget,
    ) {
        let (created, issuer, closure, browser_owner) = self.closure(view);
        let operation = shell_contract::ipc::NativeInvocationIssuer::new(CancelToken::default())
            .issue(selection, CancelToken::default());
        let target = shell_contract::ipc::RecoveryOpenTarget::bind(
            shell_contract::ipc::RecoveryOpenContext::NativeStartup(operation),
            view,
            created.clone(),
            closure,
            browser_owner,
        )
        .unwrap();
        if commit_browser {
            target
                .closure_reservation()
                .with_initial_owner(target.browser_owner(), |_| Ok(()))
                .unwrap();
        }
        (issuer, created, target)
    }

    pub fn bind_startup_recovery_target(
        &self,
        surface: Surface,
        view: ViewId,
        path: PathBuf,
        decision: shell_contract::ipc::NativeRecoveryDecision,
        commit_browser: bool,
    ) -> (
        shell_contract::ipc::NativeClosureIssuer,
        RendererGeneration,
        shell_contract::ipc::RecoveryOpenTarget,
    ) {
        self.bind_startup_selection(
            view,
            shell_contract::ipc::NativeInvocationSelection::RecoveryFile {
                surface,
                path,
                decision,
            },
            commit_browser,
        )
    }

    pub fn retain_recovery_owner(
        target: &shell_contract::ipc::RecoveryOpenTarget,
        owner: &shell_contract::ipc::NativeRequestOwner,
    ) {
        target
            .invocation_target()
            .unwrap()
            .register_from_native_admitted(owner.clone())
            .unwrap();
        target.retain_native_registration(owner.clone()).unwrap();
    }

    pub fn drain_work_flag(
        &self,
        target: &shell_contract::ipc::RecoveryOpenTarget,
    ) -> Arc<std::sync::atomic::AtomicBool> {
        let drained = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let notified = Arc::clone(&drained);
        target
            .drain_work(
                self.services.core.clone(),
                Box::new(move || notified.store(true, std::sync::atomic::Ordering::SeqCst)),
            )
            .unwrap();
        drained
    }

    pub fn core_dispatcher(
        &self,
        entries: fn(&Services, &Rc<Provided>) -> Result<Vec<Entry>, RegisterError>,
    ) -> shell_core::dispatch::Dispatcher {
        let mut table = shell_core::table::Table::default();
        let provided = Registry::provided(&table);
        for entry in entries(&self.services, &provided).unwrap() {
            Registry::register(
                &mut table,
                Batch::D2,
                entry.channel,
                entry.kind,
                entry.handler,
            )
            .unwrap();
        }
        shell_core::dispatch::Dispatcher::new(table)
    }

    pub fn dispatch_core_invoke(
        dispatcher: &shell_core::dispatch::Dispatcher,
        from: Sender,
        channel: &str,
        args: Vec<IpcValue>,
    ) -> Reply {
        let (send, receive) = std::sync::mpsc::channel();
        dispatcher.dispatch(
            from,
            ChannelKind::Invoke,
            Some(RequestId(1)),
            None,
            channel,
            args,
            Box::new(move |result| send.send(result).unwrap()),
        );
        receive.try_recv().unwrap()
    }

    pub fn wait_until<T>(&mut self, label: &str, mut poll: impl FnMut() -> Option<T>) -> T {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            self.drain();
            if let Some(value) = poll() {
                return value;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{label} did not settle"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn wait_pending(&mut self, pending: &Pending) -> Reply {
        self.wait_until("pending reply", || pending.take())
    }

    pub fn wait_cell<T>(&mut self, slot: &RefCell<Option<T>>, label: &str) -> T {
        self.wait_until(label, || slot.borrow_mut().take())
    }

    pub fn wait_mutex<T>(&mut self, slot: &Mutex<Option<T>>, label: &str) -> T {
        self.wait_until(label, || slot.lock().unwrap().take())
    }
}

#[allow(clippy::type_complexity)]
pub fn catch_value<T: 'static>() -> (Rc<RefCell<Option<T>>>, Box<dyn FnOnce(T)>) {
    let slot = Rc::new(RefCell::new(None));
    let target = Rc::clone(&slot);
    (
        slot,
        Box::new(move |value| *target.borrow_mut() = Some(value)),
    )
}

#[allow(clippy::type_complexity)]
pub fn catch_sync<T: Send + 'static>() -> (Arc<Mutex<Option<T>>>, Box<dyn FnOnce(T) + Send>) {
    let slot = Arc::new(Mutex::new(None));
    let target = Arc::clone(&slot);
    (
        slot,
        Box::new(move |value| *target.lock().unwrap() = Some(value)),
    )
}

impl Drop for Rt {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An invoke's reply slot
pub struct Pending(Arc<Mutex<Option<Reply>>>);

impl Pending {
    /// the reply, once the handler answered
    pub fn take(&self) -> Option<Reply> {
        self.0.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use shell_contract::{Surface, ViewId};

    use super::Rt;
    use crate::kit::{ViewMap, after, clear};

    #[test]
    fn view_state_goes_with_its_view() {
        let mut rt = Rt::new(|_| {});
        let map: ViewMap<u32> = ViewMap::new(&rt.services);
        let a = rt.view(1, Surface::Docs);
        let b = rt.view(2, Surface::Docs);
        map.insert(a.view, 10);
        map.insert(b.view, 20);
        rt.destroy(ViewId(1));
        assert_eq!(map.get(ViewId(1)), None);
        assert_eq!(map.get(ViewId(2)), Some(20));
    }

    #[test]
    fn timers_fire_in_order_unless_cleared() {
        let mut rt = Rt::new(|_| {});
        let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
        after(&rt.services, Duration::from_millis(30), move || {
            l1.borrow_mut().push(30)
        });
        after(&rt.services, Duration::from_millis(10), move || {
            l2.borrow_mut().push(10)
        });
        let t = after(&rt.services, Duration::from_millis(20), move || {
            l3.borrow_mut().push(20)
        });
        clear(t);
        rt.advance(Duration::from_millis(15));
        assert_eq!(*log.borrow(), vec![10]);
        rt.advance(Duration::from_millis(15));
        assert_eq!(*log.borrow(), vec![10, 30]);
    }
}
