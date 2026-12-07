//! The fakes of the Markdown editor's hosts, for unit tests and ipc-probe.
//! The TypeScript side of tools/ipc-diff (groups/d2/markdown-fakes.ts)
//! answers the same case keys and writes the same log lines.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use main_core::markdown::image_host::{FetchFailure, FetchInit, FetchResponse, ResponseHeaders};
use main_core::packages::electron_utils::print_window::{JsError, RendererAnswer, RendererCall};
use main_core::packages::electron_utils::safe_remote_url::{Fetcher, Resolver, Response};
use serde_json::{Value, json};
use shell_contract::ViewId;

use super::{MarkdownEngine, MarkdownPrintWindow, MarkdownShell};
use crate::html::fake::{Answers, NoNetwork, ProbeLog, file_text, hex, odt_answer};
use crate::html::odt_export::OdtConversion;

/// A hidden print window that answers `print_pdf`'s bytes and logs the page
struct FakeWindow {
    fake: Arc<Answers>,
    page: Option<PathBuf>,
}

impl MarkdownPrintWindow for FakeWindow {
    fn call(&mut self, call: RendererCall, answer: Box<dyn FnOnce(RendererAnswer) + Send>) {
        match call {
            RendererCall::LoadFile { path } => {
                self.page = Some(path.into());
                answer(RendererAnswer::Loaded(Ok(())))
            }
            RendererCall::PrintToPdf { .. } => {
                let page = self.page.as_deref().map(file_text).unwrap_or_default();
                self.fake.log(json!(["printToPDF", page]));
                answer(RendererAnswer::Pdf(
                    self.fake
                        .bytes("print_pdf", "", b"%PDF")
                        .map_err(JsError::plain),
                ))
            }
            // the markdown PDF job loads and prints, nothing else
            other => answer(RendererAnswer::Loaded(Err(JsError::plain(format!(
                "the print window does not carry out {other:?}"
            ))))),
        }
    }
    fn destroy(&mut self) -> Result<(), JsError> {
        Ok(())
    }
}

/// The Markdown editor's engine and shell hooks in one fake. Case keys, the
/// default in brackets; log lines in parentheses:
/// - engines: `print_pdf` [`"%PDF"`; `{ "error": text }` fails]
///   (`["printToPDF", text of the page]`), `docx_to_odt`
///   [`{ "odt": "ODT", "report": [] }`] (`["docxToOdt", hex]`),
///   `upload_fetch` [a failed request; `{ "status": n, "text": body }`
///   answers] (`["fetch", method]`), `net.fetch` always fails
///   (`["net.fetch", url]`); the network always fails.
/// - process state: `is_headless` [false], `ui_lang` [`"en"`], `now` [the
///   clock], `open_elsewhere` [paths open in another pane: none].
/// - hooks the shell may not set (absent: not called): `open_generated_path`
///   (`["openGeneratedPath", path]`), `new_document_dir`
///   (`["newDocumentDir", view]`), `write_new_document`
///   (`["writeNewDocument", view, name]`).
/// - always called: `["fileSavedHook", view, path]`,
///   `["docxExportedHook", path]`, `["webContents.reload", view]`.
/// - `randomUUID()` of the image exports counts: the n-th id starts with n in
///   six digits (`000001aa-0000-4000-8000-000000000000`), which `mkdtemp`'s
///   suffix takes.
pub(crate) struct FakeMarkdown {
    pub answers: Arc<Answers>,
    ids: AtomicU32,
}

impl FakeMarkdown {
    pub(crate) fn new(case: &Value, probe: Option<ProbeLog>) -> Self {
        FakeMarkdown {
            answers: Arc::new(Answers::new(case, probe)),
            ids: AtomicU32::new(0),
        }
    }
}

impl MarkdownEngine for FakeMarkdown {
    fn print_window(&self) -> Box<dyn MarkdownPrintWindow> {
        Box::new(FakeWindow {
            fake: Arc::clone(&self.answers),
            page: None,
        })
    }
    fn print_window_owned(
        &self,
        _origin: &shell_contract::ipc::NativeRequestOwner,
        _destination: &shell_contract::ipc::NativeRequestOwner,
        cancel: &shell_contract::runtime::CancelToken,
        pending: &shell_contract::runtime::CancelToken,
    ) -> Result<Box<dyn MarkdownPrintWindow>, String> {
        if cancel.is_cancelled() || pending.is_cancelled() {
            return Err("The export was cancelled".into());
        }
        Ok(self.print_window())
    }
    fn print_window_native(
        &self,
        binding: &shell_contract::ipc::NativeExistingDocumentBinding,
        _participants: &[shell_contract::ipc::NativeRequestOwner],
        cancel: &shell_contract::runtime::CancelToken,
        pending: &shell_contract::runtime::CancelToken,
        additional: &[shell_contract::runtime::CancelToken],
    ) -> Result<Box<dyn MarkdownPrintWindow>, String> {
        if cancel.is_cancelled()
            || pending.is_cancelled()
            || additional.iter().any(|token| token.is_cancelled())
            || binding.operation().cancel().is_cancelled()
            || binding.operation().shutdown().is_cancelled()
        {
            return Err("The export was cancelled".into());
        }
        Ok(self.print_window())
    }
    fn print_window_invocation(
        &self,
        document: &shell_contract::ipc::NativeInvocationDocument,
        _owner: &shell_contract::ipc::NativeRequestOwner,
        cancel: &shell_contract::runtime::CancelToken,
        pending: &shell_contract::runtime::CancelToken,
    ) -> Result<Box<dyn MarkdownPrintWindow>, String> {
        if cancel.is_cancelled()
            || pending.is_cancelled()
            || document.operation().cancel().is_cancelled()
            || document.operation().shutdown().is_cancelled()
        {
            return Err("The export was cancelled".into());
        }
        Ok(self.print_window())
    }
    fn docx_to_odt_cancellable(
        &self,
        docx: Vec<u8>,
        cancel: &shell_contract::runtime::CancelToken,
    ) -> Result<OdtConversion, String> {
        if cancel.is_cancelled() {
            return Err("The export was cancelled".into());
        }
        let converted = self.docx_to_odt(docx);
        if cancel.is_cancelled() {
            return Err("The export was cancelled".into());
        }
        converted
    }
    fn docx_to_odt(&self, docx: Vec<u8>) -> Result<OdtConversion, String> {
        self.answers.log(json!(["docxToOdt", hex(&docx)]));
        odt_answer(
            self.answers
                .answer("docx_to_odt", String::from_utf8_lossy(&docx)),
        )
    }
    fn resolver(&self) -> Box<dyn Resolver + Send> {
        Box::new(NoNetwork)
    }
    fn fetcher(&self) -> Box<dyn Fetcher + Send> {
        Box::new(NoNetwork)
    }
    fn net_fetch(
        &self,
        _view: ViewId,
        url: &str,
        _cancel: &shell_contract::runtime::CancelToken,
    ) -> Result<Box<dyn Response>, String> {
        self.answers.answer("net_fetch", url);
        self.answers.log(json!(["net.fetch", url]));
        Err("TypeError: Failed to fetch".into())
    }
    fn upload_fetch(&self, url: &str, init: &FetchInit<'_>) -> Result<FetchResponse, FetchFailure> {
        self.answers.log(json!(["fetch", init.method]));
        match self.answers.answer("upload_fetch", url) {
            Some(Value::Object(o)) => {
                let status = o.get("status").and_then(Value::as_f64).unwrap_or(200.0);
                Ok(FetchResponse {
                    ok: (200.0..300.0).contains(&status),
                    status,
                    opaque_redirect: false,
                    headers: ResponseHeaders::Get {
                        location: None,
                        content_length: None,
                    },
                    text: Some(Ok(o
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned())),
                })
            }
            _ => Err(FetchFailure::Error("fetch failed".into())),
        }
    }
}

impl MarkdownShell for FakeMarkdown {
    crate::html::fake::fake_text_shell_methods!();
    fn docx_exported(&self, path: &Path) {
        self.answers.answer("docx_exported", path.display());
        self.answers
            .log(json!(["docxExportedHook", path.to_string_lossy()]));
    }
    fn prepare_generated_output(
        &self,
        output: shell_contract::ipc::SavedPublication,
        input: Option<shell_contract::ipc::NativeSavedInput>,
        kind: &'static str,
        participants: Vec<shell_contract::ipc::NativeRequestOwner>,
        cancel: shell_contract::runtime::CancelToken,
        pending: shell_contract::runtime::CancelToken,
        additional: Vec<shell_contract::runtime::CancelToken>,
        effects: shell_contract::hosts::OwnedEffectsHost,
        _accepted: shell_contract::hosts::PdfReloadAccepted,
        _wake: shell_contract::hosts::GeneratedPathWake,
    ) -> Result<Box<dyn shell_contract::hosts::PreparedGeneratedPath>, String> {
        if input
            .as_ref()
            .is_some_and(|input| !input.output().same_publication(&output))
        {
            return Err("The synthetic saved input does not match the publication".into());
        }
        let answers = self.answers.clone();
        Ok(crate::docs::hosts::fake_generated::scripted_open(
            output,
            participants,
            cancel,
            pending,
            additional,
            effects,
            move |path| {
                Ok(match kind {
                    "pdf" => {
                        answers.has("open_generated_path") && {
                            answers.log(json!(["openGeneratedPath", path]));
                            answers.bool("open_generated_path", path, false)
                        }
                    }
                    "docx" | "odt" => {
                        answers.answer("docx_exported", path);
                        answers.log(json!(["docxExportedHook", path]));
                        true
                    }
                    _ => false,
                })
            },
        ))
    }
    fn random_uuid(&self) -> String {
        let n = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{n:06}aa-0000-4000-8000-000000000000")
    }
}
