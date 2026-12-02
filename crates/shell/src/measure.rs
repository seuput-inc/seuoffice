//! `--measure-dialog <out.json>` (the stage 3 shell contract, section 3,
//! "known difference", and section 9): the measurement W owes. A modal
//! dialog keeps the core thread waiting in `run_on(ui, …)`, so the IPC
//! replies of other windows wait too. This mode opens a test page
//! (`frontend/measure.html`) in a view with the real bridge; the page keeps
//! calling a cheap registered channel (`quick-look:get-settings`) at a
//! steady pace, and asks the shell to block the core thread for 2 s:
//!
//! - `ui`: the core thread waits in `run_on(ui, …)` and the UI-thread job
//!   holds the UI thread the whole time (what a modal dialog does to the core
//!   thread, and in the worst case to the UI thread too: a real dialog pumps
//!   the UI thread's events, this job does not);
//! - `core`: the core thread alone is held, the UI thread runs on.
//!
//! The page also times the echo of 1 KB and 10 MB through the real frames
//! (`measure:echo`, handled on the core thread, in no table), then reports
//! everything in one message; the shell writes the JSON and exits.
//!
//! The three channels exist only in this mode, ahead of the dispatch.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use shell_contract::ids::{RequestId, ViewId};
use shell_contract::ipc::Reply;
use shell_contract::runtime::{Thread, run_on};
use shell_contract::value::IpcValue;
use tauri::{AppHandle, Manager};

use crate::ipc::Ipc;
use crate::trace::{self, trace};

/// How long the core thread is held, as a modal dialog would hold it
pub const HOLD: Duration = Duration::from_secs(2);

/// The run is over when the page reports, or after this long
const DEADLINE: Duration = Duration::from_secs(150);

/// A page that has sent nothing by now never will: the run ends with the
/// trace instead of waiting for the whole deadline
const FIRST_CALL_WITHIN: Duration = Duration::from_secs(40);

pub struct Measure {
    out: PathBuf,
    ui: Arc<dyn Thread>,
    app: AppHandle,
    reported: AtomicBool,
    /// a command or a sync request of the page reached the shell
    calls: AtomicUsize,
}

impl Measure {
    pub fn new(out: PathBuf, ui: Arc<dyn Thread>, app: AppHandle) -> Arc<Self> {
        let measure = Arc::new(Measure {
            out,
            ui,
            app,
            reported: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        // a page that never loads must not hang the runner
        let watchdog = measure.clone();
        std::thread::spawn(move || {
            std::thread::sleep(FIRST_CALL_WITHIN);
            if watchdog.calls.load(Ordering::Acquire) == 0 {
                watchdog.stalled(watchdog.silence());
                return;
            }
            std::thread::sleep(DEADLINE - FIRST_CALL_WITHIN);
            watchdog.stalled(format!(
                "no report within {} s; {} calls reached the shell (see trace for the last one)",
                DEADLINE.as_secs(),
                watchdog.calls.load(Ordering::Acquire)
            ));
        });
        measure
    }

    /// A command or a sync request of the page reached the shell
    pub fn note_call(&self) {
        self.calls.fetch_add(1, Ordering::AcqRel);
    }

    /// Why no call arrived in time. The test page opens only once the engine host is ready, so a
    /// host that never was is the likelier reason than the bridge of a page that was never opened.
    fn silence(&self) -> String {
        if let Some(waiting) = self
            .app
            .try_state::<Arc<crate::engine_host::EngineHost>>()
            .and_then(|engine| engine.waiting_for())
        {
            return format!(
                "the engine host was not ready within {} s, so the test page was never opened: \
                 {waiting}",
                FIRST_CALL_WITHIN.as_secs()
            );
        }
        format!(
            "the page sent nothing to the shell within {} s: no command, no sync request. \
             The preload did not run, Tauri's invoke did not leave the page, or the page did not \
             load (see trace)",
            FIRST_CALL_WITHIN.as_secs()
        )
    }

    /// The run cannot finish: write what is known and end
    fn stalled(&self, why: String) {
        if self.reported.load(Ordering::Acquire) {
            return;
        }
        trace!("measure", "STALLED: {why}");
        self.finish(json!({ "error": why }), 3);
    }

    pub fn handles(&self, channel: &str) -> bool {
        channel.starts_with("measure:")
    }

    /// The facts the page cannot know
    fn environment() -> Value {
        json!({
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "shell": env!("CARGO_PKG_VERSION"),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        })
    }

    fn finish(&self, mut report: Value, code: i32) {
        self.reported.store(true, Ordering::Release);
        if let Value::Object(map) = &mut report {
            map.insert("environment".into(), Self::environment());
            map.insert("traceCounts".into(), json!(trace::counts()));
            map.insert("trace".into(), json!(trace::recent()));
        }
        let text = serde_json::to_string_pretty(&report).unwrap_or_default();
        if let Err(error) = std::fs::write(&self.out, format!("{text}\n")) {
            eprintln!("shell: measure: writing {}: {error}", self.out.display());
        } else {
            eprintln!("shell: measure: wrote {}", self.out.display());
        }
        self.app.exit(code);
    }

    /// One message of the test page; answers it as the dispatch would
    pub fn invoke(
        &self,
        ipc: &Ipc,
        view: ViewId,
        id: RequestId,
        channel: &str,
        args: Vec<IpcValue>,
        deliver: Box<dyn FnOnce(Reply) + Send>,
    ) {
        let first = args.into_iter().next().unwrap_or(IpcValue::Undefined);
        trace!("measure", "view {}: '{channel}' #{}", view.0, id.0);
        match channel {
            // through the core thread, as every handler's answer
            "measure:echo" => {
                ipc.core.post(Box::new(move || deliver(Ok(first))));
            }
            "measure:block" => {
                // answered first: the page times from the answer
                deliver(Ok(IpcValue::Undefined));
                let on_ui = matches!(&first, IpcValue::String(kind) if kind == "ui");
                let ui = self.ui.clone();
                ipc.core.post(Box::new(move || {
                    if on_ui {
                        run_on(ui.as_ref(), || std::thread::sleep(HOLD));
                    } else {
                        std::thread::sleep(HOLD);
                    }
                }));
            }
            "measure:report" => {
                let report = match &first {
                    IpcValue::String(text) => serde_json::from_str(text).unwrap_or_else(
                        |e| json!({ "error": format!("the report is not JSON: {e}") }),
                    ),
                    _ => json!({ "error": "the report is not a string" }),
                };
                deliver(Ok(IpcValue::Undefined));
                self.finish(report, 0);
            }
            other => deliver(Err(shell_contract::error::IpcError::no_handler(other))),
        }
    }
}

/// The prototype's echo (decision 0029): the page's bytes back as this command's own answer,
/// without the outbox. The page times it in the same run as `measure:echo`, as the baseline of
/// P10.3. Only `--measure-dialog` answers it.
#[tauri::command]
pub async fn measure_echo_raw(
    request: tauri::ipc::Request<'_>,
    ipc: tauri::State<'_, Ipc>,
) -> Result<tauri::ipc::Response, String> {
    if ipc.measure.is_none() {
        return Err("measure_echo_raw answers only in --measure-dialog".into());
    }
    ipc.note_call();
    match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(tauri::ipc::Response::new(bytes.clone())),
        tauri::ipc::InvokeBody::Json(_) => Err("measure_echo_raw takes a raw body".into()),
    }
}
