use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use main_core::packages::electron_utils::generate_handoff::{
    ConvertedEventReceipt, GenerateConvertKind, GenerateConvertTarget, GenerateHandoff,
    GenerateHandoffTarget, GenerateQueueReceipt, GenerateRunStarted, HandoffStore,
};
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::{CallContext, NativeRequestOwner};
use shell_contract::runtime::{CancelToken, RendererGeneration};
use shell_contract::{Provided, ViewId};

#[derive(Clone)]
struct Ownership {
    identity: Rc<Cell<bool>>,
    created: RendererGeneration,
    effects: OwnedEffectsHost,
    // This proof records the issuer; accepted payloads never reuse its live authority.
    _source_provenance: NativeRequestOwner,
}

#[derive(Default)]
pub(super) struct Owners(HashMap<ViewId, Ownership>);

pub(super) fn owners(provided: &Provided) -> Rc<RefCell<Owners>> {
    if let Some(owners) = provided.all::<RefCell<Owners>>().into_iter().next() {
        return owners;
    }
    let owners = Rc::new(RefCell::new(Owners::default()));
    provided.add::<RefCell<Owners>>(owners.clone());
    owners
}

struct HandoffRollbackCore {
    view: ViewId,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    browser: Option<shell_contract::ipc::NativeBrowserOwner>,
    identity: Rc<Cell<bool>>,
    owners: Rc<RefCell<Owners>>,
    store: Rc<RefCell<HandoffStore>>,
    displaced: RefCell<Option<Ownership>>,
    done: Cell<bool>,
    closed: Cell<bool>,
}

impl HandoffRollbackCore {
    fn is_current(&self, owners: &Owners) -> bool {
        owners
            .0
            .get(&self.view)
            .is_some_and(|owner| Rc::ptr_eq(&owner.identity, &self.identity))
    }

    fn rollback_with(
        &self,
        label: &str,
        undo: impl FnOnce(&mut HandoffStore) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.created.is_active() && !self.closed.get() {
            return Err(format!("The {label} handoff lacks an exact close proof"));
        }
        let mut owners = self.owners.borrow_mut();
        if !self.is_current(&owners) {
            return Err(format!(
                "The {label} handoff ownership was replaced before rollback"
            ));
        }
        undo(&mut self.store.borrow_mut())?;
        owners.0.remove(&self.view);
        if let Some(previous) = self
            .displaced
            .borrow_mut()
            .take()
            .filter(|owner| owner.identity.get())
        {
            owners.0.insert(self.view, previous);
        }
        self.done.set(true);
        Ok(())
    }

    fn retire_closed(
        &self,
        label: &str,
        proof: &shell_contract::ipc::NativeClosureReceipt,
    ) -> Result<(), String> {
        if !proof.matches(&self.reservation, self.view, &self.created) {
            return Err(format!("The {label} handoff close proof does not match"));
        }
        self.closed.set(true);
        Ok(())
    }

    fn retire_superseded_with(
        &self,
        label: &str,
        proof: &shell_contract::ipc::NativeBrowserSuperseded,
        on_store: impl FnOnce(&mut HandoffStore),
    ) -> Result<(), String> {
        if !self
            .browser
            .as_ref()
            .is_some_and(|browser| proof.matches(&self.reservation, browser))
        {
            return Err(format!(
                "The {label} handoff supersession proof does not match"
            ));
        }
        let mut owners = self.owners.borrow_mut();
        on_store(&mut self.store.borrow_mut());
        if self.is_current(&owners) {
            owners.0.remove(&self.view);
        }
        self.identity.set(false);
        self.displaced.borrow_mut().take();
        self.done.set(true);
        Ok(())
    }

    fn retire_adopted_with(
        &self,
        label: &str,
        proof: &shell_contract::ipc::NativeClosureReceipt,
        consumed: bool,
        skip_when_done: bool,
        on_store: impl FnOnce(&mut HandoffStore) -> Result<(), String>,
    ) -> Result<(), String> {
        if !proof.matches(&self.reservation, self.view, &self.created)
            || proof.outcome() != shell_contract::ipc::NativeClosureOutcome::Closed
        {
            return Err(format!("The adopted {label} close proof does not match"));
        }
        if skip_when_done && self.done.get() {
            return Ok(());
        }
        let mut owners = self.owners.borrow_mut();
        let current = self.is_current(&owners);
        if !current && !consumed {
            return Err(format!("The adopted {label} ownership was replaced"));
        }
        on_store(&mut self.store.borrow_mut())?;
        if current {
            owners.0.remove(&self.view);
        }
        self.done.set(true);
        Ok(())
    }
}

struct PreparedCore {
    view: ViewId,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    browser: shell_contract::ipc::NativeBrowserOwner,
    source: NativeRequestOwner,
    effects: OwnedEffectsHost,
    identity: Rc<Cell<bool>>,
    owners: Rc<RefCell<Owners>>,
    store: Rc<RefCell<HandoffStore>>,
}

impl PreparedCore {
    fn commit_with<P, T>(
        self,
        label: &str,
        transition: &shell_contract::ipc::NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
        payload: P,
        can_commit: impl FnOnce(&HandoffStore, &P) -> bool,
        commit_store: impl FnOnce(&mut HandoffStore, P) -> T,
    ) -> Result<(HandoffRollbackCore, T), String> {
        if !transition.matches(&self.reservation)
            || !(transition.matches_owner(&self.browser)
                || transition.proposes_owner(&self.browser))
        {
            return Err(format!(
                "The {label} handoff browser transition does not match"
            ));
        }
        let mut owners = self.owners.borrow_mut();
        let mut store = self.store.borrow_mut();
        if (owners.0.capacity() == owners.0.len() && !owners.0.contains_key(&self.view))
            || !can_commit(&store, &payload)
        {
            return Err(format!("The {label} handoff capacity was consumed"));
        }
        initialize()?;
        let committed = commit_store(&mut store, payload);
        let displaced = owners.0.insert(
            self.view,
            Ownership {
                identity: self.identity.clone(),
                created: self.created.clone(),
                effects: self.effects,
                _source_provenance: self.source,
            },
        );
        drop(store);
        drop(owners);
        Ok((
            HandoffRollbackCore {
                view: self.view,
                created: self.created,
                reservation: self.reservation,
                browser: Some(self.browser),
                identity: self.identity,
                owners: self.owners,
                store: self.store,
                displaced: RefCell::new(displaced),
                done: Cell::new(false),
                closed: Cell::new(false),
            },
            committed,
        ))
    }
}

pub struct GenerateRollback {
    core: HandoffRollbackCore,
    queue: RefCell<GenerateQueueReceipt>,
}

impl GenerateRollback {
    pub fn rollback(&self) -> Result<(), String> {
        if self.core.done.get() {
            return Ok(());
        }
        if self.queue.borrow().was_consumed() {
            self.core.done.set(true);
            return Ok(());
        }
        self.core.rollback_with("generate", |store| {
            store.rollback_generate_handoff(&mut self.queue.borrow_mut())
        })
    }

    pub fn retire_closed(
        &self,
        proof: &shell_contract::ipc::NativeClosureReceipt,
    ) -> Result<(), String> {
        self.core.retire_closed("generate", proof)
    }

    pub fn retire_superseded(
        &self,
        proof: &shell_contract::ipc::NativeBrowserSuperseded,
    ) -> Result<(), String> {
        self.core
            .retire_superseded_with("generate", proof, |store| {
                store.retire_superseded_handoff(&mut self.queue.borrow_mut());
            })
    }

    pub fn retire_adopted(
        &self,
        proof: &shell_contract::ipc::NativeClosureReceipt,
    ) -> Result<(), String> {
        let consumed = self.queue.borrow().was_consumed();
        self.core
            .retire_adopted_with("generate", proof, consumed, !consumed, |store| {
                store.retire_adopted_handoff(&mut self.queue.borrow_mut())
            })
    }
}

pub struct ConvertedRollback {
    core: HandoffRollbackCore,
    event: RefCell<ConvertedEventReceipt>,
}

impl ConvertedRollback {
    pub fn rollback(&self) -> Result<(), String> {
        if self.core.done.get() {
            return Ok(());
        }
        self.core.rollback_with("converted", |store| {
            store.rollback_generate_converted(&mut self.event.borrow_mut())
        })
    }

    pub fn retire_closed(
        &self,
        proof: &shell_contract::ipc::NativeClosureReceipt,
    ) -> Result<(), String> {
        self.core.retire_closed("converted", proof)
    }

    pub fn retire_superseded(
        &self,
        proof: &shell_contract::ipc::NativeBrowserSuperseded,
    ) -> Result<(), String> {
        self.core.retire_superseded_with("converted", proof, |_| {})
    }

    pub fn retire_adopted(
        &self,
        proof: &shell_contract::ipc::NativeClosureReceipt,
        consumed: bool,
    ) -> Result<(), String> {
        self.core
            .retire_adopted_with("conversion", proof, consumed, true, |_| Ok(()))
    }
}

fn controlled<T>(
    admit: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let mut work = Some(work);
    let mut output = None;
    let admitted = admit(&mut || {
        let work = work
            .take()
            .ok_or("handoff effect was admitted more than once")?;
        let result = work();
        let status = result.as_ref().map(|_| ()).map_err(Clone::clone);
        output = Some(result);
        status
    });
    match (admitted, output) {
        (_, Some(Err(error))) => Err(error),
        (Ok(()), Some(Ok(value))) => Ok(value),
        (Err(error), _) => Err(error),
        (Ok(()), None) => Err("handoff effect was not admitted".into()),
    }
}

pub fn handoff_consumer(cx: &CallContext) -> Result<NativeRequestOwner, String> {
    let context = cx
        .native
        .clone()
        .ok_or("The handoff request has no authenticated native owner")?;
    Ok(NativeRequestOwner {
        view: cx.sender.view,
        context,
    })
}

pub struct PreparedGenerateHandoff {
    core: PreparedCore,
    queue: main_core::packages::electron_utils::generate_handoff::PreparedGenerateQueue,
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_generate_handoff(
    provided: &Provided,
    view: ViewId,
    handoff: GenerateHandoff,
    source: NativeRequestOwner,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    browser: shell_contract::ipc::NativeBrowserOwner,
    effects: OwnedEffectsHost,
) -> Result<PreparedGenerateHandoff, String> {
    if !reservation.matches(view, &created) {
        return Err("The generate handoff reservation does not match".into());
    }
    let owners = owners(provided);
    owners
        .borrow_mut()
        .0
        .try_reserve(1)
        .map_err(|error| error.to_string())?;
    let store = super::shared_handoff_store(provided);
    let queue = store
        .borrow_mut()
        .prepare_generate_queue(f64::from(view.0), handoff)?;
    Ok(PreparedGenerateHandoff {
        core: PreparedCore {
            view,
            created,
            reservation,
            browser,
            source,
            effects,
            identity: Rc::new(Cell::new(true)),
            owners,
            store,
        },
        queue,
    })
}

impl PreparedGenerateHandoff {
    pub fn commit(
        self,
        transition: &shell_contract::ipc::NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<GenerateRollback, String> {
        let (core, queue) = self.core.commit_with(
            "generate",
            transition,
            initialize,
            self.queue,
            HandoffStore::can_commit_generate_queue,
            HandoffStore::commit_generate_queue,
        )?;
        Ok(GenerateRollback {
            core,
            queue: RefCell::new(queue),
        })
    }
}

#[cfg(test)]
/// Called at constructed-target admission, before load. Success transfers the immutable request.
#[allow(clippy::too_many_arguments)]
pub fn queue_generate_handoff_owned(
    provided: &Provided,
    view: ViewId,
    handoff: GenerateHandoff,
    source: NativeRequestOwner,
    participants: &[NativeRequestOwner],
    cancel: CancelToken,
    pending: CancelToken,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    effects: OwnedEffectsHost,
    initialize: &mut dyn FnMut() -> Result<(), String>,
) -> Result<GenerateRollback, String> {
    if !reservation.matches(view, &created) {
        return Err("The generate handoff reservation does not match".into());
    }
    let metadata = owners(provided);
    let store = super::shared_handoff_store(provided);
    let identity = Rc::new(Cell::new(true));
    let (queue, displaced) = controlled(
        |effect| {
            effects.with_created_many_effect(
                &source,
                participants,
                &created,
                &cancel,
                &pending,
                effect,
            )
        },
        || {
            initialize()?;
            let queue = store
                .borrow_mut()
                .queue_generate_handoff_reversible(f64::from(view.0), handoff);
            let displaced = metadata.borrow_mut().0.insert(
                view,
                Ownership {
                    identity: identity.clone(),
                    created: created.clone(),
                    effects: effects.clone(),
                    _source_provenance: source.clone(),
                },
            );
            Ok((queue, displaced))
        },
    )?;
    Ok(GenerateRollback {
        core: HandoffRollbackCore {
            view,
            created,
            reservation,
            browser: None,
            identity,
            owners: metadata,
            store,
            displaced: RefCell::new(displaced),
            done: Cell::new(false),
            closed: Cell::new(false),
        },
        queue: RefCell::new(queue),
    })
}

fn with_owned_authority<T>(
    provided: &Provided,
    consumer: &NativeRequestOwner,
    cancel: &CancelToken,
    changed_error: &str,
    run: impl FnOnce(&mut HandoffStore, &Rc<RefCell<Owners>>, &Ownership) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    let metadata = owners(provided);
    let Some(authority) = metadata.borrow().0.get(&consumer.view).cloned() else {
        return Ok(None);
    };
    let renderer = consumer
        .context
        .renderer()
        .ok_or("The handoff consumer has no authenticated renderer")?;
    if !renderer.same_generation(&authority.created) {
        return Err("The handoff belongs to another renderer lifetime".into());
    }
    let store = super::shared_handoff_store(provided);
    controlled(
        |effect| {
            authority
                .effects
                .with_owned_effect(consumer, consumer, cancel, cancel, effect)
        },
        || {
            if !metadata
                .borrow()
                .0
                .get(&consumer.view)
                .is_some_and(|current| Rc::ptr_eq(&current.identity, &authority.identity))
            {
                return Err(changed_error.into());
            }
            run(&mut store.borrow_mut(), &metadata, &authority)
        },
    )
}

pub fn take_generate_handoff_owned(
    provided: &Provided,
    target: GenerateHandoffTarget,
    consumer: &NativeRequestOwner,
    cancel: &CancelToken,
) -> Result<Option<GenerateHandoff>, String> {
    with_owned_authority(
        provided,
        consumer,
        cancel,
        "The handoff ownership changed before consumption",
        |store, _, _| Ok(store.take_generate_handoff(target, f64::from(consumer.view.0))),
    )
}

pub fn report_generate_run_started_owned(
    provided: &Provided,
    target: GenerateHandoffTarget,
    consumer: &NativeRequestOwner,
    cancel: &CancelToken,
    attached_paths: &[String],
    now_ms: f64,
) -> Result<Option<GenerateRunStarted>, String> {
    let mut retired = None;
    let result = with_owned_authority(
        provided,
        consumer,
        cancel,
        "The handoff ownership changed before its run was recorded",
        |store, metadata, authority| {
            let result = store.report_generate_run_started(
                target,
                f64::from(consumer.view.0),
                attached_paths,
                now_ms,
            );
            if !matches!(result, Ok(None)) {
                let mut owners = metadata.borrow_mut();
                if owners
                    .0
                    .get(&consumer.view)
                    .is_some_and(|current| Rc::ptr_eq(&current.identity, &authority.identity))
                {
                    retired = owners.0.remove(&consumer.view);
                }
            }
            result
        },
    );
    drop(retired);
    result
}

pub struct PreparedConverted {
    core: PreparedCore,
    event: main_core::packages::electron_utils::generate_handoff::PreparedConvertedEvent,
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_generate_converted(
    provided: &Provided,
    view: ViewId,
    target: GenerateConvertTarget,
    kind: GenerateConvertKind,
    sources: &[String],
    id: &str,
    now_ms: f64,
    source: NativeRequestOwner,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    browser: shell_contract::ipc::NativeBrowserOwner,
    effects: OwnedEffectsHost,
) -> Result<PreparedConverted, String> {
    if !reservation.matches(view, &created) {
        return Err("The converted handoff reservation does not match".into());
    }
    let store = super::shared_handoff_store(provided);
    let event = store.borrow_mut().prepare_generate_converted(
        f64::from(view.0),
        target,
        kind,
        sources,
        id,
        now_ms,
    )?;
    let owners = owners(provided);
    owners
        .borrow_mut()
        .0
        .try_reserve(1)
        .map_err(|error| error.to_string())?;
    Ok(PreparedConverted {
        core: PreparedCore {
            view,
            created,
            reservation,
            browser,
            source,
            effects,
            identity: Rc::new(Cell::new(true)),
            owners,
            store,
        },
        event,
    })
}

impl PreparedConverted {
    pub fn commit(
        self,
        transition: &shell_contract::ipc::NativeBrowserTransition<'_>,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<ConvertedRollback, String> {
        let (core, (_, event)) = self.core.commit_with(
            "converted",
            transition,
            initialize,
            self.event,
            |store, _| store.can_commit_generate_converted(),
            HandoffStore::commit_generate_converted,
        )?;
        Ok(ConvertedRollback {
            core,
            event: RefCell::new(event),
        })
    }
}

#[cfg(test)]
/// Only an actor's admitted initializer calls this bounded state commit, before publishing its seed.
#[allow(clippy::too_many_arguments)]
pub fn record_generate_converted_fenced(
    provided: &Provided,
    view: ViewId,
    target: GenerateConvertTarget,
    kind: GenerateConvertKind,
    sources: &[String],
    id: &str,
    now_ms: f64,
    source: NativeRequestOwner,
    created: RendererGeneration,
    reservation: shell_contract::ipc::NativeClosureReservation,
    effects: OwnedEffectsHost,
) -> Result<ConvertedRollback, String> {
    if !reservation.matches(view, &created) {
        return Err("The converted handoff reservation does not match".into());
    }
    let store = super::shared_handoff_store(provided);
    let owners = owners(provided);
    let (_, event) = store.borrow_mut().record_generate_converted_reversible(
        f64::from(view.0),
        target,
        kind,
        sources,
        id,
        now_ms,
    )?;
    let identity = Rc::new(Cell::new(true));
    let displaced = owners.borrow_mut().0.insert(
        view,
        Ownership {
            identity: identity.clone(),
            created: created.clone(),
            effects,
            _source_provenance: source,
        },
    );
    Ok(ConvertedRollback {
        core: HandoffRollbackCore {
            view,
            created,
            reservation,
            browser: None,
            identity,
            owners,
            store,
            displaced: RefCell::new(displaced),
            done: Cell::new(false),
            closed: Cell::new(false),
        },
        event: RefCell::new(event),
    })
}

pub fn drop_generate_handoff_owned(
    provided: &Provided,
    view: ViewId,
    expected: &RendererGeneration,
) {
    let metadata = owners(provided);
    let mut metadata = metadata.borrow_mut();
    if metadata
        .0
        .get(&view)
        .is_some_and(|ownership| ownership.created.same_generation(expected))
    {
        metadata.0.remove(&view);
        super::shared_handoff_store(provided)
            .borrow_mut()
            .drop_generate_handoff(f64::from(view.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use main_core::packages::electron_utils::generate_handoff::Material;
    use shell_contract::ipc::NativeContext;
    #[allow(clippy::too_many_arguments)]
    fn queue_generate_handoff_owned(
        provided: &Provided,
        view: ViewId,
        handoff: GenerateHandoff,
        source: NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: CancelToken,
        pending: CancelToken,
        created: RendererGeneration,
        effects: OwnedEffectsHost,
        initialize: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<GenerateRollback, String> {
        let (_, reservation) = shell_contract::ipc::NativeClosureIssuer::new(view, created.clone());
        super::queue_generate_handoff_owned(
            provided,
            view,
            handoff,
            source,
            participants,
            cancel,
            pending,
            created,
            reservation,
            effects,
            initialize,
        )
    }

    fn effects() -> OwnedEffectsHost {
        shell_contract::hosts::synthetic::SyntheticOwnedEffects::standalone().0
    }

    fn owner(view: ViewId, renderer: RendererGeneration) -> NativeRequestOwner {
        NativeRequestOwner {
            view,
            context: NativeContext::with_owner_loss((), renderer, CancelToken::default()),
        }
    }
    fn handoff(id: &str) -> GenerateHandoff {
        GenerateHandoff {
            id: id.into(),
            mode: "make".into(),
            target: GenerateHandoffTarget::Mindmap,
            materials: vec![Material {
                path: "/source.md".into(),
                name: "source.md".into(),
            }],
            text: "make a map".into(),
            default_text: false,
            created_at: 1.0,
        }
    }

    fn take_mindmap(
        provided: &Provided,
        consumer: &NativeRequestOwner,
        cancel: &CancelToken,
    ) -> Result<Option<GenerateHandoff>, String> {
        take_generate_handoff_owned(provided, GenerateHandoffTarget::Mindmap, consumer, cancel)
    }

    fn report_mindmap(
        provided: &Provided,
        consumer: &NativeRequestOwner,
        cancel: &CancelToken,
        now_ms: f64,
    ) -> Result<Option<GenerateRunStarted>, String> {
        report_generate_run_started_owned(
            provided,
            GenerateHandoffTarget::Mindmap,
            consumer,
            cancel,
            &["/source.md".into()],
            now_ms,
        )
    }

    fn queue_simple(
        provided: &Provided,
        id: &str,
        source: NativeRequestOwner,
        cancel: CancelToken,
        created: RendererGeneration,
    ) -> Result<GenerateRollback, String> {
        queue_generate_handoff_owned(
            provided,
            ViewId(2),
            handoff(id),
            source,
            &[],
            cancel,
            CancelToken::default(),
            created,
            effects(),
            &mut || Ok(()),
        )
    }

    fn queued_empty(provided: &Provided) -> bool {
        super::super::shared_handoff_store(provided)
            .borrow()
            .queued_generate_handoffs()
            .is_empty()
    }

    #[test]
    fn superseded_handoff_is_not_restored_after_successor_rollback() {
        let provided = Provided::default();
        let view = ViewId(2);
        let source = owner(ViewId(1), RendererGeneration::new());
        let created = RendererGeneration::new();
        let effects: OwnedEffectsHost = effects();
        let (_, reservation, browser) =
            shell_contract::ipc::NativeClosureIssuer::new_with_owner(view, created.clone());
        let first = prepare_generate_handoff(
            &provided,
            view,
            handoff("first"),
            source.clone(),
            created.clone(),
            reservation.clone(),
            browser.clone(),
            effects.clone(),
        )
        .unwrap();
        let first = reservation
            .with_initial_owner(&browser, |transition| {
                first.commit(transition, &mut || Ok(()))
            })
            .unwrap();
        let replacement = reservation.prepare_replacement(&browser).unwrap();
        let second = prepare_generate_handoff(
            &provided,
            view,
            handoff("second"),
            source,
            created.clone(),
            reservation.clone(),
            replacement.successor().clone(),
            effects,
        )
        .unwrap();
        let (_, proof, second) = replacement
            .commit(|transition, _| second.commit(transition, &mut || Ok(())))
            .unwrap();
        first.retire_superseded(&proof).unwrap();
        second.rollback().unwrap();
        let actual = owner(view, created);
        assert!(
            take_mindmap(&provided, &actual, &CancelToken::default())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn another_renderer_cannot_take_or_destroy_the_valid_initial_handoff() {
        let provided = Provided::default();
        let source = owner(ViewId(1), RendererGeneration::new());
        let view = ViewId(2);
        let created = RendererGeneration::new();
        let cancel = CancelToken::default();
        queue_simple(
            &provided,
            "original",
            source,
            cancel.clone(),
            created.clone(),
        )
        .unwrap();
        let stale = RendererGeneration::new();
        let other = owner(view, stale.clone());
        assert!(take_mindmap(&provided, &other, &cancel).is_err());
        drop_generate_handoff_owned(&provided, view, &stale);
        let actual = owner(view, created);
        let taken = take_mindmap(&provided, &actual, &cancel).unwrap().unwrap();
        assert_eq!(taken.id, "original");
        assert!(take_mindmap(&provided, &actual, &cancel).unwrap().is_none());
    }

    #[test]
    fn normal_source_close_after_transfer_preserves_initial_take_and_result() {
        let provided = Provided::default();
        let source_renderer = RendererGeneration::new();
        let source = owner(ViewId(1), source_renderer.clone());
        let created = RendererGeneration::new();
        let actual = owner(ViewId(2), created.clone());
        let source_cancel = CancelToken::default();
        let consumer_cancel = CancelToken::default();
        let participant_renderer = RendererGeneration::new();
        let participant = owner(ViewId(3), participant_renderer.clone());
        let pending = CancelToken::default();
        queue_generate_handoff_owned(
            &provided,
            actual.view,
            handoff("transferred"),
            source,
            &[participant],
            source_cancel.clone(),
            pending.clone(),
            created,
            effects(),
            &mut || Ok(()),
        )
        .unwrap();
        source_cancel.cancel();
        source_renderer.revoke();
        pending.cancel();
        participant_renderer.revoke();
        assert!(
            take_mindmap(&provided, &actual, &consumer_cancel)
                .unwrap()
                .is_some()
        );
        let result = report_mindmap(&provided, &actual, &consumer_cancel, 2.0)
            .unwrap()
            .unwrap();
        assert_eq!(result.handoff_id, "transferred");
    }

    #[test]
    fn matching_initial_renderer_takes_once_and_records_original_materials_once() {
        let provided = Provided::default();
        let source = owner(ViewId(1), RendererGeneration::new());
        let created = RendererGeneration::new();
        let actual = owner(ViewId(2), created.clone());
        let cancel = CancelToken::default();
        queue_simple(&provided, "valid", source, cancel.clone(), created).unwrap();
        assert!(take_mindmap(&provided, &actual, &cancel).unwrap().is_some());
        let result = report_mindmap(&provided, &actual, &cancel, 2.0)
            .unwrap()
            .unwrap();
        assert_eq!(result.handoff_id, "valid");
        assert_eq!(result.sources, vec!["/source.md"]);
        assert!(
            report_mindmap(&provided, &actual, &cancel, 3.0)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            super::super::shared_handoff_store(&provided)
                .borrow()
                .generate_run_started_events()
                .len(),
            1
        );
    }

    #[test]
    fn source_cancellation_before_transfer_publishes_no_handoff() {
        let provided = Provided::default();
        let source = owner(ViewId(1), RendererGeneration::new());
        let cancel = CancelToken::default();
        cancel.cancel();
        assert!(
            queue_simple(
                &provided,
                "denied",
                source,
                cancel,
                RendererGeneration::new()
            )
            .is_err()
        );
        assert!(queued_empty(&provided));
        assert!(owners(&provided).borrow().0.is_empty());
    }

    #[test]
    fn replacement_after_transfer_prevents_both_take_and_result() {
        let provided = Provided::default();
        let source = owner(ViewId(1), RendererGeneration::new());
        let created = RendererGeneration::new();
        let actual = owner(ViewId(2), created.clone());
        let cancel = CancelToken::default();
        queue_simple(
            &provided,
            "replaced",
            source,
            cancel.clone(),
            created.clone(),
        )
        .unwrap();
        assert!(take_mindmap(&provided, &actual, &cancel).unwrap().is_some());
        created.revoke();
        assert!(take_mindmap(&provided, &actual, &cancel).is_err());
        assert!(report_mindmap(&provided, &actual, &cancel, 2.0).is_err());
        assert!(
            super::super::shared_handoff_store(&provided)
                .borrow()
                .generate_run_started_events()
                .is_empty()
        );
    }

    #[test]
    fn source_replacement_before_transfer_publishes_no_handoff() {
        let provided = Provided::default();
        let generation = RendererGeneration::new();
        let source = owner(ViewId(1), generation.clone());
        generation.revoke();
        assert!(
            queue_simple(
                &provided,
                "denied",
                source,
                CancelToken::default(),
                RendererGeneration::new(),
            )
            .is_err()
        );
        assert!(queued_empty(&provided));
    }

    #[test]
    fn initializer_failure_does_not_publish_initial_payload() {
        let provided = Provided::default();
        let source = owner(ViewId(1), RendererGeneration::new());
        let error = queue_generate_handoff_owned(
            &provided,
            ViewId(2),
            handoff("not-published"),
            source,
            &[],
            CancelToken::default(),
            CancelToken::default(),
            RendererGeneration::new(),
            effects(),
            &mut || Err("placement rejected".into()),
        )
        .err()
        .unwrap();
        assert_eq!(error, "placement rejected");
        assert!(queued_empty(&provided));
        assert!(owners(&provided).borrow().0.is_empty());
    }
    #[test]
    fn pending_or_participant_loss_prevents_publication_and_initializer() {
        for pending_cancelled in [true, false] {
            let provided = Provided::default();
            let source = owner(ViewId(1), RendererGeneration::new());
            let participant_generation = RendererGeneration::new();
            let participant = owner(ViewId(3), participant_generation.clone());
            let pending = CancelToken::default();
            if pending_cancelled {
                pending.cancel()
            } else {
                participant_generation.revoke()
            }
            let mut initialized = false;
            let result = queue_generate_handoff_owned(
                &provided,
                ViewId(2),
                handoff("denied"),
                source,
                &[participant],
                CancelToken::default(),
                pending,
                RendererGeneration::new(),
                effects(),
                &mut || {
                    initialized = true;
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert!(!initialized);
            assert!(queued_empty(&provided));
            assert!(owners(&provided).borrow().0.is_empty());
        }
    }
    #[test]
    fn rollback_restores_displaced_entry_and_rejects_equal_replacement() {
        let provided = Provided::default();
        let view = ViewId(2);
        let created = RendererGeneration::new();
        let source = owner(ViewId(1), RendererGeneration::new());
        let queue = |value| {
            queue_simple(
                &provided,
                value,
                source.clone(),
                CancelToken::default(),
                created.clone(),
            )
            .unwrap()
        };
        let old = queue("old");
        let next = queue("new");
        next.rollback().unwrap();
        next.rollback().unwrap();
        let current = owner(view, created.clone());
        assert_eq!(
            take_mindmap(&provided, &current, &CancelToken::default())
                .unwrap()
                .unwrap()
                .id,
            "old"
        );
        old.rollback().unwrap();
        let first = queue("same");
        let second = queue("same");
        assert!(first.rollback().is_err());
        second.rollback().unwrap();
        first.rollback().unwrap();
    }
    #[test]
    fn only_original_reservation_allows_post_close_rollback() {
        let provided = Provided::default();
        let view = ViewId(2);
        let created = RendererGeneration::new();
        let source = owner(ViewId(1), RendererGeneration::new());
        let (issuer, reservation) =
            shell_contract::ipc::NativeClosureIssuer::new(view, created.clone());
        let receipt = super::queue_generate_handoff_owned(
            &provided,
            view,
            handoff("new"),
            source,
            &[],
            CancelToken::default(),
            CancelToken::default(),
            created.clone(),
            reservation,
            effects(),
            &mut || Ok(()),
        )
        .unwrap();
        created.revoke();
        assert!(receipt.rollback().is_err());
        let (forged, _) = shell_contract::ipc::NativeClosureIssuer::new(view, created.clone());
        assert!(receipt.retire_closed(&forged.closed()).is_err());
        receipt.retire_closed(&issuer.closed()).unwrap();
        receipt.rollback().unwrap();
        assert!(queued_empty(&provided));
    }
}
