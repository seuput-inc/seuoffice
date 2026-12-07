//! Shared core-thread mailbox for observing, redelivering, and acknowledging
//! `PreparedGeneratedPath` publications across Sheets and Slides.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use shell_contract::hosts::{
    GeneratedPathObserver, GeneratedPathOutcome, GeneratedPathPending, GeneratedPathWake,
    GeneratedTerminalDelivery, PreparedGeneratedPath,
};

pub(crate) type GeneratedResult = Result<GeneratedPathOutcome, String>;
pub(crate) type GeneratedComplete = Box<dyn FnOnce(&GeneratedResult, Box<dyn FnOnce() + Send>)>;

struct Entry {
    task: Option<Arc<dyn GeneratedPathPending>>,
    prepared: Option<Box<dyn PreparedGeneratedPath>>,
    observer: Option<(GeneratedPathObserver, GeneratedPathWake)>,
    mailbox: Arc<Mutex<Option<GeneratedTerminalDelivery>>>,
    delivery: Option<GeneratedTerminalDelivery>,
    complete: Option<GeneratedComplete>,
    post_finish: Arc<dyn Fn() + Send + Sync>,
    settled: bool,
    settling: bool,
    last_error: Option<String>,
}

#[derive(Default, Clone)]
pub(crate) struct GeneratedPubMap(Rc<RefCell<HashMap<String, Entry>>>);

impl GeneratedPubMap {
    pub(crate) fn reserve(
        &self,
        id: String,
        post_wake: impl Fn(String) + Send + Sync + 'static,
        post_finish: impl Fn(String) + Send + Sync + 'static,
        complete: GeneratedComplete,
    ) -> Result<GeneratedPathWake, GeneratedComplete> {
        let mut map = self.0.borrow_mut();
        if map.contains_key(&id) || map.try_reserve(1).is_err() {
            return Err(complete);
        }
        let finish_id = id.clone();
        let finish_fn: Arc<dyn Fn() + Send + Sync> =
            Arc::new(move || post_finish(finish_id.clone()));
        let wake_id = id.clone();
        let wake: GeneratedPathWake = Arc::new(move || post_wake(wake_id.clone()));
        map.insert(
            id,
            Entry {
                task: None,
                prepared: None,
                observer: None,
                mailbox: Arc::new(Mutex::new(None)),
                delivery: None,
                complete: Some(complete),
                post_finish: finish_fn,
                settled: false,
                settling: false,
                last_error: None,
            },
        );
        Ok(wake)
    }

    pub(crate) fn remove(&self, id: &str) {
        self.0.borrow_mut().remove(id);
    }

    pub(crate) fn fail(&self, id: &str, error: String) {
        if let Some(mut entry) = self.0.borrow_mut().remove(id)
            && let Some(complete) = entry.complete.take()
        {
            complete(&Err(error), Box::new(|| {}));
        }
    }

    pub(crate) fn last_error(&self, id: &str) -> Option<String> {
        self.0
            .borrow()
            .get(id)
            .and_then(|entry| entry.last_error.clone())
    }

    pub(crate) fn install(
        &self,
        id: &str,
        prepared: Box<dyn PreparedGeneratedPath>,
        wake: GeneratedPathWake,
    ) -> Result<(), String> {
        let task = prepared.task();
        let mailbox = {
            let mut map = self.0.borrow_mut();
            let entry = map
                .get_mut(id)
                .ok_or("The generated publication reservation is unavailable")?;
            if entry.task.is_some() {
                return Err("The generated publication was already installed".into());
            }
            entry.task = Some(task.clone());
            entry.prepared = Some(prepared);
            entry.mailbox.clone()
        };
        let notify = wake.clone();
        let observer: GeneratedPathObserver = Box::new(move |delivery| {
            let mut slot = mailbox.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Some(delivery);
            }
            drop(slot);
            notify();
        });
        if let Err(failure) = task.observe(observer, wake) {
            let error = failure.error;
            if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                entry.last_error = Some(error.clone());
                entry.observer = Some((failure.observer, failure.wake));
            }
            return Err(error);
        }
        self.start(id)
    }

    fn start(&self, id: &str) -> Result<(), String> {
        let prepared = self
            .0
            .borrow_mut()
            .get_mut(id)
            .and_then(|entry| entry.prepared.take())
            .ok_or("The generated operation is unavailable")?;
        match prepared.start() {
            Ok(()) => Ok(()),
            Err(failure) => {
                if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                    entry.last_error = Some(failure.error.clone());
                    entry.prepared = Some(failure.prepared);
                }
                Err(failure.error)
            }
        }
    }

    pub(crate) fn finish(&self, id: &str) {
        let wake = {
            let mut map = self.0.borrow_mut();
            let Some(entry) = map.get_mut(id) else {
                return;
            };
            entry.settled = true;
            !entry.settling
        };
        if wake {
            self.wake(id);
        }
    }

    pub(crate) fn wake(&self, id: &str) {
        let (task, observer, settled, settling) = {
            let mut map = self.0.borrow_mut();
            let Some(entry) = map.get_mut(id) else {
                return;
            };
            (
                entry.task.clone(),
                entry.observer.take(),
                entry.settled,
                entry.settling,
            )
        };
        if settling {
            return;
        }
        if !settled && let (Some(task), Some((observer, wake))) = (task.as_ref(), observer) {
            match task.observe(observer, wake) {
                Ok(()) if !task.is_cancelling() => {
                    let _ = self.start(id);
                }
                Ok(()) => {}
                Err(failure) => {
                    if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                        entry.last_error = Some(failure.error);
                        entry.observer = Some((failure.observer, failure.wake));
                    }
                }
            }
        }
        if !settled && task.as_ref().is_some_and(|task| task.is_cancelling()) {
            let prepared = self
                .0
                .borrow_mut()
                .get_mut(id)
                .and_then(|entry| entry.prepared.take());
            drop(prepared);
        }
        let (mut delivery, complete, settled, post_finish) = {
            let mut map = self.0.borrow_mut();
            let Some(entry) = map.get_mut(id) else {
                return;
            };
            if entry.settling {
                return;
            }
            let delivery = entry.delivery.take().or_else(|| {
                entry
                    .mailbox
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
            });
            entry.settling = true;
            (
                delivery,
                entry.complete.take(),
                entry.settled,
                entry.post_finish.clone(),
            )
        };
        if delivery.is_none()
            && let Some(task) = &task
        {
            match task.take_redelivery() {
                Ok(restored) => delivery = restored,
                Err(error) => {
                    if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                        entry.last_error = Some(error);
                    }
                }
            }
        }
        let Some(mut delivery) = delivery else {
            if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                entry.complete = complete;
                entry.settling = false;
            }
            return;
        };
        if matches!(
            delivery.result(),
            Ok(GeneratedPathOutcome::CleanupPending(_))
        ) {
            if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                entry.last_error = Some("A generated terminal delivery cannot be pending".into());
                entry.delivery = Some(delivery);
                entry.complete = complete;
                entry.settling = false;
            }
            return;
        }
        if settled {
            match delivery.acknowledge() {
                Ok(()) => {
                    self.0.borrow_mut().remove(id);
                }
                Err(error) => {
                    if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                        entry.last_error = Some(error);
                        entry.delivery = Some(delivery);
                        entry.settling = false;
                    }
                }
            }
            return;
        }
        if let Some(complete) = complete {
            complete(delivery.result(), Box::new(move || post_finish()));
        }
        let repeat = {
            let mut map = self.0.borrow_mut();
            let Some(entry) = map.get_mut(id) else {
                return;
            };
            entry.delivery = Some(delivery);
            entry.settling = false;
            entry.settled
        };
        if repeat {
            self.wake(id);
        }
    }

    pub(crate) fn wake_all(&self) {
        let ids: Vec<_> = self.0.borrow().keys().cloned().collect();
        for id in ids {
            self.wake(&id);
        }
    }

    pub(crate) fn retry(&self, id: &str) -> Result<(), String> {
        let (task, observer, start) = {
            let mut map = self.0.borrow_mut();
            let entry = map
                .get_mut(id)
                .ok_or("The generated publication is no longer pending")?;
            (
                entry.task.clone(),
                entry.observer.take(),
                entry.prepared.is_some(),
            )
        };
        if let Some((observer, wake)) = observer {
            let task = task
                .as_ref()
                .ok_or("The generated cleanup task is unavailable")?;
            if let Err(failure) = task.observe(observer, wake) {
                let error = failure.error;
                if let Some(entry) = self.0.borrow_mut().get_mut(id) {
                    entry.observer = Some((failure.observer, failure.wake));
                }
                return Err(error);
            }
        }
        if start {
            self.start(id)?;
        }
        self.wake(id);
        if let Some(task) = task {
            task.wake_observer()?;
        }
        Ok(())
    }
}
