use main_core::packages::electron_utils::headless_export::HeadlessExportRequest;
use main_core::shell::headless_export::HeadlessExportProduct;
use shell_ipc_d2::hwp::{HEADLESS_TIMEOUT_MS, HwpEditors};

use crate::host::HostContext;

pub(crate) fn export_headless(
    _cx: &HostContext,
    input: &str,
    out: &str,
    format: &str,
    _request: &HeadlessExportRequest,
    operation: &shell_contract::ipc::NativeInvocationOperation,
    done: Box<dyn FnOnce(Result<Option<HeadlessExportProduct>, String>) + Send>,
) -> Result<(), String> {
    if format != "pdf" {
        return Err(format!("unsupported HWP export format: {format}"));
    }
    if !crate::headless::matches_export_selection(
        operation,
        shell_contract::Surface::Hwp,
        input,
        out,
        format,
        _request,
    ) {
        return Err("HWP headless request does not match its native invocation".into());
    }
    let mut done = Some(done);
    let mut started = false;
    let on_core = crate::host::w::on_core_local(|provided| {
        let Some(editors) = provided.all::<HwpEditors>().into_iter().next() else {
            return;
        };
        let Some(done) = done.take() else {
            return;
        };
        started = true;
        editors.export_hwp_pdf_headless_native(
            input,
            out,
            HEADLESS_TIMEOUT_MS,
            operation.clone(),
            Box::new(move |result| {
                done(result.map(|()| None).map_err(|error| error.message));
            }),
        );
    });
    if !on_core {
        return Err("HWP headless export requires the registered core thread".into());
    }
    if !started {
        return Err("HWP headless editor is not registered".into());
    }
    Ok(())
}
