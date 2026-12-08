//! The generate window host, including its tabs, settings and conversion engines.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::ipc::native_owner;
use jscompat::{JsonValue, random_uuid};
use main_core::packages::electron_utils::generate_handoff::GenerateHandoff;
use main_core::packages::i18n::Lang;
use main_core::shell::app_routing::DocumentTabKind;
use main_core::shell::generate::convert::{ConvertedDocument, OpOutcome, XmindTopic};
use main_core::shell::generate::generate_api::GenerateWindowState;
use main_core::shell::generate::generate_window::{
    GenerateText, GenerateWindowOptions, NewDocumentOpener,
};
use main_core::shell::generate::materials::ParsedFile;
use main_core::shell::generate::open_materials::{OpenDocumentTab, SaveAnswer, SaveNeed};
use main_core::shell::renderer_disposal::Failure;
use main_core::shell::title_bar_overlay::TitleBarOverlay;
use shell_contract::hosts::{DialogsHost, FileDialog, OsShellHost, OwnedEffectsHost};
use shell_contract::ipc::{
    EventSink, NativeBrowserOwner, NativeBrowserSuperseded, NativeBrowserTransition,
    NativeClosureReceipt, NativeClosureReservation, NativeRequestOwner,
};
use shell_contract::runtime::{CancelToken, RendererGeneration};
use shell_contract::{Hosts, ViewId, WindowId};
use shell_ipc_a::Factory;
use shell_ipc_a::generate::host::{
    GenerateAuthority, GenerateCommittedOpen, GenerateCommittedTarget, GenerateOpenRequest,
    GenerateOpenResult, GenerateShell, GenerateShellHost, GenerateWindowCleanup, TabContents,
};
use shell_ipc_a::generate::{GenerateWindowEvents, GenerateWindowPort};
use shell_ipc_a::ports::GenerateWindow as GenerateWindowChannels;
use shell_ipc_w::tabs::host::EditorSeedRollback;

#[path = "generate_effects.rs"]
mod effects;

use super::{current_lang, generate_outline, generate_window::GenerateWindows};
use crate::host::HostContext;
use crate::host::menu::attach_make_window;
use crate::host::net::{current_theme, now_ms, parse_view_id, provided_first};
use crate::paths::ShellPaths;

pub(crate) fn queue_generate_handoff(
    provided: &shell_contract::Provided,
    view: ViewId,
    value: &serde_json::Value,
) -> Result<(), String> {
    let handoff: GenerateHandoff =
        jscompat::serde::Deserialize::deserialize(value).map_err(|error| error.to_string())?;
    shell_ipc_a::user_skills::shared_handoff_store(provided)
        .borrow_mut()
        .queue_generate_handoff(f64::from(view.0), handoff);
    Ok(())
}

fn with_slot<T, R>(
    slot: &RefCell<Option<T>>,
    msg: &'static str,
    f: impl FnOnce(&T) -> Result<R, String>,
) -> Result<R, String> {
    f(slot.borrow().as_ref().ok_or(msg)?)
}

struct HandoffReceipt {
    slot: Rc<RefCell<Option<shell_ipc_a::user_skills::GenerateRollback>>>,
    cancelled: Rc<Cell<bool>>,
}

impl EditorSeedRollback for HandoffReceipt {
    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        done(match self.slot.borrow().as_ref() {
            Some(r) => r.rollback(),
            None => {
                self.cancelled.set(true);
                Ok(())
            }
        });
    }
    fn retire_closed(
        &self,
        proof: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done(with_slot(
            &self.slot,
            "The generate receipt is not committed",
            |r| r.retire_closed(&proof),
        ));
    }
    fn retire_adopted(
        &self,
        proof: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done(with_slot(
            &self.slot,
            "The generate receipt is not committed",
            |r| r.retire_adopted(&proof),
        ));
    }
    fn retire_superseded(
        &self,
        proof: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done(with_slot(
            &self.slot,
            "The generate receipt is not committed",
            |r| r.retire_superseded(&proof),
        ));
    }
}

pub(crate) struct PreparedGeneratedSeed {
    commit: PreparedConversionActor,
    receipt: Rc<dyn EditorSeedRollback>,
}

impl PreparedGeneratedSeed {
    pub(crate) fn receipt(&self) -> Rc<dyn EditorSeedRollback> {
        self.receipt.clone()
    }
    pub(crate) fn commit(
        self,
        transition: &NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Rc<dyn EditorSeedRollback>, String> {
        (self.commit)(transition, initialize)?;
        Ok(self.receipt)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_generate_handoff_owned(
    provided: &shell_contract::Provided,
    view: ViewId,
    value: &serde_json::Value,
    source: &NativeRequestOwner,
    created: &RendererGeneration,
    reservation: &NativeClosureReservation,
    browser: &NativeBrowserOwner,
    effects: OwnedEffectsHost,
) -> Result<PreparedGeneratedSeed, String> {
    let handoff: GenerateHandoff =
        jscompat::serde::Deserialize::deserialize(value).map_err(|error| error.to_string())?;
    let prepared = shell_ipc_a::user_skills::prepare_generate_handoff(
        provided,
        view,
        handoff,
        source.clone(),
        created.clone(),
        reservation.clone(),
        browser.clone(),
        effects,
    )?;
    let slot = Rc::new(RefCell::new(None));
    let cancelled = Rc::new(Cell::new(false));
    let receipt = Rc::new(HandoffReceipt {
        slot: slot.clone(),
        cancelled: cancelled.clone(),
    });
    Ok(PreparedGeneratedSeed {
        receipt,
        commit: Box::new(move |transition, initialize| {
            if cancelled.get() {
                return Err("The generate seed was cancelled before publication".into());
            }
            *slot.borrow_mut() = Some(prepared.commit(transition, initialize)?);
            Ok(())
        }),
    })
}

pub(crate) fn drop_generate_handoff(provided: &shell_contract::Provided, view_id: i64) {
    shell_ipc_a::user_skills::shared_handoff_store(provided)
        .borrow_mut()
        .drop_legacy_handoff(view_id as f64);
}

enum ConversionSeed {
    MindmapToMarkdown(String),
    MindmapToSlides(Vec<u8>),
    MarkdownToMindmap(String),
}

struct PreparedConversion {
    id: String,
    sources: Vec<String>,
    seed: ConversionSeed,
}

impl PreparedConversion {
    fn parse(doc: &serde_json::Value) -> Result<Self, String> {
        fn req_str<'a>(v: &'a serde_json::Value, key: &str, msg: &str) -> Result<&'a str, String> {
            v.get(key)
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| msg.to_owned())
        }
        let content_val = doc
            .get("content")
            .filter(|v| v.is_object())
            .ok_or("missing conversion content")?;
        let id = req_str(doc, "id", "missing conversion id")?.to_owned();
        let sources = doc
            .get("sources")
            .and_then(serde_json::Value::as_array)
            .ok_or("missing conversion sources")?
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_owned)
                    .ok_or("invalid conversion source")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let target = req_str(content_val, "target", "missing conversion target")?;
        let kind = req_str(content_val, "kind", "missing conversion kind")?;
        let seed = match (target, kind) {
            ("markdown", "mindmap-to-markdown") => ConversionSeed::MindmapToMarkdown(
                req_str(content_val, "markdown", "missing converted markdown")?.to_owned(),
            ),
            ("slides", "mindmap-to-slides") => ConversionSeed::MindmapToSlides(
                content_val
                    .get("deck")
                    .and_then(serde_json::Value::as_array)
                    .ok_or("missing converted deck")?
                    .iter()
                    .map(|b| {
                        b.as_u64()
                            .and_then(|v| u8::try_from(v).ok())
                            .ok_or("invalid deck byte")
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            ("mindmap", "markdown-to-mindmap") => ConversionSeed::MarkdownToMindmap(
                req_str(content_val, "outline", "missing converted outline")?.to_owned(),
            ),
            _ => return Err("invalid conversion target or kind".into()),
        };
        Ok(Self { id, sources, seed })
    }

    fn metadata(
        &self,
    ) -> (
        main_core::packages::electron_utils::generate_handoff::GenerateConvertTarget,
        main_core::packages::electron_utils::generate_handoff::GenerateConvertKind,
    ) {
        use main_core::packages::electron_utils::generate_handoff::{
            GenerateConvertKind as Kind, GenerateConvertTarget as Target,
        };
        match &self.seed {
            ConversionSeed::MindmapToMarkdown(_) => (Target::Markdown, Kind::MindmapToMarkdown),
            ConversionSeed::MindmapToSlides(_) => (Target::Slides, Kind::MindmapToSlides),
            ConversionSeed::MarkdownToMindmap(_) => (Target::Mindmap, Kind::MarkdownToMindmap),
        }
    }
}

pub(crate) fn queue_converted_content(
    provided: &shell_contract::Provided,
    view: ViewId,
    doc: &serde_json::Value,
) -> Result<(), String> {
    let prepared = PreparedConversion::parse(doc)?;
    let (target, kind) = prepared.metadata();
    match prepared.seed {
        ConversionSeed::MindmapToMarkdown(text) => {
            provided_first::<shell_ipc_d2::markdown::MarkdownEditors>(provided)
                .ok_or("markdown editor is unavailable")?
                .queue_seed(view, &text)
        }
        ConversionSeed::MindmapToSlides(bytes) => shell_ipc_d1::slides::views()
            .ok_or("slides editor is unavailable")?
            .queue_seed(view, &bytes, ""),
        ConversionSeed::MarkdownToMindmap(outline) => shell_ipc_d1::mindmap::handle()
            .ok_or("mindmap editor is unavailable")?
            .queue_seed(view, shell_ipc_d1::mindmap::Seed::Outline(outline)),
    }
    shell_ipc_a::user_skills::shared_handoff_store(provided)
        .borrow_mut()
        .record_generate_converted(
            f64::from(view.0),
            target,
            kind,
            &prepared.sources,
            &prepared.id,
            now_ms(),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

type ConversionActorReceipt = (
    Box<dyn Fn() -> Result<(), String>>,
    Box<dyn Fn() -> bool>,
    Box<dyn Fn(&NativeClosureReceipt) -> Result<(), String>>,
    Box<dyn Fn(&NativeClosureReceipt) -> Result<(), String>>,
    Box<dyn Fn(&NativeBrowserSuperseded) -> Result<(), String>>,
);
type PreparedConversionActor = Box<
    dyn for<'a> FnOnce(
        &NativeBrowserTransition<'a>,
        &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String>,
>;

struct ConvertedReceipt {
    actor: ConversionActorReceipt,
    metadata: Rc<RefCell<Option<shell_ipc_a::user_skills::ConvertedRollback>>>,
    cancelled: Rc<Cell<bool>>,
}

impl EditorSeedRollback for ConvertedReceipt {
    fn rollback(&self, done: Box<dyn FnOnce(Result<(), String>)>) {
        done((|| {
            (self.actor.0)()?;
            if (self.actor.1)() {
                return Ok(());
            }
            match self.metadata.borrow().as_ref() {
                Some(r) => r.rollback(),
                None => {
                    self.cancelled.set(true);
                    Ok(())
                }
            }
        })());
    }
    fn retire_closed(
        &self,
        proof: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done((|| {
            (self.actor.2)(&proof)?;
            with_slot(
                &self.metadata,
                "The converted receipt is not committed",
                |r| r.retire_closed(&proof),
            )
        })());
    }
    fn retire_adopted(
        &self,
        proof: NativeClosureReceipt,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done((|| {
            let consumed = (self.actor.1)();
            (self.actor.3)(&proof)?;
            with_slot(
                &self.metadata,
                "The converted receipt is not committed",
                |r| r.retire_adopted(&proof, consumed),
            )
        })());
    }
    fn retire_superseded(
        &self,
        proof: NativeBrowserSuperseded,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        done((|| {
            (self.actor.4)(&proof)?;
            with_slot(
                &self.metadata,
                "The converted receipt is not committed",
                |r| r.retire_superseded(&proof),
            )
        })());
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_converted_content_owned(
    provided: &shell_contract::Provided,
    view: ViewId,
    doc: &serde_json::Value,
    source: &NativeRequestOwner,
    cancel: &CancelToken,
    created: &RendererGeneration,
    reservation: &NativeClosureReservation,
    browser: &NativeBrowserOwner,
    effects: OwnedEffectsHost,
) -> Result<PreparedGeneratedSeed, String> {
    let prepared = PreparedConversion::parse(doc)?;
    let (target, kind) = prepared.metadata();
    let PreparedConversion { id, sources, seed } = prepared;
    let metadata = shell_ipc_a::user_skills::prepare_generate_converted(
        provided,
        view,
        target,
        kind,
        &sources,
        &id,
        now_ms(),
        source.clone(),
        created.clone(),
        reservation.clone(),
        browser.clone(),
        effects,
    )?;
    macro_rules! wrap_conversion_seed {
        ($prepared:ident) => {{
            let r = $prepared.receipt();
            let (r1, r2, r3, r4) = (r.clone(), r.clone(), r.clone(), r.clone());
            (
                Box::new(move |t, init| $prepared.commit(t, init).map(|_| ())),
                (
                    Box::new(move || r.rollback()),
                    Box::new(move || r1.was_consumed()),
                    Box::new(move |p| r2.retire_closed(p)),
                    Box::new(move |p| r3.retire_adopted(p)),
                    Box::new(move |p| r4.retire_superseded(p)),
                ),
            )
        }};
    }
    let (actor, actor_receipt): (PreparedConversionActor, ConversionActorReceipt) = match seed {
        ConversionSeed::MindmapToMarkdown(text) => {
            let mut prepared = provided_first::<shell_ipc_d2::markdown::MarkdownEditors>(provided)
                .ok_or("markdown editor is unavailable")?
                .prepare_seed_in_transition(
                    view,
                    text,
                    source.clone(),
                    created.clone(),
                    reservation.clone(),
                    browser.clone(),
                )?;
            wrap_conversion_seed!(prepared)
        }
        ConversionSeed::MindmapToSlides(bytes) => {
            let prepared = shell_ipc_d1::slides::views()
                .ok_or("slides editor is unavailable")?
                .prepare_seed_in_transition(
                    view,
                    bytes,
                    String::new(),
                    source.clone(),
                    cancel.clone(),
                    created.clone(),
                    reservation.clone(),
                    browser.clone(),
                )?;
            wrap_conversion_seed!(prepared)
        }
        ConversionSeed::MarkdownToMindmap(outline) => {
            let prepared = shell_ipc_d1::mindmap::handle()
                .ok_or("mindmap editor is unavailable")?
                .prepare_seed_in_transition(
                    view,
                    shell_ipc_d1::mindmap::Seed::Outline(outline),
                    source.clone(),
                    cancel.clone(),
                    created.clone(),
                    reservation.clone(),
                    browser.clone(),
                )?;
            wrap_conversion_seed!(prepared)
        }
    };
    let metadata_receipt = Rc::new(RefCell::new(None));
    let cancelled = Rc::new(Cell::new(false));
    let receipt = Rc::new(ConvertedReceipt {
        actor: actor_receipt,
        metadata: metadata_receipt.clone(),
        cancelled: cancelled.clone(),
    });
    Ok(PreparedGeneratedSeed {
        receipt,
        commit: Box::new(move |transition, initialize| {
            if cancelled.get() {
                return Err("The converted seed was cancelled before publication".into());
            }
            let mut metadata = Some(metadata);
            let mut commit_metadata = || {
                let plan = metadata
                    .take()
                    .ok_or("converted metadata initializer repeated")?;
                *metadata_receipt.borrow_mut() = Some(plan.commit(transition, initialize)?);
                Ok(())
            };
            actor(transition, &mut commit_metadata)
        }),
    })
}

pub(super) fn install(hosts: &mut Hosts, cx: &HostContext) {
    let shell: GenerateShellHost = Arc::new(ShellGenerate {
        cx: cx.clone(),
        windows: GenerateWindows::new(cx),
    });
    hosts.insert(shell);
    // the port, then, on the same core thread, its hand-off store and make
    // window handed to the menus' document links (M)
    let build = shell_ipc_a::generate::factory().0;
    hosts.insert(Factory::<dyn GenerateWindowChannels>::new(
        move |services, provided| {
            let port = build(services, provided)?;
            if let Some(window) = provided_first::<GenerateWindowPort>(provided) {
                attach_make_window(window.handoff_store(), window.make_window_opener());
            }
            Ok(port)
        },
    ));
}

struct ShellGenerate {
    cx: HostContext,
    windows: GenerateWindows,
}

impl ShellGenerate {
    fn worker_authority(&self, authority: &GenerateAuthority) -> Result<(), String> {
        if self.cx.ui.is_current() || crate::host::w::on_core_local(|_| ()) {
            return Err("Generation engines require the owned worker, not UI/core.".into());
        }
        self.check_authority(authority)
    }
}

struct OwnedDeck {
    authority: GenerateAuthority,
    deck: pptx_engine::deck::OpenedPptx,
}

thread_local! {
    static DECKS: RefCell<(u64, HashMap<u64, OwnedDeck>)> =
        RefCell::new((0, HashMap::new()));
}

fn take_deck(authority: &GenerateAuthority, id: u64) -> Result<OwnedDeck, String> {
    DECKS.with(|decks| {
        let mut decks = decks.borrow_mut();
        let entry = decks.1.get(&id).ok_or("deck not found")?;
        if !effects::same_request(&entry.authority, authority) {
            return Err("deck belongs to another generation request".into());
        }
        decks.1.remove(&id).ok_or_else(|| "deck disappeared".into())
    })
}

fn generate_document_tab(
    tab: main_core::shell::tab_manager::OpenDocumentTab,
) -> Option<OpenDocumentTab> {
    use main_core::shell::tab_manager::TabKind as T;
    macro_rules! map_tab_kind {
        ($v:expr, $($k:ident),* $(,)?) => {
            match $v { $(T::$k => DocumentTabKind::$k,)* T::Home | T::Help => return None }
        };
    }
    let kind = map_tab_kind!(
        tab.kind, Docs, Sheets, Slides, Pdf, Markdown, Html, Mindmap, Hwp, Epub, Diagram
    );
    Some(OpenDocumentTab {
        id: tab.id,
        kind,
        title: tab.title,
        file_path: tab.file_path,
        active: tab.active,
        dirty: tab.dirty,
    })
}

/// The generate window names its opener with a float id; the tab host with an integer one
fn tab_opener(
    opener: Option<NewDocumentOpener>,
) -> Option<main_core::shell::projects::new_documents::NewDocumentOpener> {
    use main_core::shell::projects::new_documents::NewDocumentOpener as Tab;
    opener.map(|opener| match opener {
        NewDocumentOpener::Home => Tab::Home,
        NewDocumentOpener::Window { web_contents_id } => Tab::Window {
            web_contents_id: web_contents_id as i64,
        },
    })
}

fn failed_save(to_path: bool, message: String) -> SaveAnswer {
    let error = Failure(message);
    if to_path {
        SaveAnswer::ToPath(Err(error))
    } else {
        SaveAnswer::Editor(Err(error))
    }
}

struct NativeCommittedTarget(shell_ipc_w::tabs::CommittedGeneratedTab);

impl GenerateCommittedTarget for NativeCommittedTarget {
    fn created(&self) -> &RendererGeneration {
        self.0.created()
    }
    fn validate_target(&self) -> Result<(), String> {
        self.0.validate_target()
    }
    fn with_terminal_commit(
        &self,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.0.with_terminal_commit(effect)
    }
}

fn with_tabs_cb<R>(
    then: Box<dyn FnOnce(R) + Send>,
    on_err: impl FnOnce(String) -> R,
    consumed_msg: &'static str,
    work: impl FnOnce(&shell_ipc_w::tabs::TabsState, Box<dyn FnOnce(R) + Send>),
) {
    let mut then = Some(then);
    let result = effects::on_core(|provided| {
        let tabs = provided_first::<shell_ipc_w::tabs::TabsState>(provided)
            .ok_or("tab manager is unavailable")?;
        let done = then.take().ok_or(consumed_msg)?;
        work(&tabs, done);
        Ok(())
    });
    if let Err(error) = result
        && let Some(then) = then
    {
        then(on_err(error));
    }
}

fn open_generated_tab(
    authority: &GenerateAuthority,
    editor: shell_ipc_w::tabs::GeneratedEditorOpen,
    request: GenerateOpenRequest,
    cleanup: GenerateWindowCleanup,
    then: Box<dyn FnOnce(GenerateOpenResult) + Send>,
) {
    let owner = match effects::owner(authority) {
        Ok(owner) => owner,
        Err(error) => return then(Err(error)),
    };
    let cancel = authority.cancel.clone();
    with_tabs_cb(
        then,
        Err,
        "tab open continuation already consumed",
        |tabs, done| {
            tabs.open_generated_editor_owned(
                editor,
                owner,
                cancel,
                Box::new(move |answer| {
                    // Only the actual constructor/queue/load receipt consumes the core
                    // token. Source closure after transfer must not re-authorize it.
                    done(answer.and_then(|target| {
                        GenerateCommittedOpen::new(
                            request.token,
                            Box::new(NativeCommittedTarget(target)),
                            cleanup,
                        )
                    }));
                }),
            );
        },
    );
}

macro_rules! delegate_window {
    ($(fn $name:ident(&self, $auth:ident: &GenerateAuthority $(, $arg:ident: $ty:ty)*) -> $ret:ty => $method:ident($($call:expr),*);)*) => {
        $(
            fn $name(&self, $auth: &GenerateAuthority $(, $arg: $ty)*) -> $ret {
                self.windows.$method($auth $(, $call)*)
            }
        )*
    };
}

impl ShellGenerate {
    fn owner_checked(&self, authority: &GenerateAuthority) -> Result<NativeRequestOwner, String> {
        self.check_authority(authority)?;
        effects::owner(authority)
    }

    fn open_editor_tab(
        &self,
        authority: &GenerateAuthority,
        request: GenerateOpenRequest,
        then: Box<dyn FnOnce(GenerateOpenResult) + Send>,
        build: impl FnOnce() -> Result<shell_ipc_w::tabs::GeneratedEditorOpen, String>,
    ) {
        let prepared = self
            .check_authority(authority)
            .and_then(|()| {
                self.windows
                    .prepare_committed_cleanup(authority, request.window)
            })
            .and_then(|cleanup| Ok((cleanup, build()?)));
        match prepared {
            Ok((cleanup, editor)) => open_generated_tab(authority, editor, request, cleanup, then),
            Err(error) => then(Err(error)),
        }
    }

    fn with_owner_tabs<R>(
        &self,
        authority: &GenerateAuthority,
        then: Box<dyn FnOnce(R) + Send>,
        on_err: impl Fn(String) -> R,
        consumed_msg: &'static str,
        work: impl FnOnce(&shell_ipc_w::tabs::TabsState, NativeRequestOwner, Box<dyn FnOnce(R) + Send>),
    ) {
        let owner = match self.owner_checked(authority) {
            Ok(owner) => owner,
            Err(error) => return then(on_err(error)),
        };
        with_tabs_cb(then, on_err, consumed_msg, |tabs, done| {
            work(tabs, owner, done)
        });
    }

    fn run_ui_effect<T: Send + 'static>(
        &self,
        authority: &GenerateAuthority,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, String> {
        self.check_authority(authority)?;
        let owner = effects::owner(authority)?;
        let cancel = authority.cancel.clone();
        let ui = self.cx.ui.clone();
        crate::host::on_ui(&self.cx.ui, move || {
            native_owner::run_accepted_ui(ui.as_ref(), &owner, &cancel, f)
        })
    }
}

impl GenerateShell for ShellGenerate {
    fn check_authority(&self, authority: &GenerateAuthority) -> Result<(), String> {
        self.windows.check_authority(authority)?;
        if authority.is_closed_event() {
            return Ok(());
        }
        effects::owner(authority).map(|_| ())
    }

    fn show_open_dialog(
        &self,
        authority: &GenerateAuthority,
        dialogs: DialogsHost,
        parent: WindowId,
        options: &FileDialog,
    ) -> Result<Option<Vec<PathBuf>>, String> {
        let options = options.clone();
        let picked = self.run_ui_effect(authority, move || dialogs.open(Some(parent), &options))?;
        self.check_authority(authority)?;
        Ok(picked)
    }

    fn open_external(
        &self,
        authority: &GenerateAuthority,
        os_shell: OsShellHost,
        url: &str,
    ) -> Result<(), String> {
        let url = url.to_owned();
        self.run_ui_effect(authority, move || os_shell.open_external(&url))?
    }

    fn send_state(
        &self,
        authority: &GenerateAuthority,
        events: Arc<dyn EventSink>,
        view: ViewId,
        state: &GenerateWindowState,
    ) -> Result<(), String> {
        self.check_authority(authority)?;
        let target = self.windows.delivery_owner(authority, view)?;
        let value = serde_json::to_value(state).map_err(|error| error.to_string())?;
        let args = vec![shell_ipc_a::generate::ipc_of(&value)];
        // EventSink takes its own target-generation fence. Do not recursively
        // acquire that lease while holding the source's authority fence.
        let deliver = effects::commit(authority, || {
            move || events.emit_to_owner_checked(&target, "generate:state", args)
        })?;
        deliver()
    }

    delegate_window! {
        fn create_window(&self, authority: &GenerateAuthority, options: &GenerateWindowOptions, events: GenerateWindowEvents) -> Result<WindowId, String> => create(options, events);
        fn window_view(&self, authority: &GenerateAuthority, window: WindowId) -> Result<Option<ViewId>, String> => view(window);
        fn window_is_destroyed(&self, authority: &GenerateAuthority, window: WindowId) -> Result<bool, String> => is_destroyed(window);
        fn window_is_minimized(&self, authority: &GenerateAuthority, window: WindowId) -> Result<bool, String> => is_minimized(window);
        fn window_restore(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => restore(window);
        fn window_show(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => show(window);
        fn window_focus(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => focus(window);
        fn window_close(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => close(window);
        fn window_remove_menu(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => remove_menu(window);
        fn window_set_title_bar_overlay(&self, authority: &GenerateAuthority, window: WindowId, overlay: &TitleBarOverlay) -> Result<(), String> => update_caption(window, overlay);
        fn watch_theme(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => watch_theme(window, true);
        fn unwatch_theme(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => watch_theme(window, false);
        fn window_load_url(&self, authority: &GenerateAuthority, window: WindowId, url: &str) -> Result<(), String> => load(window, url);
        fn window_load_generate_page(&self, authority: &GenerateAuthority, window: WindowId) -> Result<(), String> => load(window, "genoffice-app://shell/generate.html");
        fn should_use_dark_colors(&self, authority: &GenerateAuthority) -> Result<bool, String> => dark_colors();
    }

    /// `process.env.ELECTRON_RENDERER_URL`: only the Electron dev server sets it
    fn renderer_url(&self) -> Option<String> {
        std::env::var("ELECTRON_RENDERER_URL").ok()
    }

    // ---- `GenerateWindowDeps` ----

    fn lang(&self) -> Lang {
        current_lang()
    }

    fn theme(&self) -> String {
        current_theme()
    }

    fn generate_text(&self, lang: Lang, key: GenerateText) -> String {
        match (lang, key) {
            (Lang::En, GenerateText::WindowTitle) => "Make a new document",
            (Lang::En, GenerateText::DialogAddTitle) => "Add sources",
            (Lang::En, GenerateText::FilterSupported) => "Supported files",
            (Lang::En, GenerateText::Untitled) => "Untitled",
            (Lang::Ko, GenerateText::WindowTitle) => "새 문서 만들기",
            (Lang::Ko, GenerateText::DialogAddTitle) => "자료 더하기",
            (Lang::Ko, GenerateText::FilterSupported) => "지원하는 파일",
            (Lang::Ko, GenerateText::Untitled) => "제목 없음",
        }
        .to_owned()
    }

    fn starred_group_paths(&self, group: &str) -> Vec<String> {
        let path = ShellPaths::new()
            .settings_file()
            .with_file_name("starred.json");
        main_core::docs::starred_files::read_starred_items(&path.to_string_lossy())
            .into_iter()
            .filter(|item| item.group.as_deref() == Some(group))
            .map(|item| item.path)
            .collect()
    }

    fn tab_id_for(&self, web_contents_id: f64) -> Option<String> {
        let view = parse_view_id(web_contents_id)?;
        effects::on_core(|provided| {
            Ok(
                crate::host::shell_tabs::shell_tabs(provided)
                    .and_then(|tabs| tabs.tab_id_for(view)),
            )
        })
        .ok()
        .flatten()
    }

    fn open_target_tab(
        &self,
        authority: &GenerateAuthority,
        handoff: GenerateHandoff,
        opener: Option<NewDocumentOpener>,
        request: GenerateOpenRequest,
        then: Box<dyn FnOnce(GenerateOpenResult) + Send>,
    ) {
        self.open_editor_tab(authority, request, then, || {
            use main_core::packages::electron_utils::generate_handoff::GenerateHandoffTarget as Target;
            let target = match &handoff.target {
                Target::Slides => Target::Slides,
                Target::Html => Target::Html,
                Target::Mindmap => Target::Mindmap,
            };
            let value = serde_json::to_value(handoff).map_err(|error| error.to_string())?;
            Ok(shell_ipc_w::tabs::GeneratedEditorOpen::Generate {
                target,
                handoff: value,
                opener: tab_opener(opener),
            })
        });
    }

    fn can_open_converted(&self) -> bool {
        true
    }

    fn open_converted_tab(
        &self,
        authority: &GenerateAuthority,
        doc: ConvertedDocument,
        opener: Option<NewDocumentOpener>,
        request: GenerateOpenRequest,
        then: Box<dyn FnOnce(GenerateOpenResult) + Send>,
    ) {
        self.open_editor_tab(authority, request, then, || {
            use main_core::packages::electron_utils::generate_handoff::GenerateConvertTarget as Target;
            use main_core::shell::generate::convert::ConvertedContent;
            let (target, content) = match &doc.content {
                ConvertedContent::MindmapToMarkdown { markdown } => (
                    Target::Markdown,
                    serde_json::json!({
                        "kind": "mindmap-to-markdown", "target": "markdown", "markdown": markdown
                    }),
                ),
                ConvertedContent::MindmapToSlides { deck, slide_count } => (
                    Target::Slides,
                    serde_json::json!({
                        "kind": "mindmap-to-slides", "target": "slides", "deck": deck, "slideCount": slide_count
                    }),
                ),
                ConvertedContent::MarkdownToMindmap { outline } => (
                    Target::Mindmap,
                    serde_json::json!({
                        "kind": "markdown-to-mindmap", "target": "mindmap", "outline": outline
                    }),
                ),
            };
            let document = serde_json::json!({
                "id": doc.id, "content": content, "sources": doc.sources, "createdAt": doc.created_at
            });
            Ok(shell_ipc_w::tabs::GeneratedEditorOpen::Conversion {
                target,
                document,
                opener: tab_opener(opener),
            })
        });
    }

    // ---- `deps.openMaterials` ----

    fn open_documents(
        &self,
        authority: &GenerateAuthority,
        then: Box<dyn FnOnce(Result<Vec<OpenDocumentTab>, String>) + Send>,
    ) {
        let authority = authority.clone();
        self.with_owner_tabs(
            &authority,
            then,
            Err,
            "document list continuation already consumed",
            |tabs, owner, done| {
                let auth = authority.clone();
                tabs.open_documents_owned(
                    owner,
                    authority.cancel.clone(),
                    Box::new(move |result| {
                        done(result.and_then(|tabs| {
                            effects::owner(&auth)?;
                            Ok(tabs.into_iter().filter_map(generate_document_tab).collect())
                        }));
                    }),
                );
            },
        );
    }

    fn tab_contents(
        &self,
        authority: &GenerateAuthority,
        tab_id: &str,
    ) -> Result<Option<TabContents>, String> {
        self.check_authority(authority)?;
        let view = effects::on_core(|provided| {
            let tabs = provided_first::<shell_ipc_w::tabs::TabsState>(provided)
                .ok_or("tab manager is unavailable")?;
            Ok(tabs.tab_contents(tab_id))
        })?;
        Ok(view.map(|view| TabContents {
            view,
            destroyed: self.cx.views.label_of_view(view).is_none(),
        }))
    }

    fn reveal_tab(
        &self,
        authority: &GenerateAuthority,
        tab_id: String,
        then: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        let cancel = authority.cancel.clone();
        self.with_owner_tabs(
            authority,
            then,
            Err,
            "tab reveal continuation already consumed",
            |tabs, owner, done| tabs.reveal_tab_owned(&tab_id, owner, cancel, done),
        );
    }

    fn has_save(&self, kind: DocumentTabKind) -> bool {
        matches!(
            kind,
            DocumentTabKind::Docs
                | DocumentTabKind::Sheets
                | DocumentTabKind::Slides
                | DocumentTabKind::Markdown
                | DocumentTabKind::Html
                | DocumentTabKind::Mindmap
        )
    }

    fn save(
        &self,
        authority: &GenerateAuthority,
        need: SaveNeed,
        then: Box<dyn FnOnce(SaveAnswer) + Send>,
    ) {
        let to_path = matches!(&need, SaveNeed::ToPath { .. });
        let authority = authority.clone();
        self.with_owner_tabs(
            &authority,
            then,
            |error| failed_save(to_path, error),
            "save continuation already consumed",
            |tabs, owner, done| {
                let auth = authority.clone();
                tabs.save_material_owned(
                    owner,
                    authority.cancel.clone(),
                    need,
                    Box::new(move |answer| {
                        done(match effects::owner(&auth) {
                            Ok(_) => answer,
                            Err(error) => failed_save(to_path, error),
                        });
                    }),
                );
            },
        );
    }

    /// A timer wakes the owned core continuation, including on owner loss so
    /// that it can acknowledge cancellation. It grants no fresh authority.
    fn set_timeout(&self, authority: &GenerateAuthority, ms: f64, then: Box<dyn FnOnce() + Send>) {
        if let Err(error) = self.check_authority(authority) {
            eprintln!("[generate] timer admission refused: {error}");
            then();
            return;
        }
        let authority = authority.clone();
        let wait = Duration::from_millis(ms.max(0.0) as u64);
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            then();
            drop(authority);
        });
    }

    // ---- `randomUUID()` and `Date.now()` of session.ts ----

    fn new_id(&self) -> String {
        random_uuid()
    }

    fn now_ms(&self) -> f64 {
        now_ms()
    }

    // ---- engines not in main-core ----

    fn parse_file_to_text(
        &self,
        authority: &GenerateAuthority,
        path: &str,
    ) -> Result<ParsedFile, String> {
        self.worker_authority(authority)?;
        let owner = effects::owner(authority)?;
        crate::host::w_files::parse_file_to_text_owned(path, &owner, &authority.cancel)
    }

    /// `OUTLINE_KIND_MARKS.boundary` and `.relationship` of
    /// packages/xmind-engine/src/outline-marks.ts, two constants of the map editor
    fn not_topic_marks(&self) -> [String; 2] {
        ["(boundary)".to_owned(), "(relationship)".to_owned()]
    }

    fn first_sheet_root(
        &self,
        authority: &GenerateAuthority,
        outline: &str,
        untitled: &str,
    ) -> Result<XmindTopic, String> {
        self.worker_authority(authority)?;
        effects::compute(authority, || {
            generate_outline::first_sheet_root(outline, untitled)
        })
    }

    fn create_xmind_document_from_outline(
        &self,
        authority: &GenerateAuthority,
        outline: &str,
        untitled: &str,
    ) -> Result<(), String> {
        self.worker_authority(authority)?;
        effects::compute(authority, || {
            generate_outline::create_xmind_document_from_outline(outline, untitled)
        })
    }

    fn open_blank_deck(&self, authority: &GenerateAuthority) -> Result<u64, String> {
        self.worker_authority(authority)?;
        let deck = effects::compute(authority, || {
            let bytes = pptx_engine::blank::create_blank_pptx(now_ms())?;
            pptx_engine::deck::open_pptx(&bytes)
        })?;
        let owned = OwnedDeck {
            authority: authority.clone(),
            deck,
        };
        effects::commit(authority, || {
            DECKS.with(|decks| {
                let mut decks = decks.borrow_mut();
                let id = decks.0.checked_add(1).ok_or("deck id exhausted")?;
                decks.0 = id;
                decks.1.insert(id, owned);
                Ok(id)
            })
        })?
    }

    fn apply_deck_op(
        &self,
        authority: &GenerateAuthority,
        id: u64,
        op: &JsonValue,
    ) -> Result<OpOutcome, String> {
        self.worker_authority(authority)?;
        let mut owned = effects::commit(authority, || take_deck(authority, id))??;
        let op = jscompat::json_value_to_serde(op);
        let result = apply_outline_deck_op(&mut owned.deck, &op);
        effects::commit(authority, || {
            DECKS.with(|decks| {
                decks.borrow_mut().1.insert(id, owned);
            })
        })?;
        Ok(match result {
            Ok(()) => OpOutcome {
                applied: true,
                first_failure_error: None,
            },
            Err(error) => OpOutcome {
                applied: false,
                first_failure_error: Some(error),
            },
        })
    }

    fn save_deck(&self, authority: &GenerateAuthority, id: u64) -> Result<Vec<u8>, String> {
        self.worker_authority(authority)?;
        let mut owned = effects::commit(authority, || take_deck(authority, id))??;
        effects::compute(authority, || pptx_engine::deck::save_pptx(&mut owned.deck))
    }

    fn release_conversion_resources(&self, authority: &GenerateAuthority) {
        DECKS.with(|decks| {
            decks
                .borrow_mut()
                .1
                .retain(|_, entry| !effects::same_request(&entry.authority, authority))
        });
    }
}

fn apply_outline_deck_op(
    deck: &mut pptx_engine::deck::OpenedPptx,
    op: &serde_json::Value,
) -> Result<(), String> {
    let kind = op
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing operation name")?;
    let index = op
        .get("target")
        .and_then(|target| target.get("slide"))
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("invalid slide target")?;
    if index >= deck.deck.slides.len() {
        return Err(format!("slide {index} does not exist"));
    }
    match kind {
        "addBlankSlide" => {
            pptx_engine::deck::insert_blank_slide(deck, index as f64)?
                .ok_or_else(|| format!("a blank slide could not be inserted after {index}"))?;
        }
        "addElement" => {
            let mut options: pptx_engine::insert::NewElementOptions =
                serde_json::from_value(op.clone()).map_err(|error| error.to_string())?;
            if options.kind.is_empty() {
                return Err("addElement requires a kind".to_owned());
            }
            let rect = options.offset;
            if ![rect.x.0, rect.y.0, rect.cx.0, rect.cy.0]
                .iter()
                .all(|n| n.is_finite())
                || rect.cx.0 < 0.0
                || rect.cy.0 < 0.0
            {
                return Err("addElement requires a finite nonnegative-sized rectangle".to_owned());
            }
            if let Some(paragraphs) = options.paragraphs.as_mut()
                && let Some(tagged) = pptx_engine::generate::tag_hangul_paragraphs(paragraphs)
            {
                *paragraphs = tagged;
            }
            pptx_engine::insert::add_element(
                &mut deck.deck.slides[index],
                &options,
                &random_uuid(),
                now_ms(),
            )?;
        }
        _ => return Err(format!("unsupported generation operation {kind}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_deck() -> pptx_engine::deck::OpenedPptx {
        let bytes = pptx_engine::blank::create_blank_pptx(0.0).unwrap();
        pptx_engine::deck::open_pptx(&bytes).unwrap()
    }

    fn conv_doc(source: &str, target: &str, deck: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "id": "conversion", "sources": [source],
            "content": { "kind": "mindmap-to-slides", "target": target, "deck": deck }
        })
    }

    #[test]
    fn outline_deck_operations_survive_save_and_reopen() {
        let mut deck = blank_deck();
        apply_outline_deck_op(
            &mut deck,
            &serde_json::json!({ "op": "addBlankSlide", "target": { "slide": 0 } }),
        )
        .unwrap();
        apply_outline_deck_op(
            &mut deck,
            &serde_json::json!({
                "op": "addElement", "target": { "slide": 1 }, "kind": "textbox",
                "offset": { "x": 100, "y": 100, "cx": 1000000, "cy": 300000 },
                "paragraphs": [{ "runs": [{ "text": "자료", "fontSize": 20 }] }],
                "bodyPr": { "autoFit": "shrink" }
            }),
        )
        .unwrap();
        let saved = pptx_engine::deck::save_pptx(&mut deck).unwrap();
        let reopened = pptx_engine::deck::open_pptx(&saved).unwrap();
        assert_eq!(reopened.deck.slides.len(), 2);
        assert!(
            serde_json::to_string(&reopened.deck.slides[1])
                .unwrap()
                .contains("자료")
        );
    }

    #[test]
    fn outline_deck_rejects_invalid_slide_before_mutating() {
        let mut deck = blank_deck();
        let bad = serde_json::json!({ "op": "addBlankSlide", "target": { "slide": 9 } });
        assert!(apply_outline_deck_op(&mut deck, &bad).is_err());
        assert_eq!(deck.deck.slides.len(), 1);
    }

    #[test]
    fn converted_seed_rejects_mismatched_target_and_invalid_bytes_before_queueing() {
        assert!(
            PreparedConversion::parse(&conv_doc(
                "/synthetic/input.xmind",
                "markdown",
                serde_json::json!([80, 75])
            ))
            .is_err()
        );
        for byte in [
            serde_json::json!(-1),
            serde_json::json!(256),
            serde_json::json!(1.5),
        ] {
            assert!(
                PreparedConversion::parse(&conv_doc(
                    "/synthetic/input.xmind",
                    "slides",
                    serde_json::json!([byte])
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn converted_seed_retains_real_deck_bytes_and_original_sources() {
        let bytes = pptx_engine::blank::create_blank_pptx(0.0).unwrap();
        let prepared = PreparedConversion::parse(&conv_doc(
            "/synthetic/자료.xmind",
            "slides",
            serde_json::json!(bytes),
        ))
        .unwrap();
        assert_eq!(prepared.sources, ["/synthetic/자료.xmind"]);
        let ConversionSeed::MindmapToSlides(bytes) = prepared.seed else {
            panic!("wrong target");
        };
        assert_eq!(
            pptx_engine::deck::open_pptx(&bytes)
                .unwrap()
                .deck
                .slides
                .len(),
            1
        );
    }
}
