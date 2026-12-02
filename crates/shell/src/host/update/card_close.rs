//! "Restart & Install" closes the update card, then quits. The quit closes every window,
//! the card's parent among them, so starting it while the card is still being torn down
//! closes the card a second time and tears it down together with its parent. On macOS that
//! race ended the app with SIGSEGV before the update could be installed (G6 run
//! 46802877664). The gate below holds the quit until the card's window is destroyed, or
//! until a short deadline passes, so the quit runs exactly once and after the card is gone.

use std::sync::Mutex;
use std::time::Duration;

use shell_contract::ids::WindowId;

/// How long a quit waits for the card's `Destroyed` before it goes on anyway.
pub(super) const CLOSE_DEADLINE: Duration = Duration::from_millis(1500);

pub(super) type Quit = Box<dyn FnOnce() + Send>;

/// A card close in progress: which window, and the attempt it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Closing {
    pub window: WindowId,
    pub attempt: u64,
}

pub(super) struct CardCloseGate {
    closing: Option<Closing>,
    held: Option<Quit>,
    attempts: u64,
}

impl CardCloseGate {
    const fn new() -> Self {
        CardCloseGate {
            closing: None,
            held: None,
            attempts: 0,
        }
    }

    /// The card's close starts. A close still in progress is abandoned in its favour; a
    /// quit it held stays held for the new one.
    pub fn begin(&mut self, window: WindowId) -> Closing {
        self.attempts += 1;
        let closing = Closing {
            window,
            attempt: self.attempts,
        };
        self.closing = Some(closing);
        closing
    }

    /// The quit to run now, or `None` when it waits for the card's close to end.
    pub fn quit(&mut self, quit: Quit) -> Option<Quit> {
        if self.closing.is_some() {
            self.held = Some(quit);
            None
        } else {
            Some(quit)
        }
    }

    /// The window `window` was destroyed: when it is the card being closed, its close is
    /// over and the quit it held, if any, runs now.
    pub fn destroyed(&mut self, window: WindowId) -> Option<Quit> {
        if self.closing.is_some_and(|closing| closing.window == window) {
            self.closing = None;
            return self.held.take();
        }
        None
    }

    /// The close of `closing` did not end in time or could not start: the held quit runs
    /// now. A close that already ended, or that a later one replaced, is left alone.
    pub fn abandon(&mut self, closing: Closing) -> Option<Quit> {
        if self.closing == Some(closing) {
            self.closing = None;
            return self.held.take();
        }
        None
    }
}

/// The one gate of the process: the card's `Destroyed` comes on the UI thread, the
/// deadline on a timer thread and the quit on the core thread.
pub(super) static GATE: Mutex<CardCloseGate> = Mutex::new(CardCloseGate::new());

pub(super) fn with_gate<R>(job: impl FnOnce(&mut CardCloseGate) -> R) -> R {
    let mut gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
    job(&mut gate)
}

/// Ends `closing` once the deadline passes, unless it ended before.
pub(super) fn arm_deadline(closing: Closing, on_abandon: impl FnOnce(Quit) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("update-card-close".into())
        .spawn(move || {
            std::thread::sleep(CLOSE_DEADLINE);
            if let Some(quit) = with_gate(|gate| gate.abandon(closing)) {
                on_abandon(quit);
            }
        });
    if spawned.is_err()
        && let Some(quit) = with_gate(|gate| gate.abandon(closing))
    {
        // no timer: the quit must not wait on a Destroyed that may never come
        quit();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn counting() -> (Arc<AtomicUsize>, Quit) {
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = runs.clone();
        (
            runs,
            Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        )
    }

    fn run(quit: Option<Quit>) {
        if let Some(quit) = quit {
            quit();
        }
    }

    #[test]
    fn without_a_card_closing_the_quit_runs_at_once() {
        let mut gate = CardCloseGate::new();
        let (runs, quit) = counting();
        run(gate.quit(quit));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_quit_waits_for_the_card_to_be_destroyed_and_runs_once() {
        let mut gate = CardCloseGate::new();
        let card = WindowId(7);
        let closing = gate.begin(card);
        let (runs, quit) = counting();
        run(gate.quit(quit));
        assert_eq!(runs.load(Ordering::SeqCst), 0, "held while the card closes");
        run(gate.destroyed(WindowId(1)));
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "another window does not release it"
        );
        run(gate.destroyed(card));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // the deadline that was armed for this close finds it over
        run(gate.abandon(closing));
        run(gate.destroyed(card));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_deadline_releases_a_quit_whose_card_never_reports_destroyed() {
        let mut gate = CardCloseGate::new();
        let card = WindowId(7);
        let closing = gate.begin(card);
        let (runs, quit) = counting();
        run(gate.quit(quit));
        run(gate.abandon(closing));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // a late Destroyed does not run it again
        run(gate.destroyed(card));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // and the next quit does not wait for a close that is over
        let (later, quit) = counting();
        run(gate.quit(quit));
        assert_eq!(later.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_stale_deadline_does_not_end_a_later_close() {
        let mut gate = CardCloseGate::new();
        let first = gate.begin(WindowId(7));
        run(gate.destroyed(WindowId(7)));
        let _second = gate.begin(WindowId(8));
        let (runs, quit) = counting();
        run(gate.quit(quit));
        run(gate.abandon(first));
        assert_eq!(runs.load(Ordering::SeqCst), 0);
        run(gate.destroyed(WindowId(8)));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_close_without_a_quit_releases_nothing() {
        let mut gate = CardCloseGate::new();
        gate.begin(WindowId(7));
        assert!(gate.destroyed(WindowId(7)).is_none());
    }
}
