//! The host's time zone, which the pivot date grouping reads a zoned date
//! text in, as `new Date(ms).getFullYear()` and `getMonth()` do. A native
//! build asks the operating system; a host without one (the wasm build) sets
//! a resolver for the length of a plan.
use std::cell::RefCell;

/// The year and the month (1 to 12) of an instant in the host's time zone.
pub type LocalMonth = dyn Fn(f64) -> Option<(i32, u32)>;

thread_local! {
    static RESOLVER: RefCell<Option<Box<LocalMonth>>> = const { RefCell::new(None) };
}

/// Runs `run` with `resolver` answering [`year_month`] on this thread.
pub fn with_local_month<R>(resolver: Box<LocalMonth>, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<Box<LocalMonth>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            RESOLVER.with(|slot| *slot.borrow_mut() = previous);
        }
    }
    let _restore = Restore(RESOLVER.with(|slot| slot.borrow_mut().replace(resolver)));
    run()
}

/// The local year and month of `ms` (milliseconds since the epoch).
pub(crate) fn year_month(ms: f64) -> Option<(i32, u32)> {
    if let Some(answer) = RESOLVER.with(|slot| slot.borrow().as_ref().map(|resolve| resolve(ms))) {
        return answer;
    }
    system_year_month(ms)
}

#[cfg(not(target_arch = "wasm32"))]
fn system_year_month(ms: f64) -> Option<(i32, u32)> {
    use chrono::{Datelike, TimeZone};
    chrono::Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|date| (date.year(), date.month()))
}

/// Without a resolver the wasm build has no time zone but UTC.
#[cfg(target_arch = "wasm32")]
fn system_year_month(ms: f64) -> Option<(i32, u32)> {
    jscompat::utc_date_parts(ms).map(|(year, month, _)| (year as i32, month as u32 + 1))
}
