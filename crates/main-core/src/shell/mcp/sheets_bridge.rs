//! `apps/shell/src/main/mcp/sheets-bridge.ts`: the shell-main half of the MCP
//! to sheets-grid bridge, backed by the shared [`RendererBridge`] in
//! [`super::docs_bridge`].

use jscompat::{JsonValue, js_regex};

use super::docs_bridge::{BridgeSpec, RendererBridge, RendererBridgeHost, Settled, Submitted};
use super::tools::sheets_tools::SheetsCommandName;

pub const READY_TIMEOUT_MS: f64 = super::docs_bridge::READY_TIMEOUT_MS;
pub const COMMAND_TIMEOUT_MS: f64 = super::docs_bridge::COMMAND_TIMEOUT_MS;

/// What the sheets bridge does to the world.
pub trait SheetsBridgeHost {
    fn web_contents_alive(&mut self, wc_id: i64) -> bool;
    fn watch_destroyed(&mut self, wc_id: i64);
    fn send_command(
        &mut self,
        wc_id: i64,
        request_id: &str,
        command: SheetsCommandName,
        payload: Option<&JsonValue>,
    );
    fn set_timeout(&mut self, ms: f64) -> u64;
    fn clear_timeout(&mut self, timer: u64);
    fn settle(&mut self, op: u64, outcome: Settled);
    fn exists_sync(&mut self, path: &str) -> bool;
    fn authorize_save(&mut self, wc_id: i64, file_path: &str);
    fn abandon_blank_tab(&mut self, wc_id: i64);
}

impl<H: SheetsBridgeHost> RendererBridgeHost<SheetsCommandName> for H {
    fn web_contents_alive(&mut self, wc_id: i64) -> bool {
        SheetsBridgeHost::web_contents_alive(self, wc_id)
    }
    fn watch_destroyed(&mut self, wc_id: i64) {
        SheetsBridgeHost::watch_destroyed(self, wc_id)
    }
    fn send_command(
        &mut self,
        wc_id: i64,
        request_id: &str,
        command: SheetsCommandName,
        payload: Option<&JsonValue>,
    ) {
        SheetsBridgeHost::send_command(self, wc_id, request_id, command, payload)
    }
    fn set_timeout(&mut self, ms: f64) -> u64 {
        SheetsBridgeHost::set_timeout(self, ms)
    }
    fn clear_timeout(&mut self, timer: u64) {
        SheetsBridgeHost::clear_timeout(self, timer)
    }
    fn settle(&mut self, op: u64, outcome: Settled) {
        SheetsBridgeHost::settle(self, op, outcome)
    }
    fn exists_sync(&mut self, path: &str) -> bool {
        SheetsBridgeHost::exists_sync(self, path)
    }
    fn authorize_save(&mut self, wc_id: i64, file_path: &str) {
        SheetsBridgeHost::authorize_save(self, wc_id, file_path)
    }
    fn abandon_blank_tab(&mut self, wc_id: i64) {
        SheetsBridgeHost::abandon_blank_tab(self, wc_id)
    }
}

/// the module state of `sheets-bridge.ts`
pub struct SheetsBridge<H: SheetsBridgeHost>(RendererBridge<SheetsCommandName, H>);

impl<H: SheetsBridgeHost> SheetsBridge<H> {
    pub fn new(host: H) -> Self {
        Self(RendererBridge::new(
            host,
            BridgeSpec {
                noun: "spreadsheet",
                save_command: SheetsCommandName::SaveSheet,
                save_name: "save_sheet",
                normalize_save_path: |requested| {
                    if js_regex!(r"\.xlsx$", "i").test(&requested) {
                        requested
                    } else {
                        format!("{requested}.xlsx")
                    }
                },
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
        command: SheetsCommandName,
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
