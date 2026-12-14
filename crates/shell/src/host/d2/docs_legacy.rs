//! Convert on the native document worker without transferring the input to a webview.
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    doc_converter::convert(&bytes, now.as_secs_f64() * 1000.0)
        .map(|converted| converted.docx)
        .map_err(|code| format!("Cannot import this .doc file ({code})"))
}

pub(super) fn convert_recovery(
    bytes: Vec<u8>,
    receipt: shell_contract::ipc::RecoverySeedReceipt,
    receiver: shell_contract::ipc::NativeRequestOwner,
    cancel: shell_contract::runtime::CancelToken,
) -> Result<Vec<u8>, String> {
    use crate::ipc::native_owner::with_recovery_open_effect;
    let unavailable = || "The recovery document is no longer available.".to_owned();
    // Keep the receiver and cancellation checks on both sides of CPU-bound work.
    with_recovery_open_effect(&receipt, &receiver, &cancel, || ()).ok_or_else(unavailable)?;
    let result = convert(bytes);
    with_recovery_open_effect(&receipt, &receiver, &cancel, || result).ok_or_else(unavailable)?
}
