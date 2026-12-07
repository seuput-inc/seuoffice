//! Fakes for the tests of the MCP port: the core thread is the test's own
//! thread (jobs posted to it run while the test [pumps](Rig::pump_until), so
//! what an actor posts back is seen where the port lives), views a test
//! destroys on demand, an MCP server behind [`McpNet`], and the hosts of the
//! shell entry.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use jscompat::JsonValue;
use main_core::packages::i18n::Lang;
use main_core::packages::mcp_sdk::client::OutputCheck;
use main_core::packages::mcp_sdk::client::net::{FetchError, FetchInit, Headers};
use shell_contract::hosts::{Hosts, MainWindowHost, OsShellHost};
use shell_contract::ipc::{CallContext, Reply, Responder, Sender, Target};
use shell_contract::runtime::{CancelToken, Services};
use shell_contract::{IpcValue, Surface, ViewId, WindowId};

use super::net::{McpNet, McpShell, NetBody, NetResponse};
use super::{McpNetHost, McpSafeStorage, McpShellHost};
use crate::shell_ai_prefs::ShellUiHost;
pub use crate::testkit::{
    BackgroundWorkers, CondvarQueue as TestCore, FakeEvents as Events, FakeMainWindow as Window,
    FakeOsShell as Os, FakeSafeStorage as Storage, FakeShellUi as Ui, FakeViews, SubPaths,
    capture_reply, temp_dir,
};

pub struct Rig {
    pub services: Services,
    pub core: Arc<TestCore>,
    pub dir: PathBuf,
    events: Arc<Events>,
    views: Arc<FakeViews>,
}

impl Rig {
    pub fn new(views: &[u32]) -> Rig {
        Rig::with_hosts(views, |_| {})
    }

    pub fn with_hosts(views: &[u32], hosts: impl FnOnce(&mut Hosts)) -> Rig {
        let dir = temp_dir("shell-a-mcp", "rig");
        std::fs::create_dir_all(dir.join("userData")).unwrap();
        std::fs::create_dir_all(dir.join("temp")).unwrap();
        let core = Arc::new(TestCore::current_thread());
        let events = Arc::new(Events::untracked());
        let test_views = Arc::new(FakeViews::default());
        for &view in views {
            test_views.add(ViewId(view), WindowId(1), Surface::Docs);
        }
        let mut table = Hosts::default();
        hosts(&mut table);
        let services = shell_contract::hosts::synthetic::SyntheticOwnedEffects::install(Services {
            ui: core.clone(),
            core: core.clone(),
            workers: Arc::new(BackgroundWorkers),
            events: events.clone(),
            views: test_views.clone(),
            paths: Arc::new(SubPaths::temp_user_data(dir.clone())),
            hosts: Arc::new(table),
        });
        Rig {
            services,
            core,
            dir,
            events,
            views: test_views,
        }
    }

    /// The events emitted since the last call
    pub fn events(&self) -> Vec<(Target, &'static str, Vec<IpcValue>)> {
        self.events.take()
    }

    pub fn responder(&self) -> (Responder, Arc<Mutex<Option<Reply>>>) {
        capture_reply()
    }

    /// A view goes away: the listeners the ports gave `Views::on_destroyed` run
    pub fn destroy_view(&self, view: u32) {
        self.views.destroy(ViewId(view));
    }

    pub fn pump_until(&self, ms: u64, until: impl FnMut() -> bool) -> bool {
        self.core.pump_until(ms, until)
    }
}

pub fn call_cx(sender: Sender) -> CallContext {
    CallContext {
        sender,
        request: None,
        cancel: CancelToken::default(),
        native: None,
    }
}

pub use crate::testkit::{obj, s};

// ---- the shell entry's hosts ------------------------------------------------

pub struct Shell;

impl McpShell for Shell {
    fn lang(&self) -> Lang {
        Lang::En
    }

    fn app_version(&self) -> String {
        "9.9.9".to_owned()
    }
}

// ---- an MCP server behind the network ------------------------------------------

struct Once(Option<Vec<u8>>);

impl NetBody for Once {
    fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        Ok(self.0.take())
    }
}

/// A streamable HTTP MCP server with the given tools (name, description); it
/// remembers the methods it was asked
pub struct ServerNet {
    pub tools: Vec<(String, String)>,
    pub seen: Mutex<Vec<String>>,
}

impl ServerNet {
    pub fn new(tools: &[(&str, &str)]) -> Arc<ServerNet> {
        Arc::new(ServerNet {
            tools: tools
                .iter()
                .map(|(n, d)| (n.to_string(), d.to_string()))
                .collect(),
            seen: Mutex::default(),
        })
    }

    fn json(status: u16, headers: &[(&str, &str)], body: serde_json::Value) -> NetResponse {
        let mut h = Headers::new();
        h.set("content-type", "application/json");
        for (k, v) in headers {
            h.set(k, v);
        }
        NetResponse {
            status,
            status_text: String::new(),
            headers: h,
            url: String::new(),
            redirected: false,
            opaque_redirect: false,
            body: Some(Box::new(Once(Some(serde_json::to_vec(&body).unwrap())))),
        }
    }

    fn empty(status: u16) -> NetResponse {
        NetResponse {
            status,
            status_text: String::new(),
            headers: Headers::new(),
            url: String::new(),
            redirected: false,
            opaque_redirect: false,
            body: None,
        }
    }
}

impl McpNet for ServerNet {
    fn fetch(
        &self,
        _url: &str,
        init: &FetchInit,
        _limit: Option<f64>,
    ) -> Result<NetResponse, FetchError> {
        match init.method.as_deref().unwrap_or("GET") {
            "POST" => {
                let body: serde_json::Value =
                    serde_json::from_str(init.body.as_deref().unwrap_or("{}")).unwrap();
                let method = body["method"].as_str().unwrap_or("").to_owned();
                self.seen.lock().unwrap().push(method.clone());
                let id = body["id"].clone();
                let result = match method.as_str() {
                    "initialize" => serde_json::json!({
                        "protocolVersion": body["params"]["protocolVersion"],
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "fake", "version": "1"},
                        "instructions": "Use the fake tools."
                    }),
                    "tools/list" => serde_json::json!({
                        "tools": self.tools.iter().map(|(n, d)| serde_json::json!({
                            "name": n,
                            "description": d,
                            "inputSchema": {"type": "object", "properties": {}}
                        })).collect::<Vec<_>>()
                    }),
                    "tools/call" => serde_json::json!({
                        "content": [{"type": "text", "text": format!("called {}", body["params"]["name"].as_str().unwrap_or(""))}]
                    }),
                    _ => return Ok(ServerNet::empty(202)),
                };
                let session = [("mcp-session-id", "session-1")];
                Ok(ServerNet::json(
                    200,
                    if method == "initialize" {
                        &session
                    } else {
                        &[]
                    },
                    serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result}),
                ))
            }
            "DELETE" => Ok(ServerNet::empty(200)),
            _ => Ok(ServerNet::empty(405)),
        }
    }

    fn compile_output_schema(&self, _schema: &JsonValue) -> Result<u64, String> {
        Ok(1)
    }

    fn validate_output(&self, _validator: u64, _value: &JsonValue) -> OutputCheck {
        OutputCheck::Valid
    }
}

/// Every host the hub port needs, on a rig: the shell window is `shell`
pub fn hub_hosts(
    net: Arc<dyn McpNet>,
    shell: Option<u32>,
) -> (impl FnOnce(&mut Hosts), Arc<Os>, Arc<Ui>) {
    let os = Arc::new(Os::default());
    let ui = Arc::new(Ui::new("en"));
    let (os_out, ui_out) = (os.clone(), ui.clone());
    let install = move |hosts: &mut Hosts| {
        hosts.insert::<McpNetHost>(net);
        hosts.insert::<McpShellHost>(Arc::new(Shell));
        hosts.insert::<OsShellHost>(os);
        hosts.insert::<MainWindowHost>(Arc::new(Window {
            view: Mutex::new(shell.map(ViewId)),
            window: Mutex::new(shell.map(|_| WindowId(1))),
        }));
        hosts.insert::<ShellUiHost>(ui);
        hosts.insert::<McpSafeStorage>(Arc::new(Storage::default()));
    };
    (install, os_out, ui_out)
}
