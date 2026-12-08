//! Registering closures as handlers for batch M via `shell_ipc_common::route`.

use shell_contract::IpcValue;
use shell_contract::channels::Batch;
use shell_contract::ipc::{CallContext, RegisterError, Registry, Responder};
use shell_ipc_common::route;

pub use shell_ipc_common::value::thrown as error;

/// `ipcMain.handle` whose body awaits: it keeps the responder and answers
/// later, usually from a worker
pub fn invoke_later(
    registry: &mut dyn Registry,
    channel: &'static str,
    handler: impl Fn(&CallContext, Vec<IpcValue>, Responder) + 'static,
) -> Result<(), RegisterError> {
    route::register_invoke_later(registry, Batch::M, channel, handler)
}
