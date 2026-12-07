//! Stage 3 batch U: updates, install, crash and recovery. Registers a handler
//! for every channel whose spec in `shell_contract::CHANNELS` names batch U;
//! nothing else. The updater, the installer settings, single instance, file
//! association, opening from the command line and the crash watch are host
//! work in `crates/shell` and have no channels.

use shell_contract::ipc::{RegisterBatch, RegisterError, Registry};
use shell_contract::runtime::Services;
use shell_contract::{Batch, MainWindowHost};

pub mod launch_list;
#[cfg(feature = "probe")]
mod probe;
pub mod update_check;
pub mod update_window;

pub use update_check::{UpdaterControl, UpdaterControlHost};
pub use update_window::{UpdateWindowSpec, UpdateWindows, UpdateWindowsHost};

pub fn register(registry: &mut dyn Registry, services: &Services) -> Result<(), RegisterError> {
    let main_window: MainWindowHost = services.hosts.need(Batch::U)?;
    let windows: UpdateWindowsHost = services.hosts.need(Batch::U)?;
    let control: UpdaterControlHost = services.hosts.need(Batch::U)?;
    update_check::provide(&registry.provided(), control.clone());
    let window =
        update_window::UpdateWindow::new(services.events.clone(), windows, main_window.clone());
    update_window::register(registry, window)?;
    launch_list::register(registry, launch_list::LaunchList::new(main_window))?;
    control.started();
    #[cfg(feature = "probe")]
    probe::seed(&services.hosts);
    Ok(())
}

const _: RegisterBatch = register;

/// Inserts the fakes of this batch's hosts, answering from the case's
/// `hosts.u` value (Null when absent; tools/ipc-diff/README.md)
#[cfg(feature = "probe")]
pub fn probe_hosts(hosts: &mut shell_contract::Hosts, case: &serde_json::Value) {
    probe::hosts(hosts, case)
}

/// Runs what the updater does outside a channel call (`probe::trigger`
/// lists the names); false for a name that is not U's
#[cfg(feature = "probe")]
pub fn probe_trigger(
    name: &str,
    _view: shell_contract::ViewId,
    args: &serde_json::Value,
    services: &Services,
    _provided: &std::rc::Rc<shell_contract::Provided>,
    then: shell_contract::editors::Then<shell_contract::IpcValue>,
) -> bool {
    probe::trigger(name, args, services, then)
}

#[cfg(test)]
mod tests;
