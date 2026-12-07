//! `apps/shell/src/main/mcp/docs-bridge.ts`: the shell-main half of the
//! MCP to docs-editor bridge, plus the shared renderer-bridge state machine
//! reused by `sheets_bridge`.

use std::collections::HashSet;

use jscompat::JsonValue;

use super::tools::document_tools::McpEditorCommandName;

pub const READY_TIMEOUT_MS: f64 = 24_000.0;
pub const COMMAND_TIMEOUT_MS: f64 = 120_000.0;

/// How a promise settles: a value (`None` is `undefined`), or the message of
/// the `Error` it rejects with.
pub type Settled = Result<Option<JsonValue>, String>;

plain_enum! {
    /// What a call of the control gives back.
    #[derive(Debug, Clone, PartialEq)] pub enum Submitted { Resolved(Option<JsonValue>), Rejected(String), Pending(u64), }
}

/// Shared host operations for renderer-backed MCP editor bridges.
pub(super) trait RendererBridgeHost<C: Copy> {
    fn web_contents_alive(&mut self, wc_id: i64) -> bool;
    fn watch_destroyed(&mut self, wc_id: i64);
    fn send_command(
        &mut self,
        wc_id: i64,
        request_id: &str,
        command: C,
        payload: Option<&JsonValue>,
    );
    fn set_timeout(&mut self, ms: f64) -> u64;
    fn clear_timeout(&mut self, timer: u64);
    fn settle(&mut self, op: u64, outcome: Settled);
    fn exists_sync(&mut self, path: &str) -> bool;
    fn authorize_save(&mut self, wc_id: i64, file_path: &str);
    fn abandon_blank_tab(&mut self, wc_id: i64);
}

dto! {
    /// Static configuration differentiating docs and sheets renderer bridges.
    pub(super) struct BridgeSpec<C: Copy> { pub noun: &'static str, pub save_command: C, pub save_name: &'static str, pub normalize_save_path: fn(String) -> String }
    enum Then<C> { OpenBlank, RunCommand { command: C, payload: Option<JsonValue>, }, }
    struct ReadyWaiter<C> { op: u64, timer: u64, then: Then<C> }
    struct PendingCommand { op: u64, wc_id: i64, timer: u64 }
    enum Wait { Ready, Closed, Waiting, }
    pub(super) struct RendererBridge<C: Copy + PartialEq, H> { pub(super) host: H, spec: BridgeSpec<C>, ready_ids: HashSet<i64>, ready_waiters: Vec<(i64, Vec<ReadyWaiter<C>>)>, watched_ids: HashSet<i64>, pending: Vec<(String, PendingCommand)>, request_seq: u64, installed: bool, next_op: u64 }
}

impl<C: Copy + PartialEq, H: RendererBridgeHost<C>> RendererBridge<C, H> {
    pub(super) fn new(host: H, spec: BridgeSpec<C>) -> Self {
        Self {
            host,
            spec,
            ready_ids: HashSet::new(),
            ready_waiters: Vec::new(),
            watched_ids: HashSet::new(),
            pending: Vec::new(),
            request_seq: 0,
            installed: false,
            next_op: 0,
        }
    }

    fn closed_msg(&self) -> String {
        format!("the {} tab was closed", self.spec.noun)
    }

    pub(super) fn install(&mut self) -> bool {
        if self.installed {
            return false;
        }
        self.installed = true;
        true
    }

    fn take_waiters(&mut self, wc_id: i64) -> Vec<ReadyWaiter<C>> {
        match self.ready_waiters.iter().position(|(id, _)| *id == wc_id) {
            Some(at) => self.ready_waiters.remove(at).1,
            None => Vec::new(),
        }
    }

    fn mark_ready(&mut self, wc_id: i64) -> Vec<ReadyWaiter<C>> {
        self.ready_ids.insert(wc_id);
        let waiters = self.take_waiters(wc_id);
        for waiter in &waiters {
            self.host.clear_timeout(waiter.timer);
        }
        waiters
    }

    fn watch_destroyed(&mut self, wc_id: i64) {
        if self.watched_ids.contains(&wc_id) || !self.host.web_contents_alive(wc_id) {
            return;
        }
        self.watched_ids.insert(wc_id);
        self.host.watch_destroyed(wc_id);
    }

    pub(super) fn on_destroyed(&mut self, wc_id: i64) {
        if !self.watched_ids.remove(&wc_id) {
            return;
        }
        self.ready_ids.remove(&wc_id);
        let waiters = self.take_waiters(wc_id);
        for waiter in &waiters {
            self.host.clear_timeout(waiter.timer);
        }
        let mut commands = Vec::new();
        let mut kept = Vec::new();
        for (request_id, entry) in std::mem::take(&mut self.pending) {
            if entry.wc_id != wc_id {
                kept.push((request_id, entry));
                continue;
            }
            self.host.clear_timeout(entry.timer);
            commands.push(entry);
        }
        self.pending = kept;
        let closed = self.closed_msg();
        for waiter in waiters {
            self.fail_waiter(wc_id, waiter, closed.clone());
        }
        for entry in commands {
            self.host.settle(entry.op, Err(closed.clone()));
        }
    }

    fn fail_waiter(&mut self, wc_id: i64, waiter: ReadyWaiter<C>, message: String) {
        if matches!(waiter.then, Then::OpenBlank) {
            self.host.abandon_blank_tab(wc_id);
        }
        self.host.settle(waiter.op, Err(message));
    }

    fn resume_waiter(&mut self, wc_id: i64, waiter: ReadyWaiter<C>) {
        match waiter.then {
            Then::OpenBlank => {
                self.host
                    .settle(waiter.op, Ok(Some(JsonValue::Number(wc_id as f64))));
            }
            Then::RunCommand { command, payload } => {
                if let Err(message) = self.send(waiter.op, wc_id, command, payload) {
                    self.host.settle(waiter.op, Err(message));
                }
            }
        }
    }

    fn wait_for_ready(&mut self, op: u64, wc_id: i64, then: Then<C>) -> Wait {
        if self.ready_ids.contains(&wc_id) {
            return Wait::Ready;
        }
        if !self.host.web_contents_alive(wc_id) {
            return Wait::Closed;
        }
        self.watch_destroyed(wc_id);
        let timer = self.host.set_timeout(READY_TIMEOUT_MS);
        let waiter = ReadyWaiter { op, timer, then };
        match self.ready_waiters.iter_mut().find(|(id, _)| *id == wc_id) {
            Some((_, list)) => list.push(waiter),
            None => self.ready_waiters.push((wc_id, vec![waiter])),
        }
        Wait::Waiting
    }

    fn send(
        &mut self,
        op: u64,
        wc_id: i64,
        command: C,
        payload: Option<JsonValue>,
    ) -> Result<(), String> {
        if command == self.spec.save_command {
            let field = |key: &str| {
                payload
                    .as_ref()
                    .and_then(|p| p.get(key))
                    .map(|value| value.into_owned())
            };
            let Some(JsonValue::String(requested)) = field("path") else {
                return Err(format!("{} requires a path", self.spec.save_name));
            };
            let target = (self.spec.normalize_save_path)(requested);
            if self.host.exists_sync(&target) && field("overwrite") != Some(JsonValue::Bool(true)) {
                return Err(format!(
                    "file already exists: {target} (pass overwrite:true to replace it)"
                ));
            }
            self.host.authorize_save(wc_id, &target);
        }
        self.request_seq += 1;
        let request_id = format!("mcp-{}", self.request_seq);
        let timer = self.host.set_timeout(COMMAND_TIMEOUT_MS);
        self.pending
            .push((request_id.clone(), PendingCommand { op, wc_id, timer }));
        self.host
            .send_command(wc_id, &request_id, command, payload.as_ref());
        Ok(())
    }

    fn new_op(&mut self) -> u64 {
        let op = self.next_op;
        self.next_op += 1;
        op
    }

    pub(super) fn open_attached_tab(&mut self, opened: Result<i64, String>) -> Submitted {
        let wc_id = match opened {
            Ok(id) => id,
            Err(error) => return Submitted::Rejected(error),
        };
        let op = self.new_op();
        match self.wait_for_ready(op, wc_id, Then::OpenBlank) {
            Wait::Ready => Submitted::Resolved(Some(JsonValue::Number(wc_id as f64))),
            Wait::Closed => {
                self.host.abandon_blank_tab(wc_id);
                Submitted::Rejected(self.closed_msg())
            }
            Wait::Waiting => Submitted::Pending(op),
        }
    }

    pub(super) fn run_command(
        &mut self,
        wc_id: i64,
        command: C,
        payload: Option<&JsonValue>,
    ) -> Submitted {
        if !self.host.web_contents_alive(wc_id) {
            return Submitted::Rejected(format!("the target {} is no longer open", self.spec.noun));
        }
        let op = self.new_op();
        let then = Then::RunCommand {
            command,
            payload: payload.cloned(),
        };
        match self.wait_for_ready(op, wc_id, then) {
            Wait::Ready => match self.send(op, wc_id, command, payload.cloned()) {
                Ok(()) => Submitted::Pending(op),
                Err(message) => Submitted::Rejected(message),
            },
            Wait::Closed => Submitted::Rejected(self.closed_msg()),
            Wait::Waiting => Submitted::Pending(op),
        }
    }

    pub(super) fn on_ready(&mut self, sender_id: i64) {
        let waiters = self.mark_ready(sender_id);
        self.watch_destroyed(sender_id);
        for waiter in waiters {
            self.resume_waiter(sender_id, waiter);
        }
    }

    pub(super) fn on_result(&mut self, sender_id: i64, result: Option<&JsonValue>) {
        let Some(JsonValue::Object(payload)) = result else {
            return;
        };
        let Some(JsonValue::String(request_id)) = payload.get("requestId") else {
            return;
        };
        let Some(at) = self.pending.iter().position(|(id, _)| id == request_id) else {
            return;
        };
        if self.pending[at].1.wc_id != sender_id {
            return;
        }
        let (_, entry) = self.pending.remove(at);
        self.host.clear_timeout(entry.timer);
        let outcome = if payload.get("ok") == Some(&JsonValue::Bool(true)) {
            Ok(payload.get("result").cloned())
        } else {
            Err(match payload.get("error") {
                Some(JsonValue::String(error)) => error.clone(),
                _ => "command failed".to_owned(),
            })
        };
        self.host.settle(entry.op, outcome);
    }

    pub(super) fn on_timeout(&mut self, timer: u64) {
        let found = self
            .ready_waiters
            .iter()
            .enumerate()
            .find_map(|(at, (_, list))| {
                list.iter()
                    .position(|waiter| waiter.timer == timer)
                    .map(|index| (at, index))
            });
        if let Some((at, index)) = found {
            let wc_id = self.ready_waiters[at].0;
            let waiter = self.ready_waiters[at].1.remove(index);
            if self.ready_waiters[at].1.is_empty() {
                self.ready_waiters.remove(at);
            }
            self.fail_waiter(
                wc_id,
                waiter,
                format!(
                    "the {} did not become ready within {READY_TIMEOUT_MS}ms",
                    self.spec.noun
                ),
            );
            return;
        }
        if let Some(at) = self
            .pending
            .iter()
            .position(|(_, entry)| entry.timer == timer)
        {
            let (_, entry) = self.pending.remove(at);
            self.host.settle(
                entry.op,
                Err(format!(
                    "the {} command timed out after {COMMAND_TIMEOUT_MS}ms",
                    self.spec.noun
                )),
            );
        }
    }
}

/// What the docs bridge does to the world.
pub trait DocsBridgeHost {
    fn web_contents_alive(&mut self, wc_id: i64) -> bool;
    fn watch_destroyed(&mut self, wc_id: i64);
    fn send_command(
        &mut self,
        wc_id: i64,
        request_id: &str,
        command: McpEditorCommandName,
        payload: Option<&JsonValue>,
    );
    fn set_timeout(&mut self, ms: f64) -> u64;
    fn clear_timeout(&mut self, timer: u64);
    fn settle(&mut self, op: u64, outcome: Settled);
    fn exists_sync(&mut self, path: &str) -> bool;
    fn authorize_save(&mut self, wc_id: i64, file_path: &str);
    fn abandon_blank_tab(&mut self, wc_id: i64);
}

impl<H: DocsBridgeHost> RendererBridgeHost<McpEditorCommandName> for H {
    fn web_contents_alive(&mut self, wc_id: i64) -> bool {
        DocsBridgeHost::web_contents_alive(self, wc_id)
    }
    fn watch_destroyed(&mut self, wc_id: i64) {
        DocsBridgeHost::watch_destroyed(self, wc_id)
    }
    fn send_command(
        &mut self,
        wc_id: i64,
        request_id: &str,
        command: McpEditorCommandName,
        payload: Option<&JsonValue>,
    ) {
        DocsBridgeHost::send_command(self, wc_id, request_id, command, payload)
    }
    fn set_timeout(&mut self, ms: f64) -> u64 {
        DocsBridgeHost::set_timeout(self, ms)
    }
    fn clear_timeout(&mut self, timer: u64) {
        DocsBridgeHost::clear_timeout(self, timer)
    }
    fn settle(&mut self, op: u64, outcome: Settled) {
        DocsBridgeHost::settle(self, op, outcome)
    }
    fn exists_sync(&mut self, path: &str) -> bool {
        DocsBridgeHost::exists_sync(self, path)
    }
    fn authorize_save(&mut self, wc_id: i64, file_path: &str) {
        DocsBridgeHost::authorize_save(self, wc_id, file_path)
    }
    fn abandon_blank_tab(&mut self, wc_id: i64) {
        DocsBridgeHost::abandon_blank_tab(self, wc_id)
    }
}

/// the module state of `docs-bridge.ts`
pub struct DocsBridge<H: DocsBridgeHost>(RendererBridge<McpEditorCommandName, H>);

impl<H: DocsBridgeHost> DocsBridge<H> {
    pub fn new(host: H) -> Self {
        Self(RendererBridge::new(
            host,
            BridgeSpec {
                noun: "document",
                save_command: McpEditorCommandName::SaveDocument,
                save_name: "save_document",
                normalize_save_path: |p| p,
            },
        ))
    }
    pub fn host(&self) -> &H {
        &self.0.host
    }
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.0.host
    }
    pub fn install(&mut self) -> bool {
        self.0.install()
    }
    pub fn on_destroyed(&mut self, wc_id: i64) {
        self.0.on_destroyed(wc_id);
    }
    pub fn open_attached_tab(&mut self, opened: Result<i64, String>) -> Submitted {
        self.0.open_attached_tab(opened)
    }
    pub fn run_command(
        &mut self,
        wc_id: i64,
        command: McpEditorCommandName,
        payload: Option<&JsonValue>,
    ) -> Submitted {
        self.0.run_command(wc_id, command, payload)
    }
    pub fn on_ready(&mut self, sender_id: i64) {
        self.0.on_ready(sender_id);
    }
    pub fn on_result(&mut self, sender_id: i64, result: Option<&JsonValue>) {
        self.0.on_result(sender_id, result);
    }
    pub fn on_timeout(&mut self, timer: u64) {
        self.0.on_timeout(timer);
    }
}
