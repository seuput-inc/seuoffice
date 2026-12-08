//! Re-exports of `main-core`'s Electron-shaped dialog, message-box, and path adapters
//! from `shell_ipc_common::adapters`.

pub(crate) use shell_ipc_common::adapters::{
    HostDialog, HostMessageBox, Parent, Paths, file_dialog, picked_path,
};
