use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::editors::SaveMode;
use crate::ipc::{
    CommandRecoveryConstraint, NativeBrowserOwner, NativeClosureIssuer, NativeClosureReservation,
    NativeEditorCommand, NativeExistingDocumentBinding, NativeInvocationIssuer,
    NativeInvocationOperation, NativeInvocationSelection, NativeRecoveryDecision,
    NativeSaveDestination, NativeSaveRevisionAuthority, NativeSaveRevisionSnapshot,
    NativeSaveSelection, NativeSavedInput, NativeSavedPath, NativeSavedTarget, RecoveryOpenContext,
    RecoveryOpenTarget, RecoveryRequestConstraint, SavedPublication, Sender,
    StartupRecoveryConstraint, Target,
};
use crate::{Surface, WindowId};

fn closure_reservation(
    view: ViewId,
    created: &RendererGeneration,
) -> (NativeClosureReservation, NativeBrowserOwner) {
    let (_, reservation, owner) = NativeClosureIssuer::new_with_owner(view, created.clone());
    (reservation, owner)
}

fn add_view(
    effects: &SyntheticOwnedEffects,
    views: &TestViews,
    id: u32,
) -> (RendererGeneration, NativeRequestOwner) {
    let generation = RendererGeneration::new();
    views.add(ViewId(id), generation.clone());
    let owner = effects.capture_owner(ViewId(id), &generation).unwrap();
    (generation, owner)
}

fn with_new_document_lease(owner: &mut NativeRequestOwner) -> RendererGeneration {
    let document = RendererGeneration::new();
    owner.context = owner.context.clone().with_document_lease(document.clone());
    document
}

fn count_ok(count: &mut usize) -> impl FnMut() -> Result<(), String> + '_ {
    move || {
        *count += 1;
        Ok(())
    }
}

macro_rules! count_arg {
    ($count:expr) => {
        &mut |_| {
            $count += 1;
            Ok(())
        }
    };
}

macro_rules! assert_counted_err {
    ($count:expr, $call:expr) => {{
        let before = $count;
        assert!($call(&mut count_ok(&mut $count)).is_err());
        assert_eq!($count, before);
    }};
}

fn run_ui_with<T: Send + 'static>(
    ui: &Queue,
    post: impl FnOnce(Box<dyn FnOnce(T) + Send>),
    before_drain: impl FnOnce(),
) -> T {
    let result = Arc::new(Mutex::new(None));
    let done = result.clone();
    post(Box::new(move |value| *done.lock().unwrap() = Some(value)));
    assert!(result.lock().unwrap().is_none());
    before_drain();
    ui.drain();
    result.lock().unwrap().take().unwrap()
}

fn run_ui<T: Send + 'static>(ui: &Queue, post: impl FnOnce(Box<dyn FnOnce(T) + Send>)) -> T {
    run_ui_with(ui, post, || ())
}

fn headless_export_operation(
    shutdown: CancelToken,
    cancel: CancelToken,
) -> NativeInvocationOperation {
    NativeInvocationIssuer::new(shutdown).issue(
        NativeInvocationSelection::HeadlessExport {
            surface: Surface::Shell,
            input: "in".into(),
            output: "out".into(),
            format: "pdf".into(),
            page: None,
            ops: None,
            batch: None,
        },
        cancel,
    )
}

fn open_file_command(surface: Surface, path: &str) -> NativeEditorCommand {
    NativeEditorCommand::OpenFile {
        surface,
        path: path.into(),
    }
}

fn recovery_blank_selection() -> NativeInvocationSelection {
    NativeInvocationSelection::RecoveryBlank {
        surface: Surface::Docs,
        title: "Recovery".into(),
    }
}

fn renderer_recovery_target(
    source: NativeRequestOwner,
    participants: Vec<NativeRequestOwner>,
    view: ViewId,
    created: &RendererGeneration,
    cancel: &CancelToken,
) -> RecoveryOpenTarget {
    let (reservation, browser) = closure_reservation(view, created);
    RecoveryOpenTarget::bind(
        RecoveryOpenContext::Renderer {
            source,
            participants,
            cancel: cancel.clone(),
            pending: cancel.clone(),
        },
        view,
        created.clone(),
        reservation,
        browser,
    )
    .unwrap()
}

fn startup_root_fixture(
    effects: &SyntheticOwnedEffects,
    plain: &NativeRequestOwner,
    shutdown: CancelToken,
    startup_cancel: CancelToken,
) -> (
    RendererGeneration,
    NativeRequestOwner,
    NativeInvocationIssuer,
    NativeInvocationOperation,
) {
    let generation = plain.context.renderer().unwrap().clone();
    let owner = effects
        .capture_invocation_root(plain.view, &generation, &SyntheticNativeOrigin::new())
        .unwrap();
    let issuer = NativeInvocationIssuer::new(shutdown);
    let startup = issuer.issue_startup(vec![], false, owner.clone(), startup_cancel);
    (generation, owner, issuer, startup)
}

fn command_recovery_fixture(
    owner: &NativeRequestOwner,
    path: &str,
    participants: Vec<NativeRequestOwner>,
) -> (
    NativeInvocationIssuer,
    NativeInvocationOperation,
    RecoveryOpenTarget,
    CancelToken,
) {
    let generation = owner.context.renderer().unwrap().clone();
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let root = issuer.issue_command(
        open_file_command(Surface::Docs, path),
        CancelToken::default(),
    );
    let child = issuer
        .issue_command_recovery_child(&root, recovery_blank_selection(), CancelToken::default())
        .unwrap();
    let cancel = CancelToken::default();
    let (reservation, browser) = closure_reservation(owner.view, &generation);
    let target = RecoveryOpenTarget::bind_command(
        RecoveryOpenContext::NativeStartup(child),
        owner.view,
        generation,
        reservation,
        browser,
        CommandRecoveryConstraint {
            command: root.clone(),
            participants,
            cancel: cancel.clone(),
            pending: cancel.clone(),
        },
    )
    .unwrap();
    (issuer, root, target, cancel)
}

fn existing_save_binding(
    issuer: &NativeInvocationIssuer,
    surface: Surface,
    selection: NativeSaveSelection,
    owner: NativeRequestOwner,
) -> NativeExistingDocumentBinding {
    issuer
        .issue_existing_document_save(
            surface,
            owner.view,
            selection,
            owner,
            CancelToken::default(),
        )
        .unwrap()
}

fn exact_save_selection(
    surface: Surface,
    owner: NativeRequestOwner,
    path: std::path::PathBuf,
) -> NativeSaveDestination {
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = existing_save_binding(
        &issuer,
        surface,
        NativeSaveSelection::ExactPath(path),
        owner,
    );
    NativeSaveDestination::from_exact_selection(binding).unwrap()
}

fn pdf_save_revision_fixture(
    owner: &mut NativeRequestOwner,
    owner_aliases: usize,
) -> (
    PdfDocumentLease,
    NativeSaveRevisionAuthority,
    NativeSaveRevisionSnapshot,
) {
    let old = PdfDocumentLease::new();
    owner.context = owner
        .context
        .clone()
        .with_document_lease(RendererGeneration::new())
        .with_pdf_revision(old.clone());
    let selection = exact_save_selection(Surface::Pdf, owner.clone(), "output.pdf".into());
    let aliases = vec![owner.clone(); owner_aliases];
    let authority = NativeSaveRevisionAuthority::new(selection, aliases);
    let snapshot = authority.snapshot().unwrap();
    (old, authority, snapshot)
}

#[cfg(unix)]
struct TempDir(std::path::PathBuf);

#[cfg(unix)]
impl TempDir {
    fn new(label: &str) -> Self {
        use std::sync::atomic::AtomicU64;
        use std::time::{SystemTime, UNIX_EPOCH};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn join(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
struct DirectFixture {
    dir: TempDir,
    path: std::path::PathBuf,
    _save_cancel: CancelToken,
    save_pending: CancelToken,
    publication: SavedPublication,
    input: NativeSavedInput,
}

#[cfg(unix)]
fn publish_native_direct_fixture(
    effects: &SyntheticOwnedEffects,
    surface: Surface,
    owner: NativeRequestOwner,
    label: &str,
    name: &str,
    bytes: &[u8],
) -> DirectFixture {
    let dir = TempDir::new(label);
    let path = dir.join(name);
    let selection = exact_save_selection(surface, owner, path.clone());
    let save_cancel = CancelToken::default();
    let save_pending = CancelToken::default();
    let parent = std::fs::File::open(dir.path()).unwrap();
    let write = effects
        .begin_native_direct_write(
            &selection,
            &[],
            &save_cancel,
            &save_pending,
            &[],
            file_commit::prepare_direct(&parent, &path).unwrap(),
        )
        .unwrap();
    let Ok(written) = write.write_owned(bytes.to_vec()) else {
        panic!("fixture write failed");
    };
    let crate::ipc::DirectWriteCompletion::Committed {
        publication,
        snapshot,
    } = written.finish(effects)
    else {
        panic!("fixture publication failed");
    };
    let input = NativeSavedInput::from_written_snapshot(publication.clone(), snapshot).unwrap();
    DirectFixture {
        dir,
        path,
        _save_cancel: save_cancel,
        save_pending,
        publication,
        input,
    }
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue(Mutex<VecDeque<Job>>);
impl Thread for Queue {
    fn post(&self, job: Job) {
        self.0.lock().unwrap().push_back(job);
    }
    fn is_current(&self) -> bool {
        false
    }
}
impl Queue {
    fn drain(&self) {
        loop {
            let next = self.0.lock().unwrap().pop_front();
            match next {
                Some(job) => job(),
                None => break,
            }
        }
    }
}

type DestroyedCallback = Box<dyn Fn(ViewId) + Send + Sync>;
type ReplacedCallback = Box<dyn Fn(ViewId, RendererGeneration) + Send + Sync>;

#[derive(Default)]
struct TestViews {
    current: Mutex<HashMap<ViewId, (Sender, RendererGeneration)>>,
    destroyed: Mutex<Vec<DestroyedCallback>>,
    replaced: Mutex<Vec<ReplacedCallback>>,
}
impl TestViews {
    fn add(&self, view: ViewId, generation: RendererGeneration) {
        self.current.lock().unwrap().insert(
            view,
            (
                Sender {
                    view,
                    window: WindowId(view.0),
                    surface: Surface::Shell,
                },
                generation,
            ),
        );
    }
    fn replace(&self, view: ViewId) {
        let old = {
            let mut current = self.current.lock().unwrap();
            let (_, generation) = current.get_mut(&view).unwrap();
            std::mem::take(generation)
        };
        old.revoke();
        for listener in self.replaced.lock().unwrap().iter() {
            listener(view, old.clone());
        }
    }
}
impl Views for TestViews {
    fn sender_of(&self, view: ViewId) -> Option<Sender> {
        self.current
            .lock()
            .unwrap()
            .get(&view)
            .map(|(sender, _)| *sender)
    }
    fn all(&self) -> Vec<Sender> {
        self.current
            .lock()
            .unwrap()
            .values()
            .map(|(sender, _)| *sender)
            .collect()
    }
    fn renderer_generation(&self, view: ViewId) -> Option<RendererGeneration> {
        self.current
            .lock()
            .unwrap()
            .get(&view)
            .map(|(_, generation)| generation.clone())
    }
    fn on_destroyed(&self, listener: Box<dyn Fn(ViewId) + Send + Sync>) {
        self.destroyed.lock().unwrap().push(listener);
    }
    fn on_renderer_replaced(
        &self,
        listener: Box<dyn Fn(ViewId, RendererGeneration) + Send + Sync>,
    ) {
        self.replaced.lock().unwrap().push(listener);
    }
}

#[derive(Default)]
struct Events {
    sent: Mutex<Vec<(Target, &'static str, Vec<IpcValue>)>>,
    failure: Mutex<Option<String>>,
    failed: Mutex<Vec<String>>,
}
impl EventSink for Events {
    fn emit(&self, target: Target, channel: &'static str, args: Vec<IpcValue>) {
        self.sent.lock().unwrap().push((target, channel, args));
    }
    fn emit_to_owner_checked(
        &self,
        owner: &NativeRequestOwner,
        channel: &'static str,
        args: Vec<IpcValue>,
    ) -> Result<(), String> {
        if let Some(error) = self.failure.lock().unwrap().take() {
            self.failed.lock().unwrap().push(error.clone());
            return Err(error);
        }
        self.emit(Target::View(owner.view), channel, args);
        Ok(())
    }
}

fn model() -> (
    SyntheticOwnedEffects,
    Arc<Queue>,
    Arc<TestViews>,
    Arc<Events>,
    NativeRequestOwner,
) {
    let ui = Arc::new(Queue::default());
    let views = Arc::new(TestViews::default());
    let events = Arc::new(Events::default());
    let generation = RendererGeneration::new();
    views.add(ViewId(1), generation.clone());
    let effects = SyntheticOwnedEffects::new(ui.clone(), views.clone(), events.clone());
    let owner = effects.capture_owner(ViewId(1), &generation).unwrap();
    (effects, ui, views, events, owner)
}

pub(crate) fn editor_effects_fixture() -> crate::hosts::OwnedEffectsHost {
    Arc::new(model().0)
}

#[test]
fn capture_requires_the_exact_current_generation_and_never_grants_native_authority() {
    let (effects, _, views, _, owner) = model();
    assert!(owner.context.authority_ref::<()>().is_none());
    assert!(
        effects
            .capture_owner(ViewId(1), &RendererGeneration::new())
            .is_err()
    );
    views.replace(ViewId(1));
    assert!(
        effects
            .capture_owner(ViewId(1), owner.context.renderer().unwrap())
            .is_err()
    );
    let cancel = CancelToken::default();
    let mut calls = 0;
    assert!(
        effects
            .with_owned_effect(&owner, &owner, &cancel, &cancel, &mut count_ok(&mut calls))
            .is_err()
    );
    assert_eq!(calls, 0);
}

#[test]
fn exact_browser_admission_rejects_replacement_and_foreign_context() {
    let (effects, _, _, _, owner) = model();
    let created = owner.context.renderer().unwrap().clone();
    let (reservation, first) = closure_reservation(owner.view, &created);
    reservation
        .with_initial_owner(&first, |transition| {
            effects.bind_browser_fixture(&owner, &first, transition)
        })
        .unwrap();
    let cancel = CancelToken::default();
    let mut calls = 0;
    effects
        .with_exact_browser_owner_effect(&first, &owner, &cancel, &mut count_ok(&mut calls))
        .unwrap();
    let foreign = effects
        .capture_owner(owner.view, owner.context.renderer().unwrap())
        .unwrap();
    assert!(
        effects
            .with_exact_browser_owner_effect(&first, &foreign, &cancel, &mut count_ok(&mut calls))
            .is_err()
    );
    let (next, _, ()) = reservation
        .prepare_replacement(&first)
        .unwrap()
        .commit(|transition, next| effects.bind_browser_fixture(&owner, next, transition))
        .unwrap();
    assert!(
        effects
            .with_exact_browser_owner_effect(&first, &owner, &cancel, &mut count_ok(&mut calls))
            .is_err()
    );
    effects
        .with_exact_browser_owner_effect(&next, &owner, &cancel, &mut count_ok(&mut calls))
        .unwrap();
    cancel.cancel();
    assert!(
        effects
            .with_exact_browser_owner_effect(&next, &owner, &cancel, &mut count_ok(&mut calls))
            .is_err()
    );
    assert_eq!(calls, 2);
}

#[test]
fn aliased_generations_document_leases_pdf_leases_and_cancel_tokens_lock_once() {
    let (effects, _, _, _, mut owner) = model();
    let renderer = owner.context.renderer().unwrap().clone();
    let pdf = PdfDocumentLease::new();
    owner.context = owner
        .context
        .with_document_lease(renderer.clone())
        .with_pdf_document(pdf.clone())
        .with_pdf_revision(pdf);
    let cancel = owner.loss_token().unwrap();
    let mut count = 0;
    effects
        .with_owned_effect(&owner, &owner, &cancel, &cancel, &mut count_ok(&mut count))
        .unwrap();
    effects
        .with_created_effect(
            &owner,
            &renderer,
            &cancel,
            &cancel,
            &mut count_ok(&mut count),
        )
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        effects.with_owned_effect(&owner, &owner, &cancel, &cancel, &mut || Err(
            "actual effect failed".into()
        )),
        Err("actual effect failed".into())
    );
}

#[test]
fn canceled_pending_scope_and_replaced_pdf_revision_never_run_effects() {
    let (effects, _, _, _, mut owner) = model();
    let cancel = CancelToken::default();
    let pending = CancelToken::default();
    pending.cancel();
    let mut count = 0;
    assert!(
        effects
            .with_owned_effect(&owner, &owner, &cancel, &pending, &mut count_ok(&mut count))
            .is_err()
    );
    let revision = PdfDocumentLease::new();
    owner.context = owner.context.with_pdf_revision(revision.clone());
    revision.revoke_deferred().cancel();
    assert!(
        effects
            .with_created_effect(
                &owner,
                &RendererGeneration::new(),
                &cancel,
                &cancel,
                &mut count_ok(&mut count)
            )
            .is_err()
    );
    assert_eq!(count, 0);
}

#[test]
fn docs_identity_is_captured_and_document_loss_rejects_later_effects() {
    let (effects, _, _, _, owner) = model();
    let lease = RendererGeneration::new();
    let docs = effects
        .capture_docs_owner(
            owner.view,
            owner.context.renderer().unwrap(),
            41,
            lease.clone(),
        )
        .unwrap();
    let other = effects
        .capture_docs_owner(
            owner.view,
            owner.context.renderer().unwrap(),
            42,
            RendererGeneration::new(),
        )
        .unwrap();
    assert_eq!(effects.docs_document_identity(&docs), Some((ViewId(1), 41)));
    assert_eq!(
        effects.docs_document_identity(&other),
        Some((ViewId(1), 42))
    );
    lease.revoke();
    let cancel = CancelToken::default();
    assert!(
        effects
            .with_owned_effect(&owner, &docs, &cancel, &cancel, &mut || Ok(()))
            .is_err()
    );
    assert_eq!(effects.docs_document_identity(&docs), Some((ViewId(1), 41)));
}

#[test]
fn emit_delivers_real_arguments_and_preserves_sink_failure() {
    let (effects, _, _, events, owner) = model();
    let cancel = CancelToken::default();
    effects
        .emit_owned(
            &owner,
            &owner,
            &cancel,
            &cancel,
            "generate:state",
            vec![
                IpcValue::Undefined,
                IpcValue::Bytes(crate::BytesKind::ArrayBuffer, vec![]),
            ],
        )
        .unwrap();
    assert_eq!(
        events.sent.lock().unwrap().as_slice(),
        &[(
            Target::View(owner.view),
            "generate:state",
            vec![
                IpcValue::Undefined,
                IpcValue::Bytes(crate::BytesKind::ArrayBuffer, vec![])
            ]
        )]
    );
    *events.failure.lock().unwrap() = Some("delivery failed".into());
    effects
        .emit_owned(&owner, &owner, &cancel, &cancel, "generate:state", vec![])
        .unwrap();
    assert_eq!(
        events.failed.lock().unwrap().as_slice(),
        &["delivery failed"]
    );
    assert!(
        effects
            .emit_owned(
                &owner,
                &owner,
                &cancel,
                &cancel,
                "not-a-contract-event",
                vec![]
            )
            .is_err()
    );
    assert_eq!(events.sent.lock().unwrap().len(), 1);
}

#[test]
fn synthetic_stream_reentrant_enqueue_is_ordered_and_does_not_hold_its_mutex() {
    struct Reentrant {
        stream: Arc<SyntheticEventStream>,
        owner: NativeRequestOwner,
        seen: Mutex<Vec<String>>,
    }
    impl EventSink for Reentrant {
        fn emit(&self, _: Target, _: &'static str, _: Vec<IpcValue>) {
            panic!("unchecked synthetic event");
        }
        fn emit_to_owner_checked(
            &self,
            _: &NativeRequestOwner,
            _: &'static str,
            args: Vec<IpcValue>,
        ) -> Result<(), String> {
            let IpcValue::String(value) = &args[0] else {
                return Err("unexpected event".into());
            };
            self.seen.lock().unwrap().push(value.clone());
            if value == "first" {
                let mut next = Some(Box::new(SyntheticEventNode {
                    owner: self.owner.clone(),
                    channel: "generate:state",
                    args: vec![IpcValue::String("second".into())],
                    next: None,
                }));
                assert!(!self.stream.enqueue(&mut next)?);
            }
            Ok(())
        }
    }
    let (effects, _, _, _, owner) = model();
    let (stream, first) = effects
        .event_streams
        .prepare(
            &owner,
            "generate:state",
            vec![IpcValue::String("first".into())],
        )
        .unwrap();
    let sink = Reentrant {
        stream: stream.clone(),
        owner,
        seen: Mutex::new(Vec::new()),
    };
    assert!(stream.enqueue(&mut Some(first)).unwrap());
    stream.drain(&sink);
    assert_eq!(*sink.seen.lock().unwrap(), ["first", "second"]);
}

#[test]
fn accepted_ui_action_and_completion_run_after_admission_gates_drop() {
    let (effects, ui, _, _, owner) = model();
    let cancel = CancelToken::default();
    let cancel_in_action = cancel.clone();
    let renderer = owner.context.renderer().unwrap().clone();
    let result = run_ui(&ui, |done| {
        effects.post_ui_owned(
            owner.clone(),
            owner,
            cancel.clone(),
            cancel.clone(),
            Box::new(move || {
                renderer.revoke();
                cancel_in_action.cancel();
                Err("actual constructor failed".into())
            }),
            done,
        );
    });
    assert!(cancel.is_cancelled());
    assert_eq!(result, Err("actual constructor failed".into()));
}

#[test]
fn ui_admission_rechecks_pending_cancellation_and_replacement_at_actual_execution() {
    for replace in [false, true] {
        let (effects, ui, views, _, owner) = model();
        let pending = CancelToken::default();
        let ran = Arc::new(AtomicBool::new(false));
        let action = ran.clone();
        let result = run_ui_with(
            &ui,
            |done| {
                effects.post_ui_owned(
                    owner.clone(),
                    owner,
                    CancelToken::default(),
                    pending.clone(),
                    Box::new(move || {
                        action.store(true, Ordering::SeqCst);
                        Ok(())
                    }),
                    done,
                );
            },
            || {
                if replace {
                    views.replace(ViewId(1));
                } else {
                    pending.cancel();
                }
            },
        );
        assert!(!ran.load(Ordering::SeqCst));
        assert!(result.is_err());
    }
}

#[test]
fn admitted_transition_retires_only_captured_documents_and_notifies_after_all_gates() {
    let (effects, _, _, _, mut owner) = model();
    let document = RendererGeneration::new();
    owner.context = owner.context.with_document_lease(document.clone());
    let renderer = owner.context.renderer().unwrap().clone();
    let observed = Arc::new(Mutex::new(false));
    let notified = observed.clone();
    let pending = CancelToken::default();
    let callback_pending = pending.clone();
    let _subscription = document.loss_token().on_cancel(move || {
        renderer
            .with_active(|| *notified.lock().unwrap() = true)
            .unwrap();
        callback_pending.cancel();
    });
    let cancel = CancelToken::default();
    let unrelated = RendererGeneration::new();
    let result =
        effects.with_owned_transition(&owner, &owner, &cancel, &pending, &mut |retirement| {
            assert!(retirement.retire(&unrelated).is_err());
            retirement.retire(&document)?;
            assert!(!document.is_active());
            assert!(!*observed.lock().unwrap());
            Err("terminal effect failed after retirement".into())
        });
    assert_eq!(
        result,
        Err("terminal effect failed after retirement".into())
    );
    assert!(unrelated.is_active());
    assert!(*observed.lock().unwrap());
    assert!(pending.is_cancelled());
    assert!(owner.loss_token().unwrap().is_cancelled());
}

#[test]
fn many_owner_transition_admits_the_whole_set_and_deduplicates_aliases() {
    let (effects, _, views, _, mut source) = model();
    let mut documents = vec![with_new_document_lease(&mut source)];
    let mut destinations = Vec::new();
    for id in 2..=4 {
        let (_, mut owner) = add_view(&effects, &views, id);
        documents.push(with_new_document_lease(&mut owner));
        destinations.push(owner);
    }
    destinations.push(source.clone());
    destinations.push(destinations[0].clone());
    let notified = Arc::new(Mutex::new(0));
    let subscriptions = documents
        .iter()
        .map(|document| {
            let notified = notified.clone();
            let renderer = source.context.renderer().unwrap().clone();
            document.loss_token().on_cancel(move || {
                renderer
                    .with_active(|| *notified.lock().unwrap() += 1)
                    .unwrap();
            })
        })
        .collect::<Vec<_>>();
    let cancel = CancelToken::default();
    effects
        .with_owned_transition_many(&source, &destinations, &cancel, &cancel, &mut |admitted| {
            for document in &documents {
                admitted.retire(document)?;
            }
            assert_eq!(*notified.lock().unwrap(), 0);
            Ok(())
        })
        .unwrap();
    assert!(documents.iter().all(|document| !document.is_active()));
    assert_eq!(*notified.lock().unwrap(), 4);
    drop(subscriptions);
}

#[test]
fn one_lost_destination_rejects_the_entire_many_owner_transition() {
    let (effects, _, views, _, source) = model();
    let (_, target) = add_view(&effects, &views, 2);
    let cancel = CancelToken::default();
    target.loss_token().unwrap().cancel();
    let mut ran = 0;
    assert!(
        effects
            .with_owned_transition_many(
                &source,
                &[source.clone(), target],
                &cancel,
                &cancel,
                count_arg!(ran),
            )
            .is_err()
    );
    assert_eq!(ran, 0);
}

#[test]
fn published_docs_identity_is_exact_and_old_binding_drop_cannot_remove_its_successor() {
    let (effects, _, _, _, owner) = model();
    let renderer = owner.context.renderer().unwrap();
    let old_document = RendererGeneration::new();
    let old_binding = effects
        .bind_docs_document(owner.view, renderer, 41, old_document.clone())
        .unwrap();
    let captured = effects.capture_owner(owner.view, renderer).unwrap();
    assert_eq!(
        effects.docs_document_identity(&captured),
        Some((owner.view, 41))
    );
    let document = RendererGeneration::new();
    let binding = effects
        .bind_docs_document(owner.view, renderer, 42, document.clone())
        .unwrap();
    drop(old_binding);
    assert!(old_document.is_active());
    let successor = effects.capture_owner(owner.view, renderer).unwrap();
    assert_eq!(
        effects.docs_document_identity(&successor),
        Some((owner.view, 42))
    );
    old_document.revoke();
    let cancel = CancelToken::default();
    assert!(
        effects
            .with_owned_effect(&captured, &successor, &cancel, &cancel, &mut || Ok(()))
            .is_err()
    );
    assert!(
        effects
            .with_owned_effect(&successor, &successor, &cancel, &cancel, &mut || Ok(()))
            .is_ok()
    );
    document.revoke();
    assert!(effects.capture_owner(owner.view, renderer).is_err());
    drop(binding);
    assert_eq!(
        effects.docs_document_identity(&effects.capture_owner(owner.view, renderer).unwrap()),
        None
    );
}

#[test]
fn many_owner_event_uses_the_exact_recipient_and_requires_every_captured_owner() {
    let (effects, _, views, events, source) = model();
    let destinations = [2, 3].map(|id| add_view(&effects, &views, id).1);
    let cancel = CancelToken::default();
    effects
        .emit_owned_many(
            &source,
            &destinations,
            1,
            &cancel,
            &cancel,
            "generate:state",
            vec![IpcValue::Undefined],
        )
        .unwrap();
    assert_eq!(
        events.sent.lock().unwrap().as_slice(),
        &[(
            Target::View(ViewId(3)),
            "generate:state",
            vec![IpcValue::Undefined]
        )]
    );
    assert!(
        effects
            .emit_owned_many(
                &source,
                &destinations,
                2,
                &cancel,
                &cancel,
                "generate:state",
                vec![]
            )
            .is_err()
    );
    destinations[0].loss_token().unwrap().cancel();
    assert!(
        effects
            .emit_owned_many(
                &source,
                &destinations,
                1,
                &cancel,
                &cancel,
                "generate:state",
                vec![]
            )
            .is_err()
    );
    assert_eq!(events.sent.lock().unwrap().len(), 1);
}

#[test]
fn many_owner_ui_action_runs_after_all_gates_and_returns_its_real_error() {
    let (effects, ui, views, _, source) = model();
    let (_, target) = add_view(&effects, &views, 2);
    let cancel = CancelToken::default();
    let target_loss = target.loss_token().unwrap();
    let action_loss = target_loss.clone();
    let result = run_ui(&ui, |done| {
        effects.post_ui_owned_many(
            source.clone(),
            vec![source, target],
            cancel.clone(),
            cancel,
            Box::new(move || {
                action_loss.cancel();
                Err("actual native action failed".into())
            }),
            done,
        );
    });
    assert!(target_loss.is_cancelled());
    assert_eq!(result, Err("actual native action failed".into()));
}

#[test]
fn many_owner_ui_action_rechecks_every_owner_after_posting() {
    let (effects, ui, views, _, source) = model();
    let (_, target) = add_view(&effects, &views, 2);
    let cancel = CancelToken::default();
    let called = Arc::new(AtomicBool::new(false));
    let action_called = called.clone();
    let result = run_ui_with(
        &ui,
        |done| {
            effects.post_ui_owned_many(
                source.clone(),
                vec![source, target],
                cancel.clone(),
                cancel,
                Box::new(move || {
                    action_called.store(true, Ordering::SeqCst);
                    Ok(())
                }),
                done,
            );
        },
        || views.replace(ViewId(2)),
    );
    assert!(!called.load(Ordering::SeqCst));
    assert!(result.is_err());
}

#[test]
fn standalone_many_admission_requires_every_lifetime_and_releases_before_action() {
    let (effects, _, views, _, origin) = model();
    let (_, mut target) = add_view(&effects, &views, 2);
    let document = with_new_document_lease(&mut target);
    let cancel = CancelToken::default();
    let result = admit_many(
        &origin,
        &[origin.clone(), target.clone()],
        &cancel,
        &cancel,
        || {
            document.revoke();
            Err::<(), _>("actual dialog failed")
        },
    )
    .unwrap();
    assert_eq!(result, Err("actual dialog failed"));
    let mut called = false;
    assert!(admit_many(&origin, &[target], &cancel, &cancel, || called = true).is_err());
    assert!(!called);
}

#[test]
fn invocation_admission_requires_registered_identity_and_every_lifetime() {
    let (effects, _, views, events, owner) = model();
    let cancel = CancelToken::default();
    let operation = headless_export_operation(cancel.clone(), cancel.clone());
    let target = operation
        .reserve_target(owner.view, owner.context.renderer().unwrap().clone())
        .unwrap();
    let document = register_native_invocation_fixture(&target, owner.clone()).unwrap();
    assert!(register_native_invocation_fixture(&target, owner.clone()).is_err());
    let mut count = 0;
    let run_effect = |who, participants, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_invocation_effect(&document, who, participants, &cancel, &cancel, f)
    };
    let emit_inv = |index, args| {
        effects.emit_native_invocation_many(
            &document,
            &owner,
            std::slice::from_ref(&owner),
            index,
            &cancel,
            &cancel,
            "generate:state",
            args,
        )
    };
    run_effect(
        &owner,
        std::slice::from_ref(&owner),
        &mut count_ok(&mut count),
    )
    .unwrap();
    assert_eq!(count, 1);
    emit_inv(0, vec![IpcValue::Undefined]).unwrap();
    assert_eq!(events.sent.lock().unwrap().len(), 1);
    assert!(emit_inv(1, vec![]).is_err());
    assert_eq!(
        run_effect(&owner, &[], &mut || Err("actual failure".into())),
        Err("actual failure".into())
    );
    let different = effects
        .capture_owner(owner.view, owner.context.renderer().unwrap())
        .unwrap();
    assert_counted_err!(count, |f| run_effect(&different, &[], f));
    views.replace(owner.view);
    assert_counted_err!(count, |f| run_effect(&owner, &[], f));
    assert!(emit_inv(0, vec![]).is_err());
    assert_eq!(count, 1);
}

#[test]
fn recovery_pdf_revision_transition_retains_successor_and_notifies_after_cleanup() {
    let (effects, _, _, _, receiver) = model();
    let created = receiver.context.renderer().unwrap().clone();
    let cancel = CancelToken::default();
    let target =
        renderer_recovery_target(receiver.clone(), vec![], receiver.view, &created, &cancel);
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    target.retain_native_registration(receiver.clone()).unwrap();
    let (old, next) = (PdfDocumentLease::new(), PdfDocumentLease::new());
    let destination = NativeRequestOwner {
        view: receiver.view,
        context: receiver.context.clone().with_pdf_revision(old.clone()),
    };
    let stale = target.authority_snapshot().unwrap();
    let mut renewal = stale
        .prepare_pdf_revision_renewal(std::slice::from_ref(&destination), &old, &next)
        .unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let observed = order.clone();
    let _loss = old
        .loss_token()
        .on_cancel(move || observed.lock().unwrap().push("notify"));
    let cleanup = order.clone();
    let mut successor = None;
    effects
        .with_recovery_pdf_revision_transition(
            &receipt,
            &receiver,
            std::slice::from_ref(&destination),
            &cancel,
            &cancel,
            &old,
            &next,
            &mut renewal,
            &mut || cleanup.lock().unwrap().push("cleanup"),
            &mut |admitted, renewal| {
                renewal.commit(admitted)?;
                successor = renewal.successor_for(&destination).cloned();
                Ok(())
            },
        )
        .unwrap();
    assert!(stale.with_current(|| ()).is_none());
    assert_eq!(
        target.authority_snapshot().unwrap().with_current(|| ()),
        Some(())
    );
    assert_eq!(*order.lock().unwrap(), ["cleanup", "notify"]);
    assert!(
        successor
            .unwrap()
            .pdf_revision()
            .unwrap()
            .same_document(&next)
    );
    assert!(!old.is_live());
}

#[test]
fn recovery_pdf_revision_transition_rejects_wrong_or_lost_participants_and_unwinds_safely() {
    let (effects, _, views, _, receiver) = model();
    let created = receiver.context.renderer().unwrap().clone();
    let cancel = CancelToken::default();
    let target =
        renderer_recovery_target(receiver.clone(), vec![], receiver.view, &created, &cancel);
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    target.retain_native_registration(receiver.clone()).unwrap();
    let (old, next) = (PdfDocumentLease::new(), PdfDocumentLease::new());
    let destination = NativeRequestOwner {
        view: receiver.view,
        context: receiver.context.clone().with_pdf_revision(old.clone()),
    };
    let snapshot = target.authority_snapshot().unwrap();
    let mut renewal = snapshot
        .prepare_pdf_revision_renewal(std::slice::from_ref(&destination), &old, &next)
        .unwrap();
    let other_target =
        renderer_recovery_target(receiver.clone(), vec![], receiver.view, &created, &cancel);
    let other_receipt = effects
        .commit_recovery_seed(&other_target, &mut || Ok(()))
        .unwrap();
    other_target
        .retain_native_registration(receiver.clone())
        .unwrap();
    let try_transition = |r: &crate::ipc::RecoverySeedReceipt,
                          dests: &[NativeRequestOwner],
                          old_lease: &PdfDocumentLease,
                          ren: &mut crate::ipc::PreparedRecoveryAuthorityRenewal,
                          commit_flag: bool| {
        effects.with_recovery_pdf_revision_transition(
            r,
            &receiver,
            dests,
            &cancel,
            &cancel,
            old_lease,
            &next,
            ren,
            &mut || {},
            &mut |admitted, ren| {
                if commit_flag {
                    ren.commit(admitted)
                } else {
                    Ok(())
                }
            },
        )
    };
    let dest_slice = std::slice::from_ref(&destination);
    assert!(try_transition(&other_receipt, dest_slice, &old, &mut renewal, true).is_err());
    let wrong = PdfDocumentLease::new();
    assert!(try_transition(&receipt, dest_slice, &wrong, &mut renewal, false).is_err());
    let mut wrong_successor = snapshot
        .prepare_pdf_revision_renewal(dest_slice, &old, &PdfDocumentLease::new())
        .unwrap();
    assert!(try_transition(&receipt, dest_slice, &old, &mut wrong_successor, true).is_err());
    assert!(old.is_live());
    let (lost_generation, lost) = add_view(&effects, &views, 2);
    lost_generation.revoke();
    assert!(
        try_transition(
            &receipt,
            &[destination.clone(), lost],
            &old,
            &mut renewal,
            false
        )
        .is_err()
    );
    let order = Arc::new(Mutex::new(Vec::new()));
    let observed = order.clone();
    let _loss = old
        .loss_token()
        .on_cancel(move || observed.lock().unwrap().push("notify"));
    let cleanup = order.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = effects.with_recovery_pdf_revision_transition(
            &receipt,
            &receiver,
            &[destination],
            &cancel,
            &cancel,
            &old,
            &next,
            &mut renewal,
            &mut || cleanup.lock().unwrap().push("cleanup"),
            &mut |admitted, renewal| {
                renewal.commit(admitted)?;
                panic!("after PDF retirement");
            },
        );
    }));
    assert!(result.is_err());
    assert_eq!(*order.lock().unwrap(), ["cleanup", "notify"]);
}

#[test]
fn recovery_seed_and_final_effect_require_original_lineage() {
    let (effects, _, views, events, source) = model();
    let (created, receiver) = add_view(&effects, &views, 2);
    let cancel = CancelToken::default();
    let target = renderer_recovery_target(
        source.clone(),
        vec![source.clone()],
        receiver.view,
        &created,
        &cancel,
    );
    let mut count = 0;
    let renderer = receiver.context.renderer().unwrap();
    let dialog_effect = |generation: &RendererGeneration,
                         f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_recovery_dialog_effect(&target, &receiver, generation, &cancel, &cancel, f)
    };
    let emit_dialog = |args| {
        effects.emit_recovery_dialog(
            &target,
            &receiver,
            renderer,
            &cancel,
            &cancel,
            "generate:state",
            args,
        )
    };
    effects
        .with_recovery_seed_effect(&target, &mut count_ok(&mut count))
        .unwrap();
    assert_counted_err!(count, |f| dialog_effect(&RendererGeneration::new(), f));
    dialog_effect(renderer, &mut count_ok(&mut count)).unwrap();
    emit_dialog(vec![IpcValue::Undefined]).unwrap();
    assert_eq!(
        events.sent.lock().unwrap().as_slice(),
        &[(
            Target::View(receiver.view),
            "generate:state",
            vec![IpcValue::Undefined]
        )]
    );
    *events.failure.lock().unwrap() = Some("delivery failed".into());
    emit_dialog(vec![]).unwrap();
    assert_eq!(
        events.failed.lock().unwrap().as_slice(),
        &["delivery failed"]
    );
    assert!(
        effects
            .commit_recovery_seed(&target, &mut || Err("enqueue failed".into()))
            .is_err()
    );
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    assert!(
        effects
            .commit_recovery_seed(&target, &mut || Ok(()))
            .is_err()
    );
    target.retain_native_registration(receiver.clone()).unwrap();
    assert_counted_err!(count, |f| dialog_effect(renderer, f));
    assert!(emit_dialog(vec![]).is_err());
    assert_counted_err!(count, |f| effects.with_recovery_seed_effect(&target, f));
    let other = effects.capture_owner(receiver.view, renderer).unwrap();
    let request = CancelToken::default();
    assert_counted_err!(count, |f| effects
        .with_recovery_open_effect(&receipt, &other, &request, f));
    cancel.cancel();
    effects
        .with_recovery_open_effect(&receipt, &receiver, &request, &mut count_ok(&mut count))
        .unwrap();
    let extra = CancelToken::default();
    extra.cancel();
    let fresh_pending = CancelToken::default();
    assert_counted_err!(count, |f| {
        effects.with_recovery_open_effect_many_extra(
            &receipt,
            &receiver,
            &[],
            &request,
            &fresh_pending,
            &[&extra],
            f,
        )
    });
    let pending = CancelToken::default();
    pending.cancel();
    assert_counted_err!(count, |f| {
        effects.with_recovery_open_effect_pending(&receipt, &receiver, &request, &pending, f)
    });
    source.context.renderer().unwrap().revoke();
    let active = CancelToken::default();
    assert_counted_err!(count, |f| {
        effects.with_recovery_open_effect_many(
            &receipt,
            &receiver,
            std::slice::from_ref(&source),
            &request,
            &active,
            f,
        )
    });
    request.cancel();
    assert_counted_err!(count, |f| effects
        .with_recovery_open_effect(&receipt, &receiver, &request, f));
    assert_eq!(count, 3);
}

#[test]
fn native_recovery_uses_the_reserved_target_and_operation_shutdown() {
    let (effects, _, _, _, owner) = model();
    let shutdown = CancelToken::default();
    let operation = NativeInvocationIssuer::new(shutdown.clone()).issue(
        NativeInvocationSelection::RecoveryFile {
            surface: Surface::Shell,
            path: "recovery".into(),
            decision: NativeRecoveryDecision::Restore,
        },
        CancelToken::default(),
    );
    let (reservation, browser) = closure_reservation(owner.view, owner.context.renderer().unwrap());
    let target = RecoveryOpenTarget::bind(
        RecoveryOpenContext::NativeStartup(operation),
        owner.view,
        owner.context.renderer().unwrap().clone(),
        reservation,
        browser,
    )
    .unwrap();
    let mut count = 0;
    effects
        .with_recovery_seed_effect(&target, &mut count_ok(&mut count))
        .unwrap();
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    register_recovery_fixture(&target, owner.clone()).unwrap();
    effects
        .with_recovery_open_effect(
            &receipt,
            &owner,
            &CancelToken::default(),
            &mut count_ok(&mut count),
        )
        .unwrap();
    shutdown.cancel();
    assert!(
        effects
            .with_recovery_open_effect(
                &receipt,
                &owner,
                &CancelToken::default(),
                &mut count_ok(&mut count)
            )
            .is_err()
    );
    assert_eq!(count, 2);
}

#[test]
fn startup_constraint_survives_seed_and_final_recovery_admission() {
    let (effects, _, _, _, plain) = model();
    let (created, owner, issuer, startup) = startup_root_fixture(
        &effects,
        &plain,
        CancelToken::default(),
        CancelToken::default(),
    );
    let bind_startup =
        |startup: NativeInvocationOperation, cancel: CancelToken, pending: CancelToken| {
            let child = issuer
                .issue_recovery_child(&startup, recovery_blank_selection(), CancelToken::default())
                .unwrap();
            let (reservation, browser) = closure_reservation(owner.view, &created);
            RecoveryOpenTarget::bind_startup(
                RecoveryOpenContext::NativeStartup(child),
                owner.view,
                created.clone(),
                reservation,
                browser,
                StartupRecoveryConstraint {
                    startup,
                    shell: owner.clone(),
                    participants: vec![owner.clone()],
                    cancel,
                    pending,
                },
                None,
            )
            .unwrap()
        };
    let cancelled = CancelToken::default();
    let target = bind_startup(startup.clone(), cancelled.clone(), CancelToken::default());
    cancelled.cancel();
    assert!(
        effects
            .commit_recovery_seed(&target, &mut || Ok(()))
            .is_err()
    );

    let pending = CancelToken::default();
    let target = bind_startup(startup, CancelToken::default(), pending.clone());
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    register_recovery_fixture(&target, owner.clone()).unwrap();
    effects
        .with_recovery_open_effect(&receipt, &owner, &CancelToken::default(), &mut || Ok(()))
        .unwrap();
    pending.cancel();
    assert!(
        effects
            .with_recovery_open_effect(&receipt, &owner, &CancelToken::default(), &mut || Ok(()))
            .is_err()
    );
    assert!(
        effects
            .settle_recovery_seed(&receipt, &owner, &CancelToken::default(), Ok(()))
            .is_err()
    );
}

#[test]
fn command_recovery_keeps_command_authority_through_seed_and_acknowledgement() {
    let (effects, _, _, _, owner) = model();
    let (issuer, root, target, cancel) = command_recovery_fixture(&owner, "recovery.docx", vec![]);
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    register_recovery_fixture(&target, owner.clone()).unwrap();
    let document = target
        .invocation_target()
        .unwrap()
        .registered_document()
        .unwrap();
    let wrong_root = issuer.issue_command(NativeEditorCommand::OpenHome, CancelToken::default());
    let run_target = |op| {
        effects.with_command_recovery_target_effect(
            op,
            &document,
            &owner,
            &[],
            &cancel,
            &cancel,
            &mut || Ok(()),
        )
    };
    assert!(run_target(&wrong_root).is_err());
    run_target(&root).unwrap();
    effects
        .with_recovery_open_effect(&receipt, &owner, &cancel, &mut || Ok(()))
        .unwrap();
    root.finish();
    assert!(run_target(&root).is_err());
    assert!(
        effects
            .with_recovery_open_effect(&receipt, &owner, &cancel, &mut || Ok(()))
            .is_err()
    );
    assert!(
        effects
            .settle_recovery_seed(&receipt, &owner, &cancel, Ok(()))
            .is_err()
    );
}

#[test]
fn command_recovery_registration_rejects_root_revoked_after_seed() {
    let (effects, _, _, _, owner) = model();
    let (_, root, target, _) = command_recovery_fixture(&owner, "recovery.docx", vec![]);
    effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    root.finish();
    assert!(register_recovery_fixture(&target, owner).is_err());
    assert!(target.registered_owner().is_none());
}

#[test]
fn command_recovery_retains_participant_until_final_admission() {
    let (effects, _, views, _, owner) = model();
    let (other_generation, participant) = add_view(&effects, &views, 2);
    let (_, _, target, cancel) = command_recovery_fixture(&owner, "copy.docx", vec![participant]);
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    register_recovery_fixture(&target, owner.clone()).unwrap();
    other_generation.revoke();
    assert!(
        effects
            .with_recovery_open_effect(&receipt, &owner, &cancel, &mut || Ok(()))
            .is_err()
    );
}

#[test]
fn native_command_event_enqueues_only_for_the_selected_live_generation() {
    let (effects, _, views, events, owner) = model();
    let created = owner.context.renderer().unwrap().clone();
    let cancel = CancelToken::default();
    let command = open_file_command(Surface::Sheets, "book.xlsx");
    let operation = NativeInvocationIssuer::new(CancelToken::default())
        .issue_command(command.clone(), CancelToken::default());
    effects
        .emit_native_command_creation_many(
            &operation,
            &command,
            &created,
            std::slice::from_ref(&owner),
            0,
            &cancel,
            &cancel,
            "menu:action",
            vec![IpcValue::String("open".into())],
        )
        .unwrap();
    assert_eq!(events.sent.lock().unwrap().len(), 1);
    views.replace(owner.view);
    assert!(
        effects
            .emit_native_command_creation_many(
                &operation,
                &command,
                &created,
                &[owner],
                0,
                &cancel,
                &cancel,
                "menu:action",
                vec![]
            )
            .is_err()
    );
    assert_eq!(events.sent.lock().unwrap().len(), 1);
}

#[test]
fn native_command_preparation_requires_the_selected_root_or_exact_startup_parent() {
    let (effects, _, _, _, plain) = model();
    let (generation, owner, issuer, startup) = startup_root_fixture(
        &effects,
        &plain,
        CancelToken::default(),
        CancelToken::default(),
    );
    let command = open_file_command(Surface::Docs, "selected.docx");
    let other = open_file_command(Surface::Docs, "other.docx");
    let cancel = CancelToken::default();
    let root = issuer.issue_command(command.clone(), CancelToken::default());
    let other_startup = issuer.issue_startup(vec![], false, owner.clone(), CancelToken::default());
    let child = issuer
        .issue_command_child(&startup, command.clone(), CancelToken::default())
        .unwrap();
    let mut calls = 0;
    let prep = |op, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_command_preparation_effect(op, &command, &[], &cancel, &cancel, f)
    };
    let startup_prep = |cmd, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_startup_command_preparation_effect(
            &startup,
            &owner,
            &child,
            cmd,
            &[],
            &cancel,
            &cancel,
            f,
        )
    };
    prep(&root, &mut count_ok(&mut calls)).unwrap();
    assert_counted_err!(calls, |f| prep(&child, f));
    assert_counted_err!(calls, |f| startup_prep(&other, f));
    startup_prep(&command, &mut count_ok(&mut calls)).unwrap();
    let target = child.reserve_target(owner.view, generation).unwrap();
    let document = register_native_invocation_fixture(&target, owner.clone()).unwrap();
    let startup_target = |root_op, cmd, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_startup_command_target_effect(
            root_op,
            &owner,
            &child,
            cmd,
            &document,
            &owner,
            &[],
            &cancel,
            &cancel,
            f,
        )
    };
    startup_target(&startup, &command, &mut count_ok(&mut calls)).unwrap();
    assert_counted_err!(calls, |f| startup_target(&other_startup, &command, f));
    assert_counted_err!(calls, |f| startup_target(&startup, &other, f));
    startup.finish();
    assert_counted_err!(calls, |f| startup_target(&startup, &command, f));
    assert_eq!(calls, 3);
}

#[test]
fn startup_command_target_rejects_lost_child_and_replaced_renderer() {
    let (effects, _, views, _, plain) = model();
    let (generation, owner, issuer, startup) = startup_root_fixture(
        &effects,
        &plain,
        CancelToken::default(),
        CancelToken::default(),
    );
    let command = open_file_command(Surface::Docs, "selected.docx");
    let cancel = CancelToken::default();
    let make_child_doc = |generation: RendererGeneration| {
        let child = issuer
            .issue_command_child(&startup, command.clone(), CancelToken::default())
            .unwrap();
        let target = child.reserve_target(owner.view, generation).unwrap();
        let document = register_native_invocation_fixture(&target, owner.clone()).unwrap();
        (child, document)
    };
    let (child, document) = make_child_doc(generation.clone());
    child.finish();
    assert!(
        effects
            .with_startup_command_target_effect(
                &startup,
                &owner,
                &child,
                &command,
                &document,
                &owner,
                &[],
                &cancel,
                &cancel,
                &mut || Ok(())
            )
            .is_err()
    );
    let (child, document) = make_child_doc(generation);
    views.replace(owner.view);
    assert!(
        effects
            .with_startup_command_target_effect(
                &startup,
                &owner,
                &child,
                &command,
                &document,
                &owner,
                &[],
                &cancel,
                &cancel,
                &mut || Ok(())
            )
            .is_err()
    );
}

#[test]
fn invocation_fixture_preserves_explicit_lineage_across_docs_publication() {
    let (effects, _, _, _, original) = model();
    let generation = original.context.renderer().unwrap().clone();
    let provenance = SyntheticNativeOrigin::new();
    let root = effects
        .capture_invocation_root(original.view, &generation, &provenance)
        .unwrap();
    let cancel = CancelToken::default();
    let operation = headless_export_operation(cancel.clone(), cancel.clone());
    let target = operation
        .reserve_target(root.view, generation.clone())
        .unwrap();
    let document = register_native_invocation_fixture(&target, root).unwrap();
    let document_lease = RendererGeneration::new();
    let _binding = effects
        .bind_docs_document(original.view, &generation, 7, document_lease.clone())
        .unwrap();
    let candidate = effects
        .capture_invocation_docs(original.view, &generation, &provenance)
        .unwrap();
    let foreign = effects
        .capture_invocation_docs(original.view, &generation, &SyntheticNativeOrigin::new())
        .unwrap();
    let mut count = 0;
    let inv_effect = |who, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_invocation_effect(&document, who, &[], &cancel, &cancel, f)
    };
    let same_origin = |who, extra: &[&CancelToken]| {
        effects.with_same_native_origin_effect(
            document.owner(),
            who,
            &[],
            &cancel,
            &cancel,
            extra,
            &mut || Ok(()),
        )
    };
    inv_effect(&candidate, &mut count_ok(&mut count)).unwrap();
    same_origin(&candidate, &[&cancel]).unwrap();
    assert!(same_origin(&foreign, &[]).is_err());
    let extra = CancelToken::default();
    extra.cancel();
    assert!(same_origin(&candidate, &[&extra]).is_err());
    assert_counted_err!(count, |f| inv_effect(&foreign, f));
    document_lease.revoke();
    assert_counted_err!(count, |f| inv_effect(&candidate, f));
    assert_eq!(count, 1);
}

#[test]
fn prepared_dialog_fixture_binds_selection_and_refuses_expired_target() {
    let cancel = CancelToken::default();
    let operation = NativeInvocationIssuer::new(CancelToken::default()).issue(
        NativeInvocationSelection::RecoveryFile {
            surface: Surface::Slides,
            path: "old.ppt".into(),
            decision: NativeRecoveryDecision::Restore,
        },
        cancel.clone(),
    );
    let created = RendererGeneration::new();
    let (reservation, browser) = closure_reservation(ViewId(830), &created);
    let target = RecoveryOpenTarget::bind(
        RecoveryOpenContext::NativeStartup(operation),
        ViewId(830),
        created,
        reservation,
        browser,
    )
    .unwrap();
    let snapshot = target.authority_snapshot().unwrap();
    let selected = recovery_save(&target, &snapshot, || Some("selected.pptx".into()))
        .unwrap()
        .unwrap();
    assert_eq!(selected.path(), std::path::Path::new("selected.pptx"));
    assert_eq!(selected.target().view(), target.view());
    assert!(
        recovery_save(&target, &snapshot, || None)
            .unwrap()
            .is_none()
    );
    cancel.cancel();
    let called = std::cell::Cell::new(false);
    assert!(
        recovery_save(&target, &snapshot, || {
            called.set(true);
            Some("forbidden".into())
        })
        .is_err()
    );
    assert!(!called.get());
}

#[test]
fn recovery_seed_commit_requires_original_request_constraint() {
    let (effects, _, views, _, source) = model();
    let created = RendererGeneration::new();
    views.add(ViewId(2), created.clone());
    let control = CancelToken::default();
    let request = CancelToken::default();
    let (reservation, browser) = closure_reservation(ViewId(2), &created);
    let target = RecoveryOpenTarget::bind_request(
        RecoveryOpenContext::Renderer {
            source: source.clone(),
            participants: vec![],
            cancel: control.clone(),
            pending: control,
        },
        ViewId(2),
        created,
        reservation,
        browser,
        RecoveryRequestConstraint {
            source,
            participants: vec![],
            cancel: request.clone(),
            pending: request.clone(),
        },
    )
    .unwrap();
    request.cancel();
    let mut called = 0;
    assert!(
        effects
            .commit_recovery_seed(&target, &mut count_ok(&mut called))
            .is_err()
    );
    assert_eq!(called, 0);
    assert!(!target.is_seed_committed());
}

#[test]
fn recovery_commit_and_settlement_notify_after_admission_gates_drop() {
    let (effects, _, views, _, source) = model();
    let source_generation = source.context.renderer().unwrap().clone();
    let (created, receiver) = add_view(&effects, &views, 2);
    let cancel = CancelToken::default();
    let target = renderer_recovery_target(source, vec![], receiver.view, &created, &cancel);
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let _preparation = target.preparation_loss_token().on_cancel(move || {
        source_generation.revoke();
        observed.store(true, Ordering::SeqCst);
    });
    let receipt = effects
        .commit_recovery_seed(&target, &mut || Ok(()))
        .unwrap();
    assert!(notified.load(Ordering::SeqCst));
    target.retain_native_registration(receiver.clone()).unwrap();
    let settled = Arc::new(AtomicBool::new(false));
    let observed = settled.clone();
    let _subscription = receipt.on_settled(move |result| {
        assert_eq!(result, Err("load failed".into()));
        created.revoke();
        observed.store(true, Ordering::SeqCst);
    });
    effects
        .settle_recovery_seed(&receipt, &receiver, &cancel, Err("load failed".into()))
        .unwrap();
    assert!(settled.load(Ordering::SeqCst));
    assert_eq!(receipt.settlement(), Some(Err("load failed".into())));
    assert!(
        effects
            .settle_recovery_seed(&receipt, &receiver, &cancel, Ok(()))
            .is_err()
    );
}

#[test]
fn deferred_recovery_notifications_survive_unwind_after_admission() {
    let (_, _, _, _, source) = model();
    let generation = source.context.renderer().unwrap().clone();
    let cancel = CancelToken::default();
    let created = RendererGeneration::new();
    let target = renderer_recovery_target(source, vec![], ViewId(2), &created, &cancel);
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let reenter = generation.clone();
    let _sub = target.preparation_loss_token().on_cancel(move || {
        reenter.revoke();
        observed.store(true, Ordering::SeqCst);
    });
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut notification = DeferredPreparation(None);
        generation.with_active(|| {
            target.commit_seed_from_admitted(|| Ok(())).unwrap();
            notification.0 = Some(target.preparation_loss_token());
            panic!("after committed seed");
        });
    }));
    assert!(unwind.is_err());
    assert!(notified.load(Ordering::SeqCst));
    let receipt = target.committed_seed().unwrap();
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let generation = RendererGeneration::new();
    let reenter = generation.clone();
    let _sub = receipt.on_settled(move |_| {
        reenter.revoke();
        observed.store(true, Ordering::SeqCst);
    });
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut notification = DeferredSettlement(None);
        generation.with_active(|| {
            notification.0 = Some(receipt.settle_from_admitted(Ok(())).unwrap());
            panic!("after committed settlement");
        });
    }));
    assert!(unwind.is_err());
    assert!(notified.load(Ordering::SeqCst));
    assert_eq!(receipt.settlement(), Some(Ok(())));
}

#[test]
fn native_operation_fixture_requires_explicit_origin_and_every_lifetime() {
    let (effects, _, _, events, plain) = model();
    let shutdown = CancelToken::default();
    let (generation, origin, issuer, operation) =
        startup_root_fixture(&effects, &plain, shutdown.clone(), CancelToken::default());
    let unbound = issuer.issue(
        NativeInvocationSelection::StartupLaunch {
            paths: vec![],
            reopened_by_installer: false,
        },
        CancelToken::default(),
    );
    let recovery = issuer.issue(
        NativeInvocationSelection::RecoveryFile {
            surface: Surface::Shell,
            path: "copy".into(),
            decision: NativeRecoveryDecision::Restore,
        },
        CancelToken::default(),
    );
    let cancel = CancelToken::default();
    let mut calls = 0;
    let op_effect = |op, who, participants, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_operation_effect(op, who, participants, &cancel, &cancel, f)
    };
    assert_counted_err!(calls, |f| op_effect(&unbound, &origin, &[], f));
    assert_counted_err!(calls, |f| op_effect(&recovery, &origin, &[], f));
    let foreign = effects
        .capture_invocation_root(plain.view, &generation, &SyntheticNativeOrigin::new())
        .unwrap();
    assert_counted_err!(calls, |f| op_effect(&operation, &foreign, &[], f));
    let mut different_document = origin.clone();
    with_new_document_lease(&mut different_document);
    assert_counted_err!(calls, |f| op_effect(
        &operation,
        &different_document,
        &[],
        f
    ));
    assert_counted_err!(calls, |f| op_effect(&operation, &plain, &[], f));
    op_effect(
        &operation,
        &origin,
        std::slice::from_ref(&origin),
        &mut count_ok(&mut calls),
    )
    .unwrap();
    effects
        .emit_native_operation_many(
            &operation,
            &origin,
            std::slice::from_ref(&origin),
            0,
            &cancel,
            &cancel,
            "generate:state",
            vec![IpcValue::Undefined],
        )
        .unwrap();
    assert_eq!(events.sent.lock().unwrap().len(), 1);
    shutdown.cancel();
    assert_counted_err!(calls, |f| op_effect(&operation, &origin, &[], f));
    assert_eq!(calls, 1);
}

#[test]
fn startup_recovery_requires_both_operation_lifetimes_and_registered_child() {
    let (effects, _, _, events, plain) = model();
    let startup_cancel = CancelToken::default();
    let (generation, owner, issuer, startup) =
        startup_root_fixture(&effects, &plain, CancelToken::default(), startup_cancel);
    let child_cancel = CancelToken::default();
    let selection = NativeInvocationSelection::RecoveryFile {
        surface: Surface::Shell,
        path: "copy".into(),
        decision: NativeRecoveryDecision::Restore,
    };
    let operation = issuer
        .issue_recovery_child(&startup, selection.clone(), child_cancel.clone())
        .unwrap();
    let unrelated = issuer.issue(selection, CancelToken::default());
    let unrelated_target = unrelated
        .reserve_target(owner.view, generation.clone())
        .unwrap();
    let unrelated_child =
        register_native_invocation_fixture(&unrelated_target, owner.clone()).unwrap();
    let target = operation.reserve_target(owner.view, generation).unwrap();
    let child = register_native_invocation_fixture(&target, owner.clone()).unwrap();
    let cancel = CancelToken::default();
    let mut calls = 0;
    let run_rec = |doc: &crate::ipc::NativeInvocationDocument,
                   participants: &[NativeRequestOwner],
                   f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_startup_recovery_effect(
            &startup,
            &owner,
            doc,
            &owner,
            participants,
            &cancel,
            &cancel,
            f,
        )
    };
    let emit_rec = |index, args| {
        effects.emit_startup_recovery_many(
            &startup,
            &owner,
            &child,
            &owner,
            std::slice::from_ref(&owner),
            index,
            &cancel,
            &cancel,
            "generate:state",
            args,
        )
    };
    assert_counted_err!(calls, |f| run_rec(&unrelated_child, &[], f));
    run_rec(
        &child,
        &[owner.clone(), owner.clone()],
        &mut count_ok(&mut calls),
    )
    .unwrap();
    emit_rec(0, vec![IpcValue::Undefined]).unwrap();
    assert_eq!(events.sent.lock().unwrap().len(), 1);
    assert!(emit_rec(1, vec![]).is_err());
    child_cancel.cancel();
    assert_counted_err!(calls, |f| run_rec(&child, &[], f));
    assert_eq!(calls, 1);
}

#[test]
fn startup_recovery_creation_and_seed_require_the_selected_parent_and_reservation() {
    let (effects, _, _, _, plain) = model();
    let cancel = CancelToken::default();
    let (created, owner, issuer, startup) =
        startup_root_fixture(&effects, &plain, CancelToken::default(), cancel.clone());
    let other = issuer.issue_startup(vec![], false, owner.clone(), cancel.clone());
    let selection = recovery_blank_selection();
    let child = issuer
        .issue_recovery_child(&startup, selection.clone(), CancelToken::default())
        .unwrap();
    let unrelated = issuer
        .issue_recovery_child(&other, selection, CancelToken::default())
        .unwrap();
    let mut effects_seen = 0;
    let create_effect = |op, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_startup_recovery_creation_effect(
            &startup,
            &owner,
            op,
            &created,
            &[],
            &cancel,
            &cancel,
            f,
        )
    };
    assert_counted_err!(effects_seen, |f| create_effect(&unrelated, f));
    create_effect(&child, &mut count_ok(&mut effects_seen)).unwrap();
    let target = child.reserve_target(owner.view, created).unwrap();
    let seed_effect = |pending, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_startup_recovery_seed_effect(
            &startup,
            &owner,
            &target,
            &[],
            &cancel,
            pending,
            f,
        )
    };
    seed_effect(&cancel, &mut count_ok(&mut effects_seen)).unwrap();
    let pending = CancelToken::default();
    pending.cancel();
    assert_counted_err!(effects_seen, |f| seed_effect(&pending, f));
    child.finish();
    assert_counted_err!(effects_seen, |f| seed_effect(&cancel, f));
    assert_eq!(effects_seen, 2);
}

#[test]
fn created_many_rejects_lost_created_lifetime_without_running_effect() {
    let (effects, _, _, _, owner) = model();
    let created = RendererGeneration::new();
    let cancel = CancelToken::default();
    let mut calls = 0;
    effects
        .with_created_many_effect(
            &owner,
            std::slice::from_ref(&owner),
            &created,
            &cancel,
            &cancel,
            &mut count_ok(&mut calls),
        )
        .unwrap();
    created.revoke();
    assert!(
        effects
            .with_created_many_effect(
                &owner,
                std::slice::from_ref(&owner),
                &created,
                &cancel,
                &cancel,
                &mut count_ok(&mut calls)
            )
            .is_err()
    );
    assert_eq!(calls, 1);
}

#[test]
fn native_command_gates_the_exact_selection_target_and_pending_lifetime() {
    let (effects, _, _, _, owner) = model();
    let generation = owner.context.renderer().unwrap().clone();
    let shutdown = CancelToken::default();
    let cancel = CancelToken::default();
    let issuer = NativeInvocationIssuer::new(shutdown.clone());
    let command = open_file_command(Surface::Docs, "selected.docx");
    let other = open_file_command(Surface::Docs, "other.docx");
    let operation = issuer.issue_command(command.clone(), cancel.clone());
    let forged = issuer.issue(
        NativeInvocationSelection::NativeCommand(command.clone()),
        cancel.clone(),
    );
    let mut calls = 0;
    let create_cmd = |op: &NativeInvocationOperation,
                      cmd: &NativeEditorCommand,
                      generation: &RendererGeneration,
                      f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_command_creation_effect(op, cmd, generation, &[], &cancel, &cancel, f)
    };
    assert_counted_err!(calls, |f| create_cmd(&forged, &command, &generation, f));
    assert_counted_err!(calls, |f| create_cmd(&operation, &other, &generation, f));
    create_cmd(&operation, &command, &generation, &mut count_ok(&mut calls)).unwrap();
    let target = operation.reserve_target(owner.view, generation).unwrap();
    let document = register_native_invocation_fixture(&target, owner.clone()).unwrap();
    let pending = CancelToken::default();
    let target_cmd = |f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_native_command_target_effect(
            &operation,
            &command,
            &document,
            &owner,
            &[],
            &cancel,
            &pending,
            f,
        )
    };
    target_cmd(&mut count_ok(&mut calls)).unwrap();
    pending.cancel();
    assert_counted_err!(calls, target_cmd);
    shutdown.cancel();
    assert_counted_err!(calls, |f| create_cmd(
        &operation,
        &command,
        target.created(),
        f
    ));
    assert_eq!(calls, 2);
}

#[test]
fn existing_document_save_uses_the_exact_document_and_live_controls() {
    let (effects, ui, views, events, mut owner) = model();
    let document = with_new_document_lease(&mut owner);
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = existing_save_binding(
        &issuer,
        Surface::Docs,
        NativeSaveSelection::ExactPath("chosen.docx".into()),
        owner.clone(),
    );
    let cancel = CancelToken::default();
    let pending = CancelToken::default();
    let mut count = 0;
    let save_effect = |c, p, f: &mut dyn FnMut() -> Result<(), String>| {
        effects.with_existing_document_save_effect(&binding, &[], c, p, f)
    };
    save_effect(&cancel, &pending, &mut count_ok(&mut count)).unwrap();
    effects
        .emit_existing_document_save_many(
            &binding,
            &[owner.clone()],
            0,
            &cancel,
            &pending,
            "generate:state",
            vec![IpcValue::String("saved".into())],
        )
        .unwrap();
    assert_eq!(events.sent.lock().unwrap().len(), 1);
    let rejected = CancelToken::default();
    rejected.cancel();
    assert_counted_err!(count, |f| save_effect(&rejected, &pending, f));
    assert_counted_err!(count, |f| save_effect(&cancel, &rejected, f));
    let command = NativeEditorCommand::SaveDocument {
        surface: Surface::Docs,
        view: owner.view,
        selection: NativeSaveSelection::ExactPath("chosen.docx".into()),
    };
    assert_counted_err!(count, |f| {
        effects.with_native_command_preparation_effect(
            binding.operation(),
            &command,
            &[],
            &cancel,
            &pending,
            f,
        )
    });
    assert_counted_err!(count, |f| {
        effects.with_native_command_creation_effect(
            binding.operation(),
            &command,
            owner.context.renderer().unwrap(),
            &[],
            &cancel,
            &pending,
            f,
        )
    });
    let result = run_ui_with(
        &ui,
        |done| {
            effects.post_ui_existing_document_save(
                binding.clone(),
                vec![],
                cancel.clone(),
                pending.clone(),
                Box::new(|| Ok(())),
                done,
            );
        },
        || document.revoke(),
    );
    assert!(result.is_err());
    assert_counted_err!(count, |f| save_effect(&cancel, &pending, f));
    views.replace(owner.view);
    assert!(
        effects
            .emit_existing_document_save_many(
                &binding,
                &[owner],
                0,
                &cancel,
                &pending,
                "generate:state",
                vec![],
            )
            .is_err()
    );
    binding.operation().finish();
    assert_counted_err!(count, |f| save_effect(&cancel, &pending, f));
    assert_eq!(count, 1);
    assert_eq!(events.sent.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn stale_actor_revision_cannot_truncate_native_save() {
    use std::fs::{self, File};
    let dir = TempDir::new("synthetic-save-revision");
    let path = dir.join("output.pdf");
    fs::write(&path, b"original").unwrap();
    let (effects, _, _, _, mut owner) = model();
    with_new_document_lease(&mut owner);
    let selection = exact_save_selection(Surface::Pdf, owner, path.clone());
    let parent = File::open(dir.path()).unwrap();
    let prepared = file_commit::prepare_direct(&parent, &path).unwrap();
    let mut validated = false;
    let rejected = effects.begin_native_direct_write_validated(
        &selection,
        &[],
        &CancelToken::default(),
        &CancelToken::default(),
        &[],
        prepared,
        &mut || {
            validated = true;
            Err("stale revision".into())
        },
    );
    assert!(validated);
    assert!(matches!(
        rejected,
        Err(crate::ipc::DirectWriteStartError::Admission(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"original");
    let (directory, stage) = staged_replacement(
        dir.path(),
        "output.pdf",
        b"replacement",
        file_commit::PublicationMode::Replace,
    );
    let mut validated = false;
    let rejected = effects.publish_native_staged_write_validated(
        &selection,
        &[],
        &CancelToken::default(),
        &CancelToken::default(),
        &[],
        stage,
        &mut || {
            validated = true;
            Err("stale revision".into())
        },
    );
    assert!(validated);
    let stage = match rejected {
        Err(crate::ipc::StagedWriteError::Admission { stage, .. }) => stage,
        _ => panic!("stale stage was not retained"),
    };
    assert_eq!(fs::read(&path).unwrap(), b"original");
    let (stage, _) = (*stage).into_parts();
    assert!(stage.remove().is_ok());
    directory.remove().unwrap();
}

#[cfg(unix)]
#[test]
fn native_reload_retires_both_pdf_leases_before_deferred_notification() {
    use crate::hosts::{CommittedPdfReload, PreparedAcceptedPdfReload};
    let (effects, _, views, _, mut old) = model();
    let slot = PdfDocumentLease::new();
    let revision = PdfDocumentLease::new();
    old.context = old
        .context
        .with_document_lease(RendererGeneration::new())
        .with_pdf_document(slot.clone())
        .with_pdf_revision(revision.clone());
    let fixture = publish_native_direct_fixture(
        &effects,
        Surface::Pdf,
        old.clone(),
        "synthetic-reload",
        "output.pdf",
        b"synthetic pdf",
    );
    let next_generation = RendererGeneration::new();
    let saved_path = NativeSavedPath::Selected(fixture.publication);
    let accept = || {
        let mut prepared = PreparedAcceptedPdfReload::new(
            fixture.input.clone(),
            saved_path.clone(),
            old.clone(),
            next_generation.clone(),
            CancelToken::default(),
            CancelToken::default(),
            Arc::new(|_| true),
            vec![old.clone()],
            CancelToken::default(),
            CancelToken::default(),
            Vec::new(),
        )
        .unwrap();
        let mut accepted = None;
        effects
            .with_saved_reload_acceptance(
                &fixture.input,
                &saved_path,
                &[old.clone()],
                &CancelToken::default(),
                &CancelToken::default(),
                &[],
                &mut |permit| {
                    accepted = Some(prepared.commit(permit)?);
                    Ok(())
                },
            )
            .unwrap();
        accepted.unwrap()
    };
    let (marker, handoff) = accept();
    let (_, unchecked) = accept();
    views.add(old.view, next_generation.clone());
    let mut successor = effects.capture_owner(old.view, &next_generation).unwrap();
    successor.context = successor
        .context
        .with_document_lease(RendererGeneration::new())
        .with_pdf_document(PdfDocumentLease::new())
        .with_pdf_revision(PdfDocumentLease::new());
    let loaded =
        CommittedPdfReload::from_completed_native_load(successor.clone(), marker.clone()).unwrap();
    assert!(unchecked.complete(loaded).is_err());
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let _subscription = slot
        .loss_token()
        .on_cancel(move || observed.store(true, Ordering::SeqCst));
    let before = notified.clone();
    effects
        .with_native_save_reload_completion_effect(
            &handoff,
            &successor,
            &mut || assert!(!before.load(Ordering::SeqCst)),
            &mut |retirement| retirement.retire(),
        )
        .unwrap();
    let mut parser_calls = 0;
    let stopped = CancelToken::default();
    stopped.cancel();
    assert!(
        effects
            .with_native_save_reload_parser_effect(
                &handoff,
                &successor,
                &stopped,
                count_arg!(parser_calls),
            )
            .is_err()
    );
    effects
        .with_native_save_reload_parser_effect(
            &handoff,
            &successor,
            &CancelToken::default(),
            &mut |input| {
                assert_eq!(input.bytes(), b"synthetic pdf");
                parser_calls += 1;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(parser_calls, 1);
    let loaded = CommittedPdfReload::from_completed_native_load(successor.clone(), marker).unwrap();
    assert!(handoff.complete(loaded).is_ok());
    assert!(!slot.is_live());
    assert!(!revision.is_live());
    assert!(notified.load(Ordering::SeqCst));
    assert!(slot.with_live(|| ()).is_none());
    drop(fixture.dir);
}

#[test]
fn native_selection_swap_fences_old_snapshot_before_loss_notification() {
    let (effects, _, _, events, mut owner) = model();
    with_new_document_lease(&mut owner);
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = existing_save_binding(
        &issuer,
        Surface::Docs,
        NativeSaveSelection::Mode(SaveMode::SaveAs),
        owner.clone(),
    );
    let first =
        NativeSaveDestination::from_native_save_dialog(binding.clone(), "first.docx".into())
            .unwrap();
    let next =
        NativeSaveDestination::from_native_save_dialog(binding, "second.docx".into()).unwrap();
    let authority = NativeSaveRevisionAuthority::new(first, Vec::new());
    let snapshot = authority.snapshot().unwrap();
    let foreign = existing_save_binding(
        &issuer,
        Surface::Docs,
        NativeSaveSelection::Mode(SaveMode::SaveAs),
        owner.clone(),
    );
    let foreign =
        NativeSaveDestination::from_native_save_dialog(foreign, "other.docx".into()).unwrap();
    assert!(snapshot.prepare_selection(foreign).is_err());
    let mut prepared = snapshot.prepare_selection(next).unwrap();
    let cancel = CancelToken::default();
    let rejected = CancelToken::default();
    rejected.cancel();
    let swap = |prepared: &mut crate::ipc::PreparedNativeSaveSelection,
                extra: &[&CancelToken],
                before: &mut dyn FnMut()| {
        effects.with_native_save_selection_transition(
            prepared,
            &[],
            &cancel,
            &cancel,
            extra,
            before,
            &mut |permit, prepared| prepared.commit(permit).map(|_| ()),
        )
    };
    assert!(swap(&mut prepared, &[&rejected], &mut || {}).is_err());
    assert!(!prepared.is_committed());
    let mut before_called = false;
    swap(&mut prepared, &[], &mut || {
        before_called = true;
        assert!(!snapshot.loss_token().is_cancelled());
        assert!(
            effects
                .with_native_save_revision_snapshot_effect(
                    &snapshot,
                    &[],
                    &cancel,
                    &cancel,
                    &[],
                    &mut || Ok(()),
                )
                .is_err()
        );
        assert!(
            effects
                .emit_native_save_revision_snapshot(
                    &snapshot,
                    &[owner.clone()],
                    0,
                    &cancel,
                    &cancel,
                    &[],
                    "generate:state",
                    vec![],
                )
                .is_err()
        );
    })
    .unwrap();
    assert!(before_called);
    assert!(snapshot.loss_token().is_cancelled());
    assert!(events.sent.lock().unwrap().is_empty());
    assert!(swap(&mut prepared, &[], &mut || {}).is_err());
}

#[test]
fn native_save_revision_retires_aliases_and_non_renderer_pairs_atomically() {
    let (effects, _, views, _, mut owner) = model();
    let (raw_old, next, raw_next) = (
        PdfDocumentLease::new(),
        PdfDocumentLease::new(),
        PdfDocumentLease::new(),
    );
    let (old, authority, snapshot) = pdf_save_revision_fixture(&mut owner, 2);
    let callback_view = ViewId(22);
    let (_, mut callback) = add_view(&effects, &views, 22);
    callback.context = callback.context.with_pdf_revision(old.clone());
    let pairs = vec![
        (old.clone(), next.clone()),
        (raw_old.clone(), raw_next.clone()),
    ];
    let mut prepared = snapshot
        .prepare_with_request_aliases(pairs.clone(), &[callback.clone()])
        .unwrap();
    let mut stale = snapshot.prepare(pairs).unwrap();
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let _subscription = snapshot
        .loss_token()
        .on_cancel(move || observed.store(true, Ordering::SeqCst));
    let before = notified.clone();
    let cancel = CancelToken::default();
    effects
        .with_native_save_revision_transition(
            &mut prepared,
            &[owner],
            &cancel,
            &cancel,
            &[],
            &mut || assert!(!before.load(Ordering::SeqCst)),
            &mut |admitted, prepared| prepared.commit(admitted).map(|_| ()),
        )
        .unwrap();
    assert!(
        prepared
            .renewed_request_owner(&callback)
            .unwrap()
            .pdf_revision()
            .unwrap()
            .same_document(&next)
    );
    assert!(
        authority
            .snapshot()
            .unwrap()
            .aliases()
            .iter()
            .all(|owner| owner.view != callback_view)
    );
    assert!(!old.is_live() && !raw_old.is_live());
    assert!(next.is_live() && raw_next.is_live());
    assert!(notified.load(Ordering::SeqCst));
    assert!(
        effects
            .with_native_save_revision_transition(
                &mut stale,
                &[],
                &cancel,
                &cancel,
                &[],
                &mut || {},
                &mut |admitted, prepared| prepared.commit(admitted).map(|_| ()),
            )
            .is_err()
    );
}

#[test]
fn native_save_revision_rejects_cancelled_extra_before_retirement() {
    let (effects, _, _, _, mut owner) = model();
    let (old, _authority, snapshot) = pdf_save_revision_fixture(&mut owner, 0);
    let mut prepared = snapshot
        .prepare(vec![(old.clone(), PdfDocumentLease::new())])
        .unwrap();
    let cancel = CancelToken::default();
    let extra = CancelToken::default();
    extra.cancel();
    let mut called = false;
    assert!(
        effects
            .with_native_save_revision_transition(
                &mut prepared,
                &[],
                &cancel,
                &cancel,
                &[&extra],
                &mut || {},
                &mut |admitted, prepared| {
                    called = true;
                    prepared.commit(admitted).map(|_| ())
                }
            )
            .is_err()
    );
    assert!(!called);
    assert!(old.is_live());
}

#[test]
fn native_save_revision_rejects_revoked_request_alias_without_retiring() {
    let (effects, _, views, _, mut owner) = model();
    let (old, _authority, snapshot) = pdf_save_revision_fixture(&mut owner, 0);
    let (generation, callback) = add_view(&effects, &views, 22);
    let mut prepared = snapshot
        .prepare_with_request_aliases(vec![(old.clone(), PdfDocumentLease::new())], &[callback])
        .unwrap();
    generation.revoke();
    let cancel = CancelToken::default();
    let mut called = false;
    assert!(
        effects
            .with_native_save_revision_transition(
                &mut prepared,
                &[],
                &cancel,
                &cancel,
                &[],
                &mut || {},
                &mut |admitted, prepared| {
                    called = true;
                    prepared.commit(admitted).map(|_| ())
                }
            )
            .is_err()
    );
    assert!(!called);
    assert!(old.is_live());
}

#[test]
fn native_save_revision_notifies_after_committed_callback_panics() {
    let (effects, _, _, _, mut owner) = model();
    let (old, _authority, snapshot) = pdf_save_revision_fixture(&mut owner, 0);
    let mut prepared = snapshot
        .prepare(vec![(old.clone(), PdfDocumentLease::new())])
        .unwrap();
    let notified = Arc::new(AtomicBool::new(false));
    let observed = notified.clone();
    let _subscription = snapshot
        .loss_token()
        .on_cancel(move || observed.store(true, Ordering::SeqCst));
    let cleaned = Arc::new(AtomicBool::new(false));
    let cleanup = cleaned.clone();
    let cancel = CancelToken::default();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        effects.with_native_save_revision_transition(
            &mut prepared,
            &[],
            &cancel,
            &cancel,
            &[],
            &mut || cleanup.store(true, Ordering::SeqCst),
            &mut |admitted, prepared| {
                prepared.commit(admitted)?;
                panic!("synthetic actor panic");
            },
        )
    }));
    assert!(result.is_err());
    assert!(cleaned.load(Ordering::SeqCst));
    assert!(notified.load(Ordering::SeqCst));
    assert!(!old.is_live());
}

#[test]
fn existing_save_rejects_a_different_native_origin_on_the_same_renderer() {
    let (effects, _, _, _, original) = model();
    let generation = original.context.renderer().unwrap().clone();
    let provenance = SyntheticNativeOrigin::new();
    let mut owner = effects
        .capture_invocation_root(original.view, &generation, &provenance)
        .unwrap();
    with_new_document_lease(&mut owner);
    let foreign = effects
        .capture_invocation_root(original.view, &generation, &SyntheticNativeOrigin::new())
        .unwrap();
    let cancel = CancelToken::default();
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = existing_save_binding(
        &issuer,
        Surface::Docs,
        NativeSaveSelection::Mode(SaveMode::Save),
        owner.clone(),
    );
    let mut calls = 0;
    effects
        .with_existing_document_same_origin_effect(
            &binding,
            &owner,
            &[],
            &cancel,
            &cancel,
            &[],
            &mut count_ok(&mut calls),
        )
        .unwrap();
    assert!(
        effects
            .with_existing_document_same_origin_effect(
                &binding,
                &foreign,
                &[],
                &cancel,
                &cancel,
                &[],
                &mut count_ok(&mut calls)
            )
            .is_err()
    );
    assert_eq!(calls, 1);
}

#[test]
fn existing_document_save_stops_when_only_the_native_operation_finishes() {
    let (effects, _, _, _, mut owner) = model();
    with_new_document_lease(&mut owner);
    let issuer = NativeInvocationIssuer::new(CancelToken::default());
    let binding = existing_save_binding(
        &issuer,
        Surface::Docs,
        NativeSaveSelection::ExactPath("chosen.docx".into()),
        owner,
    );
    let cancel = CancelToken::default();
    effects
        .with_existing_document_save_effect(&binding, &[], &cancel, &cancel, &mut || Ok(()))
        .unwrap();
    binding.operation().finish();
    assert!(
        effects
            .with_existing_document_save_effect(&binding, &[], &cancel, &cancel, &mut || Ok(()))
            .is_err()
    );
}

#[test]
fn native_generated_path_receipt_retains_selected_binding_and_participants() {
    let (effects, _, views, _, mut owner) = model();
    let document = with_new_document_lease(&mut owner);
    let (_, participant) = add_view(&effects, &views, 2);
    let selection = exact_save_selection(Surface::Docs, owner.clone(), "chosen.docx".into());
    let host: crate::hosts::OwnedEffectsHost = Arc::new(effects);
    let make_receipt = |participants, additional| {
        crate::hosts::CommittedGeneratedPath::from_existing_document_save(
            selection.clone(),
            owner.clone(),
            participants,
            CancelToken::default(),
            CancelToken::default(),
            additional,
            host.clone(),
        )
        .unwrap()
    };
    let document_receipt = make_receipt(Vec::new(), Vec::new());
    let additional = CancelToken::default();
    let callback_receipt = make_receipt(Vec::new(), vec![additional.clone()]);
    let receipt = make_receipt(vec![participant], Vec::new());
    let mut committed = 0;
    receipt
        .with_terminal_commit(&mut count_ok(&mut committed))
        .unwrap();
    views.replace(ViewId(2));
    assert!(
        receipt
            .with_terminal_commit(&mut count_ok(&mut committed))
            .is_err()
    );
    additional.cancel();
    assert!(
        callback_receipt
            .with_terminal_commit(&mut || Ok(()))
            .is_err()
    );
    assert_eq!(committed, 1);
    document.revoke();
    assert!(
        document_receipt
            .with_terminal_commit(&mut || Ok(()))
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn native_saved_path_admits_only_live_selected_save_controls() {
    let (effects, _, views, _, mut owner) = model();
    with_new_document_lease(&mut owner);
    let (_, participant) = add_view(&effects, &views, 2);
    let fixture = publish_native_direct_fixture(
        &effects,
        Surface::Docs,
        owner,
        "synthetic-path",
        "chosen.docx",
        b"saved",
    );
    let path = NativeSavedPath::Selected(fixture.publication);
    let host: crate::hosts::OwnedEffectsHost = Arc::new(effects);
    let cancel = CancelToken::default();
    let pending = CancelToken::default();
    let extra = CancelToken::default();
    let mut calls = 0;
    let run_path = |extras: &[CancelToken], f: &mut dyn FnMut() -> Result<(), String>| {
        path.with_effect(
            &host,
            std::slice::from_ref(&participant),
            &cancel,
            &pending,
            extras,
            f,
        )
    };
    run_path(std::slice::from_ref(&extra), &mut count_ok(&mut calls)).unwrap();
    let mut plan_calls = 0;
    host.with_prepared_saved_publication(
        path.publication(),
        std::slice::from_ref(&participant),
        &cancel,
        &pending,
        &[],
        &mut |admit| {
            admit(&mut count_ok(&mut plan_calls))?;
            assert_counted_err!(plan_calls, admit);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(plan_calls, 1);
    extra.cancel();
    assert_counted_err!(calls, |f| run_path(std::slice::from_ref(&extra), f));
    fixture.save_pending.cancel();
    assert!(run_path(&[], &mut || Ok(())).is_err());
    views.replace(ViewId(2));
    assert_counted_err!(calls, |f| run_path(&[], f));
    assert_eq!(calls, 1);
    drop(fixture.dir);
}

#[cfg(unix)]
#[test]
fn saved_document_admits_retained_bytes_only_for_exact_live_origin() {
    use std::fs;
    let (effects, _, views, _, mut source) = model();
    with_new_document_lease(&mut source);
    let fixture = publish_native_direct_fixture(
        &effects,
        Surface::Docs,
        source,
        "synthetic-saved",
        "saved.pdf",
        b"committed",
    );
    fs::rename(&fixture.path, fixture.dir.join("old.pdf")).unwrap();
    fs::write(&fixture.path, b"replacement").unwrap();
    let generation = RendererGeneration::new();
    let view = ViewId(2);
    views.add(view, generation.clone());
    let origin = SyntheticNativeOrigin::new();
    let docs_generation = RendererGeneration::new();
    let _binding = effects
        .bind_docs_document(view, &generation, 41, docs_generation.clone())
        .unwrap();
    let owner = effects
        .capture_invocation_docs(view, &generation, &origin)
        .unwrap();
    let foreign = effects
        .capture_invocation_root(view, &generation, &SyntheticNativeOrigin::new())
        .unwrap();
    let (reservation, browser) = closure_reservation(view, &generation);
    let cancel = CancelToken::default();
    let target = NativeSavedTarget::prepare(
        fixture.input,
        NativeSavedPath::Selected(fixture.publication),
        Surface::Pdf,
        view,
        generation,
        reservation.clone(),
        browser.clone(),
        vec![],
        cancel.clone(),
        CancelToken::default(),
        vec![],
    )
    .unwrap();
    reservation
        .with_initial_owner(&browser, |transition| {
            effects.bind_browser_fixture(&owner, &browser, transition)?;
            target.validate_in_transition(transition)?.commit();
            Ok(())
        })
        .unwrap();
    let document = target.register_from_native_admitted(owner.clone()).unwrap();
    let mut calls = 0;
    effects
        .with_native_saved_document_same_origin(
            &document,
            &owner,
            &cancel,
            &[],
            &cancel,
            &cancel,
            &[],
            &mut |input| {
                assert_eq!(input.bytes(), b"committed");
                calls += 1;
                Ok(())
            },
        )
        .unwrap();
    assert!(
        effects
            .with_native_saved_document_same_origin(
                &document,
                &foreign,
                &cancel,
                &[],
                &cancel,
                &cancel,
                &[],
                count_arg!(calls),
            )
            .is_err()
    );
    let stopped = CancelToken::default();
    stopped.cancel();
    assert!(
        effects
            .with_native_saved_document_input(
                &document,
                &[],
                &stopped,
                &cancel,
                &[],
                count_arg!(calls),
            )
            .is_err()
    );
    let stage_media = |req_cancel, stage: &SavedStageFixture| {
        effects.stage_saved_docs_media(
            &document,
            &owner,
            req_cancel,
            &owner,
            &[],
            &cancel,
            &cancel,
            &[],
            stage,
        )
    };
    let wrong_stage = SavedStageFixture {
        identity: (view, 99),
    };
    let stage = SavedStageFixture {
        identity: (view, 41),
    };
    assert!(stage_media(&cancel, &wrong_stage).is_err());
    assert!(stage_media(&stopped, &stage).is_err());
    stage_media(&cancel, &stage).unwrap();
    let media_fixture = |old, id| SavedMediaFixture {
        old,
        id,
        events: Mutex::new(Vec::new()),
    };
    let transition = media_fixture(docs_generation, 41);
    let (actual, reply) = SyntheticReplyAuthority::attach(owner.clone(), &cancel);
    let run_transition = |doc: &crate::ipc::NativeSavedDocument,
                          req: &NativeRequestOwner,
                          req_cancel: &CancelToken,
                          fixture: &SavedMediaFixture,
                          on_admit: crate::hosts::RetainAdmitRef<'_>,
                          on_notify: &mut dyn FnMut(
        &crate::ipc::NativeSavedDocument,
        &NativeRequestOwner,
    ) -> Result<(), String>| {
        effects.transition_saved_docs_media(
            doc,
            req,
            req_cancel,
            doc.owner(),
            &[],
            &cancel,
            &cancel,
            &[],
            fixture,
            on_admit,
            on_notify,
        )
    };
    assert!(
        run_transition(
            &document,
            &foreign,
            &cancel,
            &transition,
            &mut |_, c| c(),
            &mut |_, _| Ok(())
        )
        .is_err()
    );
    assert!(
        run_transition(
            &document,
            &actual,
            &CancelToken::default(),
            &transition,
            &mut |_, c| c(),
            &mut |_, _| Ok(()),
        )
        .is_err()
    );
    let (renewed, next_actual) = run_transition(
        &document,
        &actual,
        &cancel,
        &transition,
        &mut |_, commit| commit(),
        &mut |next, next_actual| {
            assert_eq!(
                effects.docs_document_identity(next.owner()),
                Some((view, 42))
            );
            assert_eq!(
                effects.docs_document_identity(next_actual),
                Some((view, 42))
            );
            transition.events.lock().unwrap().push("notified");
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        *transition.events.lock().unwrap(),
        vec!["commit", "notified", "loss"]
    );
    let mut delivered = false;
    reply.deliver(&effects, || delivered = true).unwrap();
    assert!(delivered);
    assert!(
        reply
            .deliver(&effects, || panic!("duplicate reply"))
            .is_err()
    );
    assert!(
        next_actual
            .context
            .request_authority::<SyntheticReplyAuthority>()
            .is_some()
    );
    assert!(
        effects
            .with_native_saved_document_input(
                &document,
                &[],
                &cancel,
                &cancel,
                &[],
                &mut |_| Ok(())
            )
            .is_err()
    );
    effects
        .with_native_saved_document_input(&renewed, &[], &cancel, &cancel, &[], &mut |_| Ok(()))
        .unwrap();
    let second = media_fixture(
        renewed.owner().context.document_lease().unwrap().clone(),
        42,
    );
    assert!(
        run_transition(
            &renewed,
            &next_actual,
            &cancel,
            &second,
            &mut |_, c| c(),
            &mut |_, _| Ok(())
        )
        .is_err()
    );
    let mut after_error = None;
    let second_cancel = CancelToken::default();
    let (second_actual, second_reply) =
        SyntheticReplyAuthority::attach(renewed.owner().clone(), &second_cancel);
    assert!(
        run_transition(
            &renewed,
            &second_actual,
            &second_cancel,
            &second,
            &mut |_, commit| {
                commit()?;
                Err("after commit".into())
            },
            &mut |next, _| {
                second.events.lock().unwrap().push("notified");
                after_error = Some(next.clone());
                Ok(())
            },
        )
        .is_err()
    );
    assert_eq!(
        *second.events.lock().unwrap(),
        vec!["commit", "notified", "loss"]
    );
    let after_error = after_error.unwrap();
    second_cancel.cancel();
    assert!(
        second_reply
            .deliver(&effects, || panic!("cancelled reply delivered"))
            .is_err()
    );
    let (third_actual, _third_reply) =
        SyntheticReplyAuthority::attach(after_error.owner().clone(), &cancel);
    let third = media_fixture(
        after_error
            .owner()
            .context
            .document_lease()
            .unwrap()
            .clone(),
        43,
    );
    let mut after_panic = None;
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = run_transition(
                &after_error,
                &third_actual,
                &cancel,
                &third,
                &mut |_, commit| {
                    commit()?;
                    panic!("after commit")
                },
                &mut |next, _| {
                    third.events.lock().unwrap().push("notified");
                    after_panic = Some(next.clone());
                    Ok(())
                },
            );
        }))
        .is_err()
    );
    assert_eq!(
        *third.events.lock().unwrap(),
        vec!["commit", "notified", "loss"]
    );
    let after_panic = after_panic.unwrap();
    views.replace(view);
    assert!(
        effects
            .with_native_saved_document_input(
                &after_panic,
                &[],
                &cancel,
                &cancel,
                &[],
                count_arg!(calls),
            )
            .is_err()
    );
    assert_eq!(calls, 1);
    drop(fixture.dir);
}

#[cfg(unix)]
struct SavedMediaFixture {
    old: RendererGeneration,
    id: u64,
    events: Mutex<Vec<&'static str>>,
}

#[cfg(unix)]
impl crate::hosts::DocsMediaTransition for SavedMediaFixture {
    fn lease(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn old(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn successor(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn old_identity(&self) -> (ViewId, u64) {
        (ViewId(2), self.id)
    }
    fn successor_identity(&self) -> (ViewId, u64) {
        (ViewId(2), self.id + 1)
    }
    fn synthetic_successor(
        &self,
    ) -> Result<(RendererGeneration, Arc<dyn std::any::Any + Send + Sync>), String> {
        Ok((RendererGeneration::new(), Arc::new(())))
    }
    fn synthetic_transition(
        &self,
        admit: &mut dyn FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
        after_unlock: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut committed = false;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            admit(&mut || {
                committed = true;
                self.events.lock().unwrap().push("commit");
                Ok(())
            })
        }));
        let notified = std::panic::catch_unwind(std::panic::AssertUnwindSafe(after_unlock));
        if committed {
            self.events.lock().unwrap().push("loss");
            self.old.revoke();
        }
        match (result, notified) {
            (Err(panic), _) | (Ok(_), Err(panic)) => std::panic::resume_unwind(panic),
            (Ok(result), Ok(notified)) => result.and(notified),
        }
    }
}

#[cfg(unix)]
struct SavedStageFixture {
    identity: (ViewId, u64),
}

#[cfg(unix)]
impl crate::hosts::DocsMediaStage for SavedStageFixture {
    fn lease(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn old(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn old_identity(&self) -> (ViewId, u64) {
        self.identity
    }
    fn prior(&self) -> Option<&(dyn std::any::Any + Send + Sync)> {
        None
    }
    fn candidate(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
    fn synthetic_stage(
        &self,
        admit: &mut dyn FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
    ) -> Result<(), String> {
        admit(&mut || Ok(()))
    }
}

#[test]
fn generated_cleanup_fixture_retains_dropped_registrations_until_real_completion() {
    struct Mailbox {
        result: Mutex<Option<Result<crate::hosts::GeneratedPathOutcome, String>>>,
        wake: Mutex<Option<crate::hosts::GeneratedPathWake>>,
        acknowledged: std::sync::atomic::AtomicBool,
    }
    impl crate::hosts::GeneratedTerminalAck for Mailbox {
        fn complete(&self) -> Result<(), String> {
            if self
                .acknowledged
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                Err("Already acknowledged".into())
            } else {
                Ok(())
            }
        }
        fn restore(&self, result: Result<crate::hosts::GeneratedPathOutcome, String>) {
            *self.result.lock().unwrap() = Some(result);
        }
    }
    struct Pending {
        calls: std::sync::atomic::AtomicUsize,
        cancelling: std::sync::atomic::AtomicBool,
        mailbox: Arc<Mailbox>,
    }
    impl crate::hosts::GeneratedPathPending for Pending {
        fn observe(
            &self,
            observer: crate::hosts::GeneratedPathObserver,
            wake: crate::hosts::GeneratedPathWake,
        ) -> Result<(), crate::hosts::GeneratedObserveFailure> {
            let mut installed = self.mailbox.wake.lock().unwrap();
            if installed.is_some() {
                return Err(crate::hosts::GeneratedObserveFailure {
                    error: "Observer already installed".into(),
                    observer,
                    wake,
                });
            }
            *installed = Some(wake);
            drop(installed);
            let result = self.mailbox.result.lock().unwrap().take();
            if let Some(result) = result {
                observer(crate::hosts::GeneratedTerminalDelivery::new(
                    result,
                    self.mailbox.clone(),
                ));
            }
            Ok(())
        }
        fn wake_observer(&self) -> Result<(), String> {
            let wake = self
                .mailbox
                .wake
                .lock()
                .unwrap()
                .clone()
                .ok_or("Observer is not installed")?;
            wake();
            Ok(())
        }
        fn take_redelivery(
            &self,
        ) -> Result<Option<crate::hosts::GeneratedTerminalDelivery>, String> {
            Ok(self.mailbox.result.lock().unwrap().take().map(|result| {
                crate::hosts::GeneratedTerminalDelivery::new(result, self.mailbox.clone())
            }))
        }
        fn retry(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>) {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            done(Ok(()));
        }
        fn is_cancelling(&self) -> bool {
            self.cancelling.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn cancel_and_drain(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>) {
            self.cancelling
                .store(true, std::sync::atomic::Ordering::SeqCst);
            self.calls
                .fetch_add(10, std::sync::atomic::Ordering::SeqCst);
            done(Ok(()));
        }
    }
    let registry = SyntheticGeneratedCleanupRegistry::default();
    let pending = Arc::new(Pending {
        calls: std::sync::atomic::AtomicUsize::new(0),
        cancelling: std::sync::atomic::AtomicBool::new(false),
        mailbox: Arc::new(Mailbox {
            result: Mutex::new(Some(Ok(crate::hosts::GeneratedPathOutcome::NotOpened))),
            wake: Mutex::new(None),
            acknowledged: std::sync::atomic::AtomicBool::new(false),
        }),
    });
    registry.reject_next("unavailable".into());
    assert!(registry.register(pending.clone()).is_err());
    assert!(registry.retained().is_empty());
    let dropped = registry.register(pending.clone()).unwrap();
    let completed = registry.register(pending.clone()).unwrap();
    drop(dropped);
    completed.complete();
    let retained = registry.retained();
    assert_eq!(retained.len(), 1);
    retained[0]
        .observe(Box::new(drop), Arc::new(|| {}))
        .unwrap_or_else(|_| panic!("observer rejected"));
    let mut delivery = retained[0]
        .take_redelivery()
        .unwrap()
        .expect("dropped delivery restored");
    assert!(matches!(
        delivery.result(),
        Ok(crate::hosts::GeneratedPathOutcome::NotOpened)
    ));
    delivery.acknowledge().unwrap();
    assert!(retained[0].take_redelivery().unwrap().is_none());
    retained[0].retry(Box::new(|result| assert!(result.is_ok())));
    retained[0].cancel_and_drain(Box::new(|result| assert!(result.is_ok())));
    assert_eq!(pending.calls.load(std::sync::atomic::Ordering::SeqCst), 11);
}

#[test]
fn prepared_docs_publication_is_invisible_until_exact_adoption() {
    let (effects, _, _, _, owner) = model();
    let renderer = owner.context.renderer().unwrap().clone();
    let mut prepared = effects
        .prepare_docs_document(owner.view, &renderer, 73, RendererGeneration::new())
        .unwrap();
    assert_eq!(
        effects.docs_document_identity(&effects.capture_owner(owner.view, &renderer).unwrap()),
        None
    );
    let (_issuer, reservation, browser) =
        crate::ipc::NativeClosureIssuer::new_with_owner(owner.view, renderer.clone());
    let (_wrong_issuer, wrong, wrong_owner) =
        crate::ipc::NativeClosureIssuer::new_with_owner(owner.view, renderer.clone());
    assert!(
        wrong
            .with_initial_owner(&wrong_owner, |transition| prepared
                .validate(transition, &reservation)
                .map(|_| ()))
            .is_err()
    );
    let mut retained = None;
    reservation
        .with_initial_owner(&browser, |transition| {
            retained = Some(prepared.validate(transition, &reservation)?.commit());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        effects.docs_document_identity(&effects.capture_owner(owner.view, &renderer).unwrap()),
        Some((owner.view, 73))
    );
    drop(retained);
    assert_eq!(
        effects.docs_document_identity(&effects.capture_owner(owner.view, &renderer).unwrap()),
        None
    );
}

#[cfg(unix)]
fn committed_receipt_fixture(
    effects: &SyntheticOwnedEffects,
    owner: &NativeRequestOwner,
) -> (TempDir, std::path::PathBuf, file_commit::FileCommitReceipt) {
    let dir = TempDir::new("renderer-commit");
    let path = dir.join("project.xlsx");
    let cancel = CancelToken::default();
    let write = effects
        .begin_owned_direct_write(
            owner,
            owner,
            &[],
            &cancel,
            &cancel,
            &[],
            &path,
            file_commit::prepare_direct(&std::fs::File::open(dir.path()).unwrap(), &path).unwrap(),
        )
        .unwrap();
    let Ok(written) = write.write_owned(b"project bytes".to_vec()) else {
        panic!("fixture write failed");
    };
    match written.finish(effects) {
        crate::ipc::DirectWriteCompletion::Committed { publication, .. } => {
            (dir, path, publication.commit().clone())
        }
        _ => panic!("fixture publication failed"),
    }
}

#[cfg(unix)]
fn leased_owner(owner: &mut NativeRequestOwner) {
    let renderer = owner.context.renderer().unwrap().clone();
    owner.context = owner.context.clone().with_document_lease(renderer);
}

#[cfg(unix)]
#[test]
fn renderer_commit_wraps_a_real_commit_of_the_destination_path() {
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let (_dir, path, receipt) = committed_receipt_fixture(&effects, &owner);
    let cancel = CancelToken::default();
    let publication = SavedPublication::renderer_commit(
        &effects,
        &owner,
        &owner,
        &[],
        &cancel,
        &cancel,
        &[],
        &path,
        receipt,
    )
    .unwrap();
    assert_eq!(publication.path(), path.as_path());
    assert!(matches!(publication, SavedPublication::Renderer(_)));
}

#[cfg(unix)]
#[test]
fn renderer_commit_refuses_a_cancelled_token_and_a_different_destination_path() {
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let (_dir, path, receipt) = committed_receipt_fixture(&effects, &owner);
    let live = CancelToken::default();
    let cancelled = CancelToken::default();
    cancelled.cancel();
    for (cancel, pending, additional) in [
        (&cancelled, &live, Vec::new()),
        (&live, &cancelled, Vec::new()),
        (&live, &live, vec![cancelled.clone()]),
    ] {
        assert!(
            SavedPublication::renderer_commit(
                &effects,
                &owner,
                &owner,
                &[],
                cancel,
                pending,
                &additional,
                &path,
                receipt.clone(),
            )
            .is_err()
        );
    }
    let elsewhere = path.with_file_name("other.xlsx");
    assert!(
        SavedPublication::renderer_commit(
            &effects,
            &owner,
            &owner,
            &[],
            &live,
            &live,
            &[],
            &elsewhere,
            receipt,
        )
        .is_err()
    );
}

#[cfg(unix)]
fn staged_replacement(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
    mode: file_commit::PublicationMode,
) -> (
    file_commit::PrivateDirectory,
    file_commit::OwnedWrittenCommit,
) {
    let parent = std::fs::File::open(dir).unwrap();
    let directory = file_commit::PrivateDirectory::create(&parent).unwrap();
    let pending = directory.create_stage(0o600).unwrap();
    let written = match pending.write_owned(bytes.to_vec()) {
        Ok(written) => written,
        Err((error, _, _)) => panic!("{error}"),
    };
    let written = match written.quarantine() {
        Ok(written) => written,
        Err((error, _)) => panic!("{error}"),
    };
    let commit = match written.prepare(
        &parent,
        &std::ffi::CString::new(name).unwrap(),
        &dir.join(name),
        mode,
    ) {
        Ok(commit) => commit,
        Err((error, _)) => panic!("{error}"),
    };
    (directory, commit)
}

#[cfg(unix)]
fn publish_renderer_stage(
    effects: &SyntheticOwnedEffects,
    owner: &NativeRequestOwner,
    path: &std::path::Path,
    stage: file_commit::OwnedWrittenCommit,
) -> Result<(SavedPublication, file_commit::CommittedWriteSnapshot), crate::ipc::StagedWriteError> {
    let cancel = CancelToken::default();
    effects.publish_owned_staged_write(owner, owner, &[], &cancel, &cancel, &[], path, stage)
}

#[cfg(unix)]
#[test]
fn refused_replacement_is_written_in_place() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let dir = TempDir::new("staged-in-place");
    let path = dir.join("report.xlsx");
    fs::write(&path, b"original").unwrap();
    let (private, stage) = staged_replacement(
        dir.path(),
        "report.xlsx",
        b"replacement",
        file_commit::PublicationMode::Replace,
    );
    // A folder that refuses new names refuses the rename but not a write to the existing file.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = publish_renderer_stage(&effects, &owner, &path, stage);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    match result {
        Ok((publication, snapshot)) => {
            assert_eq!(publication.path(), path.as_path());
            assert_eq!(snapshot.bytes(), b"replacement".as_slice());
        }
        _ => panic!("the in-place write did not save the output"),
    }
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    // The stage is gone, so its private directory is empty.
    private.remove().unwrap();
}

#[cfg(unix)]
#[test]
fn unwritable_destination_parks_the_bytes_in_one_stable_rescue_file() {
    use std::fs;
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let dir = TempDir::new("staged-rescue");
    let path = dir.join("report.xlsx");
    // Neither the rename nor an in-place write can target a directory.
    fs::create_dir(&path).unwrap();
    for bytes in [b"first".as_slice(), b"second".as_slice()] {
        let (private, stage) = staged_replacement(
            dir.path(),
            "report.xlsx",
            bytes,
            file_commit::PublicationMode::Replace,
        );
        match publish_renderer_stage(&effects, &owner, &path, stage) {
            Err(crate::ipc::StagedWriteError::Unsaved {
                error,
                leftover: None,
            }) => assert!(!error.is_empty()),
            _ => panic!("the bytes were not parked in the rescue file"),
        }
        private.remove().unwrap();
        assert_eq!(
            fs::read(dir.join("report.xlsx.unsaved.tmp")).unwrap(),
            bytes
        );
    }
    assert!(path.is_dir());
    let mut names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["report.xlsx", "report.xlsx.unsaved.tmp"]);
}

#[cfg(unix)]
#[test]
fn exclusive_publication_is_never_written_over_an_existing_output() {
    use std::fs;
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let dir = TempDir::new("staged-exclusive");
    let path = dir.join("report.xlsx");
    fs::write(&path, b"original").unwrap();
    let (private, stage) = staged_replacement(
        dir.path(),
        "report.xlsx",
        b"replacement",
        file_commit::PublicationMode::Exclusive,
    );
    match publish_renderer_stage(&effects, &owner, &path, stage) {
        Err(crate::ipc::StagedWriteError::Io { error, stage }) => {
            assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
            let (stage, _) = (*stage).into_parts();
            assert!(stage.remove().is_ok());
        }
        _ => panic!("the exclusive stage was not returned"),
    }
    private.remove().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert!(!dir.join("report.xlsx.unsaved.tmp").exists());
}

#[cfg(unix)]
#[test]
fn landed_save_removes_a_stale_rescue_file() {
    use std::fs;
    let (effects, _, _, _, mut owner) = model();
    leased_owner(&mut owner);
    let dir = TempDir::new("staged-stale-rescue");
    let path = dir.join("report.xlsx");
    fs::write(&path, b"original").unwrap();
    fs::write(dir.join("report.xlsx.unsaved.tmp"), b"stale").unwrap();
    let (private, stage) = staged_replacement(
        dir.path(),
        "report.xlsx",
        b"replacement",
        file_commit::PublicationMode::Replace,
    );
    match publish_renderer_stage(&effects, &owner, &path, stage) {
        Ok(_) => {}
        Err(_) => panic!("the staged output was not published"),
    }
    private.remove().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert!(!dir.join("report.xlsx.unsaved.tmp").exists());
}
