//! Core-thread continuation, worker offload, view lifecycle hooks, and per-view maps
//! shared across `shell-ipc/*` batches.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use shell_contract::ipc::RegisterError;
use shell_contract::runtime::{RendererGeneration, Services};
use shell_contract::{Batch, ViewId};

type Continuation = Box<dyn FnOnce(Box<dyn Any + Send>)>;
type DestroyHooks = HashMap<u64, Weak<dyn Fn(ViewId)>>;
type ReplacementHooks = HashMap<u64, Weak<dyn Fn(ViewId, RendererGeneration)>>;
type TerminalListener =
    Rc<dyn Fn(shell_contract::runtime::NativeViewTerminal) -> Result<(), String>>;

thread_local! {
    static WAITING: RefCell<HashMap<u64, Continuation>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(0) };
    static ON_DESTROYED: RefCell<DestroyHooks> = RefCell::new(HashMap::new());
    static ON_REPLACED: RefCell<ReplacementHooks> = RefCell::new(HashMap::new());
    static TERMINALS: RefCell<Vec<Option<TerminalListener>>> = const { RefCell::new(Vec::new()) };
}

fn next_id() -> u64 {
    NEXT.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    })
}

/// A unique monotonic counter across this process.
pub fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub type ReplayDone = Box<dyn FnOnce(Result<(), String>) + Send>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReplayState {
    Idle,
    Queued,
    Running,
    Finished,
    Cancelled,
}

struct ReplayInner {
    id: u64,
    core: Arc<dyn shell_contract::runtime::Thread>,
    state: std::sync::Mutex<ReplayState>,
}

impl Drop for ReplayInner {
    fn drop(&mut self) {
        let id = self.id;
        self.core.post(Box::new(move || {
            let callback = WAITING.with(|waiting| waiting.borrow_mut().remove(&id));
            drop(callback);
        }));
    }
}

/// A core-owned one-shot continuation whose queued delivery can be retried
/// after the core rejects or drops a posted task.
#[derive(Clone)]
pub struct CoreReplay(Arc<ReplayInner>);

struct ReplayDelivery {
    inner: Arc<ReplayInner>,
    done: Option<ReplayDone>,
    started: bool,
}

impl Drop for ReplayDelivery {
    fn drop(&mut self) {
        if !self.started {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if *state == ReplayState::Queued {
                *state = ReplayState::Idle;
            }
            drop(state);
            if let Some(done) = self.done.take() {
                done(Err("The core continuation was discarded".into()));
            }
        }
    }
}

impl CoreReplay {
    pub fn post(&self, done: ReplayDone) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *state != ReplayState::Idle {
            drop(state);
            done(Err(
                "The core continuation is not available for retry".into()
            ));
            return;
        }
        *state = ReplayState::Queued;
        drop(state);
        let mut delivery = ReplayDelivery {
            inner: self.0.clone(),
            done: Some(done),
            started: false,
        };
        self.0.core.post(Box::new(move || {
            let mut state = delivery
                .inner
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if *state != ReplayState::Queued {
                return;
            }
            *state = ReplayState::Running;
            drop(state);
            delivery.started = true;
            let callback = WAITING.with(|waiting| waiting.borrow_mut().remove(&delivery.inner.id));
            let result = catch_unwind(AssertUnwindSafe(|| match callback {
                Some(callback) => {
                    callback(Box::new(()));
                    Ok(())
                }
                None => Err("The core continuation is unavailable".to_owned()),
            }));
            *delivery
                .inner
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = ReplayState::Finished;
            if let Some(done) = delivery.done.take() {
                done(match &result {
                    Ok(result) => result.clone(),
                    Err(_) => Err("The core continuation panicked".into()),
                });
            }
            if let Err(panic) = result {
                std::panic::resume_unwind(panic);
            }
        }));
    }

    pub fn cancel(&self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if matches!(
            *state,
            ReplayState::Running | ReplayState::Finished | ReplayState::Cancelled
        ) {
            return;
        }
        *state = ReplayState::Cancelled;
        drop(state);
        let id = self.0.id;
        self.0.core.post(Box::new(move || {
            let callback = WAITING.with(|waiting| waiting.borrow_mut().remove(&id));
            drop(callback);
        }));
    }
}

pub fn replay_on_core(services: &Services, then: impl FnOnce() + 'static) -> CoreReplay {
    assert!(
        services.core.is_current(),
        "replay_on_core off the core thread"
    );
    let id = next_id();
    WAITING.with(|waiting| {
        waiting.borrow_mut().insert(id, Box::new(move |_| then()));
    });
    CoreReplay(Arc::new(ReplayInner {
        id,
        core: services.core.clone(),
        state: std::sync::Mutex::new(ReplayState::Idle),
    }))
}

/// A callback any thread may call once: it posts the value to the core thread
/// and runs `then` there with it. Dropping it uncalled drops `then` on the core thread.
pub fn back_on_core<R: Send + 'static>(
    services: &Services,
    then: impl FnOnce(R) + 'static,
) -> Box<dyn FnOnce(R) + Send> {
    debug_assert!(
        services.core.is_current(),
        "back_on_core off the core thread"
    );
    let id = next_id();
    WAITING.with(|waiting| {
        waiting.borrow_mut().insert(
            id,
            Box::new(move |result: Box<dyn Any + Send>| {
                then(*result.downcast::<R>().expect("an answer of its own type"))
            }),
        )
    });
    let mut back = Back {
        id,
        core: Some(services.core.clone()),
    };
    Box::new(move |value: R| back.send(Some(Box::new(value))))
}

struct Back {
    id: u64,
    core: Option<Arc<dyn shell_contract::runtime::Thread>>,
}

impl Back {
    fn send(&mut self, value: Option<Box<dyn Any + Send>>) {
        let Some(core) = self.core.take() else {
            return;
        };
        let id = self.id;
        core.post(Box::new(move || {
            let then = WAITING.with(|waiting| waiting.borrow_mut().remove(&id));
            match (then, value) {
                (Some(then), Some(value)) => then(value),
                (then, _) => drop(then),
            }
        }));
    }
}

impl Drop for Back {
    fn drop(&mut self) {
        self.send(None)
    }
}

/// Runs `work` on a worker thread, then `then` on the core thread with its result.
pub fn on_worker<R: Send + 'static>(
    services: &Services,
    work: impl FnOnce() -> R + Send + 'static,
    then: impl FnOnce(R) + 'static,
) {
    let back = back_on_core(services, then);
    services.workers.spawn(Box::new(move || {
        if let Ok(result) = catch_unwind(AssertUnwindSafe(work)) {
            back(result)
        }
    }));
}

/// Runs `f` on the core thread after a view is destroyed, while the returned guard lives.
pub fn on_view_destroyed(services: &Services, f: impl Fn(ViewId) + 'static) -> Rc<dyn Fn(ViewId)> {
    let hook: Rc<dyn Fn(ViewId)> = Rc::new(f);
    let id = next_id();
    ON_DESTROYED.with(|hooks| hooks.borrow_mut().insert(id, Rc::downgrade(&hook)));
    services.views.on_destroyed(Box::new(move |view| {
        let hook = ON_DESTROYED.with(|hooks| {
            let mut hooks = hooks.borrow_mut();
            let hook = hooks.get(&id).and_then(Weak::upgrade);
            if hook.is_none() {
                hooks.remove(&id);
            }
            hook
        });
        if let Some(hook) = hook {
            hook(view)
        }
    }));
    hook
}

/// Runs `f` on the core thread when a view's renderer generation is replaced, while the guard lives.
pub fn on_renderer_replaced(
    services: &Services,
    f: impl Fn(ViewId, RendererGeneration) + 'static,
) -> Rc<dyn Fn(ViewId, RendererGeneration)> {
    let hook: Rc<dyn Fn(ViewId, RendererGeneration)> = Rc::new(f);
    let id = next_id();
    ON_REPLACED.with(|hooks| hooks.borrow_mut().insert(id, Rc::downgrade(&hook)));
    services
        .views
        .on_renderer_replaced(Box::new(move |view, generation| {
            let hook = ON_REPLACED.with(|hooks| {
                let mut hooks = hooks.borrow_mut();
                let hook = hooks.get(&id).and_then(Weak::upgrade);
                if hook.is_none() {
                    hooks.remove(&id);
                }
                hook
            });
            if let Some(hook) = hook {
                hook(view, generation);
            }
        }));
    hook
}

/// Guard for a core-thread native view terminal subscription.
pub struct NativeTerminalRegistration {
    slot: usize,
    _subscription: shell_contract::runtime::NativeViewRetirementSubscription,
}

impl Drop for NativeTerminalRegistration {
    fn drop(&mut self) {
        TERMINALS.with(|listeners| {
            if let Some(slot) = listeners.borrow_mut().get_mut(self.slot) {
                *slot = None;
            }
        });
    }
}

/// Subscribe to native view terminal events on the core thread.
pub fn on_native_view_terminal(
    services: &Services,
    batch: Batch,
    listener: impl Fn(shell_contract::runtime::NativeViewTerminal) -> Result<(), String> + 'static,
) -> Result<NativeTerminalRegistration, RegisterError> {
    let host = services
        .hosts
        .need::<shell_contract::runtime::NativeViewRetirementsHost>(batch)?;
    let slot = TERMINALS.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        listeners.push(Some(Rc::new(listener)));
        listeners.len() - 1
    });
    let subscription = host.on_native_terminal(Box::new(move |event| {
        let listener = TERMINALS
            .with(|listeners| listeners.borrow().get(slot).and_then(|entry| entry.clone()));
        if let Some(listener) = listener {
            listener(event)
        } else {
            Ok(())
        }
    }));
    Ok(NativeTerminalRegistration {
        slot,
        _subscription: subscription,
    })
}

/// Per-view state map cleared automatically when a view is destroyed.
pub struct ViewMap<T> {
    map: Rc<RefCell<HashMap<ViewId, T>>>,
    _hook: Rc<dyn Fn(ViewId)>,
}

impl<T> Clone for ViewMap<T> {
    fn clone(&self) -> Self {
        ViewMap {
            map: Rc::clone(&self.map),
            _hook: Rc::clone(&self._hook),
        }
    }
}

impl<T: 'static> ViewMap<T> {
    pub fn new(services: &Services) -> Self {
        let map: Rc<RefCell<HashMap<ViewId, T>>> = Rc::default();
        let weak = Rc::downgrade(&map);
        let hook = on_view_destroyed(services, move |view| {
            if let Some(map) = weak.upgrade() {
                let gone = map.borrow_mut().remove(&view);
                drop(gone);
            }
        });
        ViewMap { map, _hook: hook }
    }
}

impl<T> ViewMap<T> {
    pub fn reserve(&self, additional: usize) {
        self.map.borrow_mut().reserve(additional);
    }

    pub fn insert(&self, view: ViewId, value: T) -> Option<T> {
        self.map.borrow_mut().insert(view, value)
    }

    pub fn remove(&self, view: ViewId) -> Option<T> {
        self.map.borrow_mut().remove(&view)
    }

    pub fn contains(&self, view: ViewId) -> bool {
        self.map.borrow().contains_key(&view)
    }

    pub fn get(&self, view: ViewId) -> Option<T>
    where
        T: Clone,
    {
        self.map.borrow().get(&view).cloned()
    }

    pub fn with<R>(&self, view: ViewId, f: impl FnOnce(Option<&mut T>) -> R) -> R {
        f(self.map.borrow_mut().get_mut(&view))
    }
}
