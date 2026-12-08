//! D2 IPC kit: re-exports the shared route, value, and core primitives from
//! `shell_ipc_common`, and provides D2's core-thread timer helpers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

use shell_contract::runtime::Services;

pub use shell_ipc_common::core::{CoreReplay, back_on_core, replay_on_core};
pub(crate) use shell_ipc_common::core::{
    ViewMap, on_renderer_replaced, on_view_destroyed, on_worker, unique,
};
pub(crate) use shell_ipc_common::route::{Route as Entry, invoke, invoke_later, send};
pub(crate) use shell_ipc_common::value::{
    Args, IntoIpc, as_bytes, as_num, as_str, buffer as u8_array, field, from_json as from_js_json,
    from_serde as from_json, is_object, named_error, obj, thrown as error, to_js_json,
    to_serde_js as to_json, truthy,
};

thread_local! {
    static TIMERS: RefCell<HashMap<u64, Box<dyn FnOnce()>>> = RefCell::new(HashMap::new());
    static NEXT_TIMER: Cell<u64> = const { Cell::new(0) };
}

fn next_timer_id() -> u64 {
    NEXT_TIMER.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    })
}

/// Handle returned by [`after`] for [`clear`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timer(u64);

fn fire(id: u64) {
    let f = TIMERS.with(|timers| timers.borrow_mut().remove(&id));
    if let Some(f) = f {
        f()
    }
}

/// `setTimeout(f, delay)`: `f` runs on the core thread unless cleared first.
pub(crate) fn after(services: &Services, delay: Duration, f: impl FnOnce() + 'static) -> Timer {
    let id = next_timer_id();
    TIMERS.with(|timers| timers.borrow_mut().insert(id, Box::new(f)));
    #[cfg(not(test))]
    {
        let core = services.core.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            core.post(Box::new(move || fire(id)));
        });
    }
    #[cfg(test)]
    {
        let _ = services;
        crate::testing::schedule(delay, id);
    }
    Timer(id)
}

/// `clearTimeout(timer)`.
pub(crate) fn clear(timer: Timer) {
    TIMERS.with(|timers| timers.borrow_mut().remove(&timer.0));
}

#[cfg(test)]
pub(crate) fn fire_timer(id: u64) {
    fire(id)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use shell_contract::IpcValue;
    use shell_contract::ipc::Responder;

    use super::*;

    #[test]
    fn json_drops_undefined_members_and_nulls_holes() {
        let v = IpcValue::Object(vec![
            ("a".into(), IpcValue::Undefined),
            (
                "b".into(),
                IpcValue::Array(vec![IpcValue::Undefined, IpcValue::Number(f64::NAN)]),
            ),
            ("c".into(), IpcValue::Number(1.0)),
            ("d".into(), IpcValue::Number(1.5)),
        ]);
        assert_eq!(
            to_json(&v).unwrap().to_string(),
            r#"{"b":[null,null],"c":1,"d":1.5}"#
        );
        assert_eq!(to_json(&IpcValue::Undefined), None);
    }

    #[test]
    fn json_round_trip_keeps_key_order() {
        let v = obj([
            ("z", 1.0.into_ipc()),
            ("a", "x".into_ipc()),
            ("m", None::<String>.into_ipc()),
        ]);
        assert_eq!(from_json(&to_json(&v).unwrap()), v);
        assert_eq!(from_js_json(&to_js_json(&v).unwrap()), v);
    }

    #[test]
    fn args_read_missing_as_undefined() {
        let args = Args(vec!["p".into_ipc()]);
        assert_eq!(args.str(0), Some("p"));
        assert_eq!(args.get(3), &IpcValue::Undefined);
        assert_eq!(args.num(0), None);
    }

    struct Dropped(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn a_panicking_worker_lets_go_of_the_responder() {
        let mut rt = crate::testing::Rt::new(|_| {});
        let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let marker = Dropped(gone.clone());
        let reply = Responder::new(move |_| drop(marker));
        let ran = Rc::new(Cell::new(false));
        let then_ran = ran.clone();
        on_worker(
            &rt.services,
            || -> u32 { panic!("the engine failed") },
            move |_| {
                then_ran.set(true);
                reply.reply(Ok(IpcValue::Undefined))
            },
        );
        rt.drain();
        assert!(!ran.get(), "the continuation ran without a result");
        assert!(
            gone.load(std::sync::atomic::Ordering::SeqCst),
            "the responder is still held"
        );
    }

    #[test]
    fn discarded_core_delivery_can_retry_exact_continuation() {
        let mut rt = crate::testing::Rt::new(|_| {});
        let core = std::sync::Arc::new(shell_ipc_common::testkit::QueuedThread::current_thread());
        rt.services.core = core.clone();
        let ran = Rc::new(Cell::new(0));
        let captured = ran.clone();
        let handle = replay_on_core(&rt.services, move || captured.set(captured.get() + 1));
        let answers = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let first = answers.clone();
        handle.post(Box::new(move |result| first.lock().unwrap().push(result)));
        let discarded = core.queue.lock().unwrap().pop_front().unwrap();
        drop(discarded);
        assert!(answers.lock().unwrap()[0].is_err());
        assert_eq!(ran.get(), 0);
        let second = answers.clone();
        handle.post(Box::new(move |result| second.lock().unwrap().push(result)));
        let delivered = core.queue.lock().unwrap().pop_front().unwrap();
        delivered();
        assert_eq!(ran.get(), 1);
        assert!(answers.lock().unwrap()[1].is_ok());
        let third = answers.clone();
        handle.post(Box::new(move |result| third.lock().unwrap().push(result)));
        assert!(answers.lock().unwrap()[2].is_err());
        assert_eq!(ran.get(), 1);
    }
}
