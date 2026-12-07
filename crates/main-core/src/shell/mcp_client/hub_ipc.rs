//! `apps/shell/src/main/mcp-client/hub-ipc.ts`: the hub's two channels (user
//! MCP spec 5.1):
//!
//! - `mcp-tools:*` for every AI window (the editors and the home window): the
//!   list, calls, cancel, retry, "open in Settings". A call id belongs to the
//!   window that sent it, and the window's calls stop when it is destroyed.
//! - `mcp-servers:*` for Settings: answered only for the shell window, so an
//!   editor or the agent window cannot change a server or read its settings
//!   even by sending to the channel by name.
//!
//! `ipcMain.handle` stays in the TypeScript. Each method of [`McpHubIpc`] is
//! the body of one handler: `sender_id` is the id of the webContents that
//! asked, the other arguments are what the renderer sent (`None` is
//! `undefined`), and the answer is the value the handler returns (`None`
//! answers `undefined`, which Electron delivers to the renderer as such). A handler that awaits the hub answers [`IpcReply::Later`]
//! with the hub's [`Ticket`]; the hub keeps the state across the await (see
//! `hub`'s module doc), so there is no `begin`/`finish` pair: the caller drives
//! the hub's events and takes the answers with [`McpHubIpc::take_settled`].
//! `once('destroyed')` of a sender is [`McpHubIpc::sender_destroyed`], which
//! the adapter calls after [`McpHubIpcHost::watch_destroyed`] asked for it.
//! `hub.onChanged(...)` is [`McpHubIpc::on_changed`], which the caller runs for
//! each notice [`McpHubIpc::take_changed`] returns. The preload-bridge type
//! assertion (`McpToolsBridgeFitsSkill`) is a compile-time check in TypeScript
//! and has no counterpart.

use jscompat::{JsonValue, number_to_string};

use super::hub::{ChangedNotice, HubAnswer, HubResult, McpHub, Reply, Ticket};
use super::hub_input::{
    boolean_of, mcp_server_input_of, mcp_server_patch_of, paste_text_of, permission_of_input,
    plan_fingerprint_of, server_id_of, tool_name_of,
};
use crate::packages::electron_utils::mcp_tools_channels::{
    mcp_call_id_of, mcp_server_name_of, mcp_tool_call_request_of,
};
use crate::shell::mcp_servers_api::MCP_SERVERS_CHANNELS;

/// The window and Electron parts of `McpHubIpcDeps` and of the Electron objects
/// the handlers use
pub trait McpHubIpcHost {
    /// `deps.isSettingsSender(event.sender)`: the sender is the shell window
    fn is_settings_sender(&mut self, sender_id: f64) -> bool;
    /// `typeof sender.once === 'function'` and `sender.once('destroyed', ...)`: ask
    /// for [`McpHubIpc::sender_destroyed`] to be called when the window goes
    /// away; `false` when the sender cannot be watched
    fn watch_destroyed(&mut self, sender_id: f64) -> bool;
    /// `for (const win of deps.allWindows()) if (!win.isDestroyed()) win.send(MCP_TOOLS_CHANNELS.changed)`
    fn broadcast_tools_changed(&mut self);
    /// `deps.settingsWindow()` is open and not destroyed
    fn settings_window_open(&mut self) -> bool;
    /// `shell.send(MCP_SERVERS_CHANNELS.changed, view)` of the shell window
    fn send_settings_changed(&mut self, view: &JsonValue);
}

/// the value a handler returns once the hub answered: `None` is `undefined`
/// (the handler returns nothing, which Electron delivers to the renderer as
/// `undefined`), `Some(Null)` is a real `null`; `Err` is a rejection
pub type IpcValue = HubResult<Option<JsonValue>>;

/// What a handler does after its hub call
#[derive(Debug, Clone, PartialEq)]
pub enum IpcReply {
    /// the handler returns (or, for `Err`, rejects with) this now
    Now(IpcValue),
    /// the hub answers later: [`McpHubIpc::take_settled`] hands the value out
    Later(Ticket),
}

/// `answer` of a ticket the hub settled, as the handler returns it
pub fn answer_value(answer: HubAnswer) -> IpcValue {
    match answer {
        HubAnswer::Call(value) | HubAnswer::SignIn(value) => Ok(Some(value)),
        HubAnswer::Test(result) | HubAnswer::Remove(result) => result.map(Some),
        HubAnswer::StopAll => Ok(None),
    }
}

fn now(value: JsonValue) -> IpcReply {
    IpcReply::Now(Ok(Some(value)))
}

/// a handler that returns `undefined`
fn now_undefined() -> IpcReply {
    IpcReply::Now(Ok(None))
}

/// a handler that returns what a hub method that writes the store answered
fn now_result(result: HubResult<JsonValue>) -> IpcReply {
    IpcReply::Now(result.map(Some))
}

fn lift<T>(reply: Reply<T>, f: impl FnOnce(T) -> IpcValue) -> IpcReply {
    match reply {
        Reply::Now(value) => IpcReply::Now(f(value)),
        Reply::Later(ticket) => IpcReply::Later(ticket),
    }
}

fn ok_flag(ok: bool) -> JsonValue {
    jobj! { "ok" => ok }
}

/// `malformed`
fn malformed() -> JsonValue {
    jobj! { "ok" => false, "problem" => "invalid" }
}

/// `notSettings`
fn not_settings() -> JsonValue {
    jobj! { "ok" => false, "problem" => "invalid", "detail" => "sender" }
}

fn not_found_problem() -> JsonValue {
    jobj! { "ok" => false, "problem" => "not-found" }
}

/// `MCP_SETTINGS_CHANNEL_NAMES`: the settings channels by name, so tests can
/// check none is an AI window's
pub fn mcp_settings_channel_names() -> Vec<&'static str> {
    MCP_SERVERS_CHANNELS.iter().map(|(_, name)| *name).collect()
}

dto! {
    /// `registerMcpHubIpc(deps)`: the hub and the module's own state, `watched`, the
    /// windows whose going away is watched, so their calls end with them
    pub struct McpHubIpc<'h> { pub hub: McpHub<'h>, watched: Vec<f64> }
}

impl<'h> McpHubIpc<'h> {
    pub fn new(hub: McpHub<'h>) -> Self {
        McpHubIpc {
            hub,
            watched: Vec::new(),
        }
    }

    /// `caller(event)`: `String(event.sender.id)`
    fn caller(sender_id: f64) -> String {
        number_to_string(sender_id)
    }

    /// `watch(sender)`
    fn watch<X: McpHubIpcHost>(&mut self, host: &mut X, sender_id: f64) {
        if self.watched.contains(&sender_id) {
            return;
        }
        if host.watch_destroyed(sender_id) {
            self.watched.push(sender_id);
        }
    }

    /// the `destroyed` listener of a watched window
    pub fn sender_destroyed(&mut self, sender_id: f64) {
        self.watched.retain(|id| *id != sender_id);
        self.hub.cancel_caller(&Self::caller(sender_id));
    }

    /// The answers of the handlers that returned [`IpcReply::Later`], in the
    /// order the hub settled them
    pub fn take_settled(&mut self) -> Vec<(Ticket, IpcValue)> {
        self.hub
            .take_settled()
            .into_iter()
            .map(|(ticket, answer)| (ticket, answer_value(answer)))
            .collect()
    }

    /// the notices `hub.onChanged` told its listeners of during the step the caller
    /// drove (see `hub`'s module doc), in order; run [`Self::on_changed`] for each
    pub fn take_changed(&mut self) -> Vec<ChangedNotice> {
        self.hub.take_changed()
    }

    /// the listener `registerMcpHubIpc` gives `hub.onChanged`, for one notice: tell
    /// every window of a change, and the shell window with the settings view the
    /// listener read when the notice fired (`notice.view`)
    pub fn on_changed<X: McpHubIpcHost>(&mut self, host: &mut X, notice: &ChangedNotice) {
        host.broadcast_tools_changed();
        if host.settings_window_open() {
            host.send_settings_changed(&notice.view);
        }
    }

    // ---- every AI window ----

    /// `MCP_TOOLS_CHANNELS.list`
    pub fn tools_list(&mut self) -> JsonValue {
        JsonValue::Array(self.hub.editor_list())
    }

    /// `MCP_TOOLS_CHANNELS.call`
    pub fn tools_call<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        let Some(request) = mcp_tool_call_request_of(raw) else {
            return now(jobj! { "ok" => false, "error" => "The MCP call was malformed." });
        };
        self.watch(host, sender_id);
        lift(
            self.hub.call(
                &Self::caller(sender_id),
                &request.server,
                &request.tool,
                &JsonValue::Object(request.input),
                &request.call_id,
            ),
            |v| Ok(Some(v)),
        )
    }

    /// `MCP_TOOLS_CHANNELS.cancel`
    pub fn tools_cancel(&mut self, sender_id: f64, raw: Option<&JsonValue>) {
        if let Some(call_id) = mcp_call_id_of(raw) {
            self.hub.cancel(&Self::caller(sender_id), &call_id);
        }
    }

    /// `MCP_TOOLS_CHANNELS.retry`
    pub fn tools_retry(&mut self, raw: Option<&JsonValue>) -> JsonValue {
        match mcp_server_name_of(raw) {
            Some(name) => ok_flag(self.hub.retry_by_name(&name)),
            None => ok_flag(false),
        }
    }

    /// `MCP_TOOLS_CHANNELS.openSettings`
    pub fn tools_open_settings(&mut self, raw: Option<&JsonValue>) -> JsonValue {
        match mcp_server_name_of(raw) {
            Some(name) => ok_flag(self.hub.open_settings_by_name(&name)),
            None => ok_flag(false),
        }
    }

    // ---- Settings (the shell window only) ----

    fn settings_guard<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        refused: JsonValue,
        f: impl FnOnce(&mut McpHub) -> IpcReply,
    ) -> IpcReply {
        if host.is_settings_sender(sender_id) {
            f(&mut self.hub)
        } else {
            now(refused)
        }
    }

    fn settings_opt<X: McpHubIpcHost, T>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        refused: JsonValue,
        parsed: Option<T>,
        on_none: JsonValue,
        f: impl FnOnce(&mut McpHub, T) -> IpcReply,
    ) -> IpcReply {
        self.settings_guard(host, sender_id, refused, |hub| match parsed {
            Some(v) => f(hub, v),
            None => now(on_none),
        })
    }

    fn settings_id<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
        f: impl FnOnce(&mut McpHub, &str) -> IpcReply,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw),
            malformed(),
            |h, id| f(h, &id),
        )
    }

    /// `C.list`
    pub fn servers_list<X: McpHubIpcHost>(&mut self, host: &mut X, sender_id: f64) -> IpcReply {
        self.settings_guard(host, sender_id, JsonValue::Null, |h| now(h.settings_view()))
    }

    /// `C.parsePaste`
    pub fn servers_parse_paste<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            paste_text_of(raw),
            jobj! { "ok" => false, "error" => "unreadable" },
            |h, pasted| now(h.parse_paste(&pasted)),
        )
    }

    /// `C.add`
    pub fn servers_add<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            mcp_server_input_of(raw),
            malformed(),
            |h, input| now_result(h.add(&input)),
        )
    }

    /// `C.edit`
    pub fn servers_edit<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_patch: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw_id).zip(mcp_server_patch_of(raw_patch)),
            malformed(),
            |h, (id, patch)| now_result(h.edit(&id, &patch)),
        )
    }

    /// `C.remove`
    pub fn servers_remove<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| {
            lift(h.remove(id), |v| v.map(Some))
        })
    }

    /// `C.test`
    pub fn servers_test<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| {
            lift(h.test(id), |v| v.map(Some))
        })
    }

    /// `C.signIn`
    pub fn servers_sign_in<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        let not_found = jobj! { "ok" => false, "reason" => "not-found" };
        self.settings_opt(
            host,
            sender_id,
            not_found,
            server_id_of(raw),
            malformed(),
            |h, id| lift(h.sign_in(&id), |v| Ok(Some(v))),
        )
    }

    /// `C.cancelSignIn`
    pub fn servers_cancel_sign_in<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| {
            h.cancel_sign_in(id);
            now_undefined()
        })
    }

    /// `C.approveTool`
    pub fn servers_approve_tool<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_tool: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw_id).zip(tool_name_of(raw_tool)),
            malformed(),
            |h, (id, tool)| now_result(h.approve_tool(&id, &tool)),
        )
    }

    /// `C.approveInstructions`
    pub fn servers_approve_instructions<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| {
            now_result(h.approve_instructions(id))
        })
    }

    /// `C.approveLaunch`
    pub fn servers_approve_launch<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_fingerprint: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw_id).zip(plan_fingerprint_of(raw_fingerprint)),
            malformed(),
            |h, (id, fp)| now_result(h.approve_launch(&id, &fp)),
        )
    }

    /// `C.setToolPermission`
    pub fn servers_set_tool_permission<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_tool: Option<&JsonValue>,
        raw_permission: Option<&JsonValue>,
    ) -> IpcReply {
        let parsed = server_id_of(raw_id)
            .zip(tool_name_of(raw_tool))
            .zip(permission_of_input(raw_permission));
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            parsed,
            malformed(),
            |h, ((id, tool), perm)| now_result(h.set_tool_permission(&id, &tool, perm)),
        )
    }

    /// `C.setKeepResultsInside`
    pub fn servers_set_keep_results_inside<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_on: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw_id).zip(boolean_of(raw_on)),
            malformed(),
            |h, (id, on)| now_result(h.set_keep_results_inside(&id, on)),
        )
    }

    /// `C.setEnabled`
    pub fn servers_set_enabled<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_on: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_settings(),
            server_id_of(raw_id).zip(boolean_of(raw_on)),
            malformed(),
            |h, (id, on)| now_result(h.set_enabled(&id, on)),
        )
    }

    /// `C.markToolsSeen`
    pub fn servers_mark_tools_seen<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| {
            now_result(h.mark_tools_seen(id))
        })
    }

    /// `C.plannedLaunch`
    pub fn servers_planned_launch<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_found_problem(),
            server_id_of(raw),
            malformed(),
            |h, id| now(h.planned_launch(&id)),
        )
    }

    /// `C.answerRuntimeDownload`
    pub fn servers_answer_runtime_download<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw_id: Option<&JsonValue>,
        raw_download: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_opt(
            host,
            sender_id,
            not_found_problem(),
            server_id_of(raw_id).zip(boolean_of(raw_download)),
            not_found_problem(),
            |h, (id, dl)| now_result(h.answer_runtime_download(&id, dl)),
        )
    }

    /// `C.retry`
    pub fn servers_retry<X: McpHubIpcHost>(
        &mut self,
        host: &mut X,
        sender_id: f64,
        raw: Option<&JsonValue>,
    ) -> IpcReply {
        self.settings_id(host, sender_id, raw, |h, id| now(h.retry(id)))
    }
}
