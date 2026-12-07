//! What the four apps share beyond the contract's hosts: the UI language,
//! `app.getPath`, Electron's `dialog` over the shell's [`Dialogs`] host,
//! shared dialog-memory/save-dir state, and view lifecycle hooks.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use main_core::packages::electron_utils::default_save_dir::SaveDirState;
use main_core::packages::electron_utils::dialog_memory::DialogMemory;
use main_core::packages::i18n::Lang;
use shell_contract::ipc::RegisterError;
use shell_contract::runtime::Services;
use shell_contract::{Batch, ViewId};

pub use shell_ipc_common::adapters::{HostDialog, Paths, file_dialog, path_string};
pub use shell_ipc_common::core::NativeTerminalRegistration;

type GoneListener = Rc<dyn Fn(ViewId)>;

thread_local! {
    static GONE: RefCell<Vec<GoneListener>> = const { RefCell::new(Vec::new()) };
}

/// `webContents.once('destroyed', ...)` for non-`Send` core-thread state.
pub fn on_view_gone(services: &Services, listener: impl Fn(ViewId) + 'static) {
    let slot = GONE.with(|gone| {
        let mut gone = gone.borrow_mut();
        gone.push(Rc::new(listener));
        gone.len() - 1
    });
    services.views.on_destroyed(Box::new(move |view| {
        let listener = GONE.with(|gone| gone.borrow().get(slot).cloned());
        if let Some(listener) = listener {
            listener(view)
        }
    }));
}

/// Subscribe on core before the original browser is constructed. Disposal
/// unregisters the listener; queued observations retain their native receipt.
pub fn on_native_view_terminal(
    services: &Services,
    listener: impl Fn(shell_contract::runtime::NativeViewTerminal) -> Result<(), String> + 'static,
) -> Result<NativeTerminalRegistration, RegisterError> {
    shell_ipc_common::core::on_native_view_terminal(services, Batch::D1, listener)
}

/// `getUiLang()` of `@seuoffice/i18n`: the app-wide UI language, which batch
/// M keeps. The shell inserts it as a [`LocaleHost`].
pub trait Locale: Send + Sync {
    fn ui_lang(&self) -> Lang;
}

pub type LocaleHost = Arc<dyn Locale>;

/// The one process-wide state of `main-core`'s recovery store shared across batches.
pub type RecoveryStateHost =
    Arc<Mutex<main_core::packages::electron_utils::recovery_store::SharedRecoveryState>>;

/// Process-wide dialog memory and default save directory state.
#[derive(Clone, Debug)]
pub struct Shared {
    pub dialog_memory: Arc<Mutex<DialogMemory>>,
    pub save_dir: Arc<Mutex<SaveDirState>>,
}

impl Shared {
    pub fn need(hosts: &shell_contract::Hosts) -> Result<Arc<Shared>, RegisterError> {
        Ok(Arc::new(Shared {
            dialog_memory: hosts.need::<Arc<Mutex<DialogMemory>>>(Batch::D1)?,
            save_dir: hosts.need::<Arc<Mutex<SaveDirState>>>(Batch::D1)?,
        }))
    }
}
