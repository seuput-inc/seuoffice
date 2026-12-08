//! `serde_json::Value` (what `main-core`'s `to_value` methods build) to the
//! shell's [`IpcValue`], and the `typeof` checks of the TypeScript handlers.

use shell_contract::value::IpcValue;
pub(super) use shell_ipc_common::value::from_serde as to_ipc;

/// `typeof v === 'string'`
pub(super) fn string(v: Option<&IpcValue>) -> Option<&str> {
    v.and_then(shell_ipc_common::value::as_str)
}

/// `typeof v === 'number'`
pub(super) fn number(v: Option<&IpcValue>) -> Option<f64> {
    v.and_then(shell_ipc_common::value::as_num)
}

/// `typeof v === 'number' && Number.isFinite(v)`
pub(super) fn finite(v: Option<&IpcValue>) -> Option<f64> {
    number(v).filter(|n| n.is_finite())
}

/// `Number.isInteger(v)`
pub(super) fn integer(v: Option<&IpcValue>) -> Option<f64> {
    finite(v).filter(|n| n.fract() == 0.0)
}
