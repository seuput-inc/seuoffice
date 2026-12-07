//! Exercises the real completion helper against the existing synthetic owner
//! gates. These tests are not native ingress or modal-loop execution evidence.
use super::*;
use crate::testkit::{Probe, sender};
use shell_contract::Surface;
use shell_contract::editors::OwnedPdfGrantAuthority;
use shell_contract::hosts::{
    CommittedGeneratedPath, GeneratedObserveFailure, GeneratedPathObserver, GeneratedPathOutcome,
    GeneratedPathPending, GeneratedPathWake, GeneratedStartFailure, GeneratedTerminalAck,
    GeneratedTerminalDelivery, OwnedEffectsHost, PreparedGeneratedPath,
};
use shell_contract::ipc::{
    NativeInvocationIssuer, NativeRequestOwner, NativeSaveDestination, NativeSaveSelection,
};
use shell_contract::runtime::{CancelToken, RendererGeneration, Thread};
use shell_ipc_common::testkit::InlineThread;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

type Replies = Arc<Mutex<Vec<Reply>>>;
type Completions = Arc<Mutex<Vec<Result<(), String>>>>;
type OutcomeSlot = Arc<Mutex<Option<Result<GeneratedPathOutcome, String>>>>;

fn success() -> Reply {
    Ok(IpcValue::Object(vec![("ok".into(), IpcValue::Bool(true))]))
}

struct HwpFixture {
    probe: Probe,
    state: MStateRef,
    effects: OwnedEffectsHost,
    renderer: RendererGeneration,
    owner: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    replies: Replies,
    completions: Completions,
}

impl HwpFixture {
    fn new(views: Vec<shell_contract::ipc::Sender>) -> Self {
        let probe = Probe::new(json!({}), views);
        let state = probe.services.hosts.get::<MStateRef>().unwrap().clone();
        let effects = probe
            .services
            .hosts
            .get::<OwnedEffectsHost>()
            .unwrap()
            .clone();
        let renderer = probe.services.views.renderer_generation(ViewId(1)).unwrap();
        let owner = effects.capture_owner(ViewId(1), &renderer).unwrap();
        Self {
            probe,
            state,
            effects,
            renderer,
            owner,
            cancel: CancelToken::default(),
            pending: CancelToken::default(),
            replies: Arc::default(),
            completions: Arc::default(),
        }
    }

    fn single() -> Self {
        Self::new(vec![sender(1, Surface::Hwp)])
    }

    fn with_pdf_target() -> Self {
        Self::new(vec![sender(1, Surface::Hwp), sender(2, Surface::Pdf)])
    }

    fn capture(&self, view: ViewId) -> NativeRequestOwner {
        let generation = self.probe.services.views.renderer_generation(view).unwrap();
        self.effects.capture_owner(view, &generation).unwrap()
    }

    fn grant(&self) -> OwnedHwpCompletion {
        let completed = self.completions.clone();
        OwnedHwpCompletion {
            authority: OwnedPdfGrantAuthority::Renderer(self.owner.clone()),
            destination: self.owner.clone(),
            cancel: self.cancel.clone(),
            pending: self.pending.clone(),
            additional: Vec::new(),
            effects: self.effects.clone(),
            accepted_losses: Arc::default(),
            complete: Box::new(move |result| completed.lock().unwrap().push(result)),
        }
    }

    fn responder(&self) -> Responder {
        let replied = self.replies.clone();
        Responder::new(move |answer| replied.lock().unwrap().push(answer))
    }

    fn start_print(&self) {
        assert!(self.state.begin_print(true, ViewId(1)));
    }

    fn loaded_receipt(&self) -> (CommittedGeneratedPath, RendererGeneration) {
        let target = self.capture(ViewId(2));
        let target_epoch = target.context.renderer().unwrap().clone();
        let receipt = CommittedGeneratedPath::from_loaded_target(
            self.owner.clone(),
            target,
            self.owner.clone(),
            self.cancel.clone(),
            self.pending.clone(),
            self.effects.clone(),
        )
        .unwrap();
        (receipt, target_epoch)
    }

    fn handle_publication(&self, outcome: Result<FixtureOutcome, String>, core: Arc<dyn Thread>) {
        self.start_print();
        handle_hwp_publication(
            &self.state,
            ViewId(1),
            self.grant(),
            self.responder(),
            success(),
            outcome,
            core,
        );
    }
}

fn inline_core() -> Arc<dyn Thread> {
    Arc::new(InlineThread::current())
}

struct DroppedCore;
impl Thread for DroppedCore {
    fn post(&self, _job: Box<dyn FnOnce() + Send>) {}
    fn is_current(&self) -> bool {
        false
    }
}

struct PendingReceipt {
    reject: AtomicBool,
    observer: Mutex<Option<GeneratedPathObserver>>,
    wake: Mutex<Option<GeneratedPathWake>>,
    restored: OutcomeSlot,
    cancelling: AtomicBool,
}

impl PendingReceipt {
    fn new(reject: bool) -> Arc<Self> {
        Arc::new(Self {
            reject: AtomicBool::new(reject),
            observer: Mutex::new(None),
            wake: Mutex::new(None),
            restored: Arc::default(),
            cancelling: AtomicBool::new(false),
        })
    }

    fn deliver_ack(
        &self,
        result: Result<GeneratedPathOutcome, String>,
        ack: Arc<dyn GeneratedTerminalAck>,
    ) {
        let observer = self
            .observer
            .lock()
            .unwrap()
            .take()
            .expect("the receipt is observed");
        observer(GeneratedTerminalDelivery::new(result, ack));
    }
}

impl GeneratedPathPending for PendingReceipt {
    fn observe(
        &self,
        observer: GeneratedPathObserver,
        wake: GeneratedPathWake,
    ) -> Result<(), GeneratedObserveFailure> {
        if self.reject.load(Ordering::Acquire) {
            Err(GeneratedObserveFailure {
                error: "observer rejected".into(),
                observer,
                wake,
            })
        } else {
            *self.observer.lock().unwrap() = Some(observer);
            *self.wake.lock().unwrap() = Some(wake);
            Ok(())
        }
    }

    fn wake_observer(&self) -> Result<(), String> {
        let wake = self
            .wake
            .lock()
            .unwrap()
            .clone()
            .ok_or("observer unavailable")?;
        wake();
        Ok(())
    }

    fn take_redelivery(&self) -> Result<Option<GeneratedTerminalDelivery>, String> {
        let result = self.restored.lock().unwrap().take();
        Ok(result.map(|result| {
            GeneratedTerminalDelivery::new(result, PendingAck::new(false, self.restored.clone()))
        }))
    }

    fn is_cancelling(&self) -> bool {
        self.cancelling.load(Ordering::Acquire)
    }

    fn retry(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>) {
        done(Err("not requested".into()));
    }

    fn cancel_and_drain(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>) {
        self.cancelling.store(true, Ordering::Release);
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake();
        }
        done(Err("the synthetic task has not settled".into()));
    }
}

struct FixturePrepared {
    task: Arc<dyn GeneratedPathPending>,
    started: Arc<AtomicBool>,
}

impl PreparedGeneratedPath for FixturePrepared {
    fn task(&self) -> Arc<dyn GeneratedPathPending> {
        self.task.clone()
    }
    fn start(self: Box<Self>) -> Result<(), GeneratedStartFailure> {
        self.started.store(true, Ordering::Release);
        Ok(())
    }
}

struct RetryPrepared {
    task: Arc<dyn GeneratedPathPending>,
    attempts: Arc<AtomicUsize>,
}

impl PreparedGeneratedPath for RetryPrepared {
    fn task(&self) -> Arc<dyn GeneratedPathPending> {
        self.task.clone()
    }
    fn start(self: Box<Self>) -> Result<(), GeneratedStartFailure> {
        if self.attempts.fetch_add(1, Ordering::AcqRel) == 0 {
            Err(GeneratedStartFailure {
                error: "temporary start failure".into(),
                prepared: self,
            })
        } else {
            Ok(())
        }
    }
}

enum FixtureOutcome {
    Pending(Arc<dyn GeneratedPathPending>),
    Terminal(GeneratedTerminalDelivery),
}

fn handle_hwp_publication(
    state: &MStateRef,
    view: ViewId,
    grant: OwnedHwpCompletion,
    reply: Responder,
    answer: Reply,
    outcome: Result<FixtureOutcome, String>,
    core: Arc<dyn Thread>,
) {
    let (_, done) = prepare_hwp_publication(state, view, grant, reply, answer, core);
    match outcome {
        Ok(FixtureOutcome::Pending(task)) => done(Ok(Box::new(FixturePrepared {
            task,
            started: Arc::new(AtomicBool::new(false)),
        }))),
        Ok(FixtureOutcome::Terminal(delivery)) => {
            let task = PendingReceipt::new(false);
            done(Ok(Box::new(FixturePrepared {
                task: task.clone(),
                started: Arc::new(AtomicBool::new(false)),
            })));
            task.observer.lock().unwrap().take().unwrap()(delivery);
        }
        Err(error) => done(Err(error)),
    }
}

struct PendingAck {
    calls: AtomicUsize,
    fail_once: AtomicBool,
    restored: OutcomeSlot,
}

impl PendingAck {
    fn new(fail_once: bool, restored: OutcomeSlot) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            fail_once: AtomicBool::new(fail_once),
            restored,
        })
    }
}

impl GeneratedTerminalAck for PendingAck {
    fn complete(&self) -> Result<(), String> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        if self.fail_once.swap(false, Ordering::AcqRel) {
            Err("ack temporarily failed".into())
        } else {
            Ok(())
        }
    }
    fn restore(&self, result: Result<GeneratedPathOutcome, String>) {
        *self.restored.lock().unwrap() = Some(result);
    }
}

struct LoggedAck {
    name: &'static str,
    log: Arc<Mutex<Vec<&'static str>>>,
}

impl GeneratedTerminalAck for LoggedAck {
    fn complete(&self) -> Result<(), String> {
        self.log.lock().unwrap().push(self.name);
        Ok(())
    }
    fn restore(&self, _result: Result<GeneratedPathOutcome, String>) {
        self.log.lock().unwrap().push("restored");
    }
}

fn deliver_logged(
    receipt: &PendingReceipt,
    name: &'static str,
    log: &Arc<Mutex<Vec<&'static str>>>,
    result: Result<GeneratedPathOutcome, String>,
) {
    receipt.deliver_ack(
        result,
        Arc::new(LoggedAck {
            name,
            log: log.clone(),
        }),
    );
}

#[test]
fn owned_reply_can_reenter_the_same_owner_gates_after_terminal_state_commits() {
    let f = HwpFixture::single();
    let reentered = Arc::new(AtomicBool::new(false));
    let (join_tx, join_rx) = mpsc::channel::<std::thread::JoinHandle<()>>();
    let (reply_state, reply_effects, reply_owner, reply_cancel, reply_pending) = (
        f.state.clone(),
        f.effects.clone(),
        f.owner.clone(),
        f.cancel.clone(),
        f.pending.clone(),
    );
    let replied = f.replies.clone();
    let entered = reentered.clone();
    let reply = Responder::new(move |answer| {
        assert!(
            reply_state.begin_print(true, ViewId(1)),
            "the old busy marker must already be terminal"
        );
        reply_state.end_print(true, ViewId(1));
        let (notify, observed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = reply_effects.with_owned_effect(
                &reply_owner,
                &reply_owner,
                &reply_cancel,
                &reply_pending,
                &mut || Ok(()),
            );
            let _ = notify.send(result);
        });
        // A regression which replies under the gate times out here, then returns
        // so the worker can unwind cleanly. It cannot hang the test process.
        entered.store(
            observed
                .recv_timeout(Duration::from_secs(5))
                .is_ok_and(|result| result.is_ok()),
            Ordering::Release,
        );
        join_tx.send(worker).unwrap();
        replied.lock().unwrap().push(answer);
    });
    f.start_print();
    finish_owned_hwp_print(&f.state, ViewId(1), f.grant(), reply, success(), None);
    join_rx.recv().unwrap().join().unwrap();
    assert!(
        reentered.load(Ordering::Acquire),
        "Responder must run after all ownership gates release"
    );
    let replies = f.replies.lock().unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        field(replies[0].as_ref().unwrap(), "ok"),
        &IpcValue::Bool(true)
    );
    assert_eq!(&*f.completions.lock().unwrap(), &[Ok(())]);
}

#[test]
fn rejected_owned_completion_releases_only_busy_state_and_replies_once() {
    let f = HwpFixture::single();
    let (reply_state, replied) = (f.state.clone(), f.replies.clone());
    let reply = Responder::new(move |answer| {
        assert!(
            reply_state.begin_print(true, ViewId(1)),
            "revocation must not leave the old busy marker stuck"
        );
        reply_state.end_print(true, ViewId(1));
        replied.lock().unwrap().push(answer);
    });
    f.start_print();
    f.renderer.revoke();
    finish_owned_hwp_print(&f.state, ViewId(1), f.grant(), reply, success(), None);
    let replies = f.replies.lock().unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        field(replies[0].as_ref().unwrap(), "ok"),
        &IpcValue::Bool(false)
    );
    let completions = f.completions.lock().unwrap();
    assert_eq!(completions.len(), 1);
    assert!(completions[0].is_err());
}

#[test]
fn loaded_target_receipt_commits_terminal_state_before_callback() {
    let f = HwpFixture::with_pdf_target();
    let (receipt, _) = f.loaded_receipt();
    let (callback_state, replied) = (f.state.clone(), f.replies.clone());
    let reply = Responder::new(move |answer| {
        assert!(callback_state.begin_print(true, ViewId(1)));
        callback_state.end_print(true, ViewId(1));
        replied.lock().unwrap().push(answer);
    });
    f.start_print();
    finish_owned_hwp_print(
        &f.state,
        ViewId(1),
        f.grant(),
        reply,
        success(),
        Some(HwpPublicationTerminal::Opened(&receipt)),
    );
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(&*f.completions.lock().unwrap(), &[Ok(())]);
}

#[test]
fn target_revocation_after_receipt_never_reports_success() {
    let f = HwpFixture::with_pdf_target();
    let (receipt, target_epoch) = f.loaded_receipt();
    f.start_print();
    target_epoch.revoke();
    finish_owned_hwp_print(
        &f.state,
        ViewId(1),
        f.grant(),
        f.responder(),
        success(),
        Some(HwpPublicationTerminal::Opened(&receipt)),
    );
    assert_eq!(
        field(f.replies.lock().unwrap()[0].as_ref().unwrap(), "ok"),
        &IpcValue::Bool(false)
    );
    assert!(f.completions.lock().unwrap()[0].is_err());
    assert!(f.state.begin_print(true, ViewId(1)));
    f.state.end_print(true, ViewId(1));
}

#[test]
fn native_pdf_grant_keeps_callback_cancellation_and_document_lease() {
    // Synthetic ownership only; this does not authenticate a CEF renderer.
    for revoke_document in [false, true] {
        let mut f = HwpFixture::single();
        let document = RendererGeneration::new();
        f.owner.context = f.owner.context.with_document_lease(document.clone());
        let binding = NativeInvocationIssuer::new(CancelToken::default())
            .issue_existing_document_save(
                Surface::Hwp,
                ViewId(1),
                NativeSaveSelection::ExactPath("output.pdf".into()),
                f.owner.clone(),
                CancelToken::default(),
            )
            .unwrap();
        let authority = OwnedPdfGrantAuthority::ExistingDocument {
            selection: NativeSaveDestination::from_exact_selection(binding).unwrap(),
            participants: Vec::new(),
        };
        let callback = CancelToken::default();
        let mut calls = 0;
        let run = |calls: &mut usize| {
            pdf_grant_effect(
                &authority,
                &f.owner,
                &f.effects,
                &f.cancel,
                &f.pending,
                std::slice::from_ref(&callback),
                &mut || {
                    *calls += 1;
                    Ok(())
                },
            )
        };
        run(&mut calls).unwrap();
        if revoke_document {
            document.revoke();
        } else {
            callback.cancel();
        }
        assert!(run(&mut calls).is_err());
        assert_eq!(calls, 1);
    }
}

#[test]
fn renderer_pdf_grant_rejects_a_cancelled_callback_owner() {
    let f = HwpFixture::single();
    let authority = OwnedPdfGrantAuthority::Renderer(f.owner.clone());
    let callback = CancelToken::default();
    let mut calls = 0;
    let run = |calls: &mut usize| {
        pdf_grant_effect(
            &authority,
            &f.owner,
            &f.effects,
            &f.cancel,
            &f.pending,
            std::slice::from_ref(&callback),
            &mut || {
                *calls += 1;
                Ok(())
            },
        )
    };
    run(&mut calls).unwrap();
    callback.cancel();
    assert!(run(&mut calls).is_err());
    assert_eq!(calls, 1);
}

#[test]
fn cleanup_pending_retains_completion_until_actual_terminal_callback() {
    let f = HwpFixture::single();
    let receipt = PendingReceipt::new(false);
    let erased: Arc<dyn GeneratedPathPending> = receipt.clone();
    f.handle_publication(
        Ok(FixtureOutcome::Pending(erased.clone())),
        Arc::new(DroppedCore),
    );
    assert!(f.replies.lock().unwrap().is_empty());
    assert!(f.completions.lock().unwrap().is_empty());
    assert!(!f.state.begin_print(true, ViewId(1)));
    let ack = PendingAck::new(true, receipt.restored.clone());
    receipt.deliver_ack(Err("cancelled after cleanup".into()), ack.clone());
    assert!(f.replies.lock().unwrap().is_empty());
    assert!(f.completions.lock().unwrap().is_empty());
    assert_eq!(ack.calls.load(Ordering::Acquire), 0);
    f.state
        .wake_hwp_publication(ViewId(1), &erased, inline_core());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert!(f.completions.lock().unwrap()[0].is_err());
    assert_eq!(ack.calls.load(Ordering::Acquire), 1);
    f.state
        .wake_hwp_publication(ViewId(1), &erased, inline_core());
    assert_eq!(ack.calls.load(Ordering::Acquire), 2);
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert!(f.state.begin_print(true, ViewId(1)));
    f.state.end_print(true, ViewId(1));
}

#[test]
fn failed_observer_registration_keeps_receipt_and_original_completion() {
    let f = HwpFixture::single();
    let concrete = PendingReceipt::new(true);
    let receipt: Arc<dyn GeneratedPathPending> = concrete.clone();
    f.handle_publication(Ok(FixtureOutcome::Pending(receipt)), inline_core());
    assert!(f.replies.lock().unwrap().is_empty());
    assert!(f.completions.lock().unwrap().is_empty());
    assert!(!f.state.begin_print(true, ViewId(1)));
    concrete.reject.store(false, Ordering::Release);
    f.state.wake_hwp_publications(inline_core());
    let ack = PendingAck::new(false, concrete.restored.clone());
    concrete.deliver_ack(Err("cancelled after cleanup".into()), ack.clone());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert!(f.completions.lock().unwrap()[0].is_err());
    assert_eq!(ack.calls.load(Ordering::Acquire), 1);
}

#[test]
fn immediate_terminal_delivery_survives_a_dropped_core_wake_and_ack_retry() {
    let f = HwpFixture::single();
    let ack = PendingAck::new(true, Arc::default());
    f.handle_publication(
        Ok(FixtureOutcome::Terminal(GeneratedTerminalDelivery::new(
            Err("open failed".into()),
            ack.clone(),
        ))),
        Arc::new(DroppedCore),
    );
    assert!(f.replies.lock().unwrap().is_empty());
    assert_eq!(ack.calls.load(Ordering::Acquire), 0);
    f.state.wake_hwp_publications(inline_core());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert_eq!(ack.calls.load(Ordering::Acquire), 1);
    f.state.wake_hwp_publications(inline_core());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert_eq!(ack.calls.load(Ordering::Acquire), 2);
}

#[test]
fn early_supervisor_wake_keeps_the_original_responder_until_dispatch_completes() {
    let f = HwpFixture::single();
    f.start_print();
    let (wake, done) = prepare_hwp_publication(
        &f.state,
        ViewId(1),
        f.grant(),
        f.responder(),
        success(),
        inline_core(),
    );
    wake();
    assert!(f.replies.lock().unwrap().is_empty());
    let ack = PendingAck::new(false, Arc::default());
    let task = PendingReceipt::new(false);
    done(Ok(Box::new(FixturePrepared {
        task: task.clone(),
        started: Arc::new(AtomicBool::new(false)),
    })));
    task.deliver_ack(Err("cancelled".into()), ack.clone());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert_eq!(ack.calls.load(Ordering::Acquire), 1);
}

#[test]
fn restored_terminal_lease_is_recovered_from_the_original_pending_task() {
    let f = HwpFixture::single();
    let task = PendingReceipt::new(false);
    let erased: Arc<dyn GeneratedPathPending> = task.clone();
    f.handle_publication(Ok(FixtureOutcome::Pending(erased.clone())), inline_core());
    let ack = PendingAck::new(false, task.restored.clone());
    drop(GeneratedTerminalDelivery::new(Err("cancelled".into()), ack));
    f.state
        .wake_hwp_publication(ViewId(1), &erased, inline_core());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert!(f.completions.lock().unwrap()[0].is_err());
    assert!(task.restored.lock().unwrap().is_none());
}

#[test]
fn failed_prepared_start_retains_same_task_until_wake_retries_it() {
    let f = HwpFixture::single();
    let task = PendingReceipt::new(false);
    let attempts = Arc::new(AtomicUsize::new(0));
    f.start_print();
    let (wake, done) = prepare_hwp_publication(
        &f.state,
        ViewId(1),
        f.grant(),
        f.responder(),
        success(),
        inline_core(),
    );
    done(Ok(Box::new(RetryPrepared {
        task: task.clone(),
        attempts: attempts.clone(),
    })));
    assert_eq!(attempts.load(Ordering::Acquire), 1);
    assert!(f.replies.lock().unwrap().is_empty());
    wake();
    assert_eq!(attempts.load(Ordering::Acquire), 2);
    let ack = PendingAck::new(false, task.restored.clone());
    task.deliver_ack(Err("cancelled".into()), ack.clone());
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert_eq!(ack.calls.load(Ordering::Acquire), 1);
}

#[test]
fn delivered_cleanup_pending_keeps_the_reply_open_until_the_nested_terminal() {
    let f = HwpFixture::single();
    let outer = PendingReceipt::new(false);
    f.handle_publication(Ok(FixtureOutcome::Pending(outer.clone())), inline_core());
    let nested = PendingReceipt::new(false);
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    deliver_logged(
        &outer,
        "outer",
        &log,
        Ok(GeneratedPathOutcome::CleanupPending(nested.clone())),
    );
    assert!(f.replies.lock().unwrap().is_empty());
    assert!(f.completions.lock().unwrap().is_empty());
    assert!(log.lock().unwrap().is_empty());
    assert!(!f.state.begin_print(true, ViewId(1)));
    deliver_logged(&nested, "nested", &log, Err("cleanup finished".into()));
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert!(f.completions.lock().unwrap()[0].is_err());
    assert_eq!(*log.lock().unwrap(), ["nested", "outer"]);
    assert!(f.state.begin_print(true, ViewId(1)));
    f.state.end_print(true, ViewId(1));
}

#[test]
fn failed_observer_on_a_pending_cleanup_is_retried_on_the_same_receipt() {
    let f = HwpFixture::single();
    let outer = PendingReceipt::new(false);
    f.handle_publication(Ok(FixtureOutcome::Pending(outer.clone())), inline_core());
    let nested = PendingReceipt::new(true);
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    deliver_logged(
        &outer,
        "outer",
        &log,
        Ok(GeneratedPathOutcome::CleanupPending(nested.clone())),
    );
    assert!(nested.observer.lock().unwrap().is_none());
    assert!(f.replies.lock().unwrap().is_empty());
    nested.reject.store(false, Ordering::Release);
    f.state.wake_hwp_publications(inline_core());
    assert!(f.replies.lock().unwrap().is_empty());
    assert!(log.lock().unwrap().is_empty());
    deliver_logged(&nested, "nested", &log, Err("cleanup finished".into()));
    assert_eq!(f.replies.lock().unwrap().len(), 1);
    assert_eq!(f.completions.lock().unwrap().len(), 1);
    assert_eq!(*log.lock().unwrap(), ["nested", "outer"]);
}
