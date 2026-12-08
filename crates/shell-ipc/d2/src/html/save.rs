//! `html:save`, the image channels and the exports of `html-main.ts`
//! (`resolveSaveTarget`, `saveIntoProject`, `writeHtmlPdf/Docx/Odt`,
//! `renderPrintPdf`, `renderHtmlDocx`, `exportFileName`).
//!
//! Request-owned saves and exports stage filesystem work off core and retain
//! separate initiating-request and destination-document authority through completion.

mod headless;
mod owned;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use jscompat::node_path::host::{dirname, extname, join, resolve};
use main_core::html::asset_lifecycle::{
    copy_image_into_owned_assets, pending_owned_assets_for_document,
    resolve_safe_relative_image_path, write_image_into_owned_assets,
};
use main_core::html::asset_mime::{ASSET_SNIFF_BYTES, editable_image_mime};
use main_core::html::marked_html::{
    MarkedExportChoice, MarkedExportPlan, MarksLeft, plan_marked_export,
};
use main_core::html::preview_document::{asset_base_href, build_preview_document};
use main_core::html::single_file_html::{
    inline_images_for_single_file, single_file_export_base_name,
};
use main_core::packages::electron_utils::fetch_image_bytes::fetch_image_bytes;
use shell_contract::hosts::OsShellHost;
use shell_contract::ipc::{RegisterError, Responder};
use shell_contract::runtime::{CancelToken, Services};
use shell_contract::{IpcValue, ViewId};

use super::odt_export::{
    MarkedFormat, OdtConversion, marked_export_box, marked_export_clears, marked_export_refusal,
    odt_filter_name, odt_report_box,
};
use super::text_doc::{
    OwnedSave, canceled, dialog_options, export_name, failure, file_name_base, js_string, saved_at,
    saved_ok, tr,
};
use super::{HtmlEditors, HtmlEngineHost};
use crate::kit::{self, Entry, IntoIpc, field, obj};

/// A renderer that never yields must not strand the export (`HTML_EXPORT_TIMEOUT_MS`)
pub(crate) const HTML_EXPORT_TIMEOUT: Duration = Duration::from_millis(180_000);

/// the picture formats the editor authors (the DOCX export can keep them)
const EDITABLE_IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "gif"];

type Reply = Box<dyn FnOnce(IpcValue)>;

/// The export steps with what they reach
pub(super) struct Exporter {
    e: Rc<HtmlEditors>,
    engine: HtmlEngineHost,
    os: OsShellHost,
    services: Services,
}

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Exporter {
    fn lang(&self) -> String {
        self.e.docs.lang()
    }

    fn untitled(&self) -> String {
        tr(&self.lang(), "Untitled", "제목 없음")
    }

    /// `exportFileName(suggested)`
    fn export_file_name(&self, suggested: &IpcValue) -> String {
        export_name(suggested, &self.untitled())
    }

    /// a fresh work folder under the OS temp folder (`mkdtemp(join(tmpdir(), prefix))`)
    fn work_dir(&self, prefix: &str) -> Result<String, String> {
        let temp = std::env::temp_dir();
        main_core::node_fs::mkdtemp_random(&join(&[&temp.to_string_lossy(), prefix]))
            .map_err(|e| e.message)
    }

    /// `openExportedPdf(path)`: a PDF tab in the shell, else the folder
    fn open_exported_pdf(&self, path: &str) {
        if self.e.docs.is_headless() {
            return;
        }
        if self.e.shell.open_generated_path(Path::new(path)) {
            return;
        }
        self.os.show_item_in_folder(Path::new(path))
    }

    /// `openExportedDocx(path)`: the shell's docs tab, else the folder
    fn open_exported_docx(&self, path: &str) {
        if self.e.docs.is_headless() {
            return;
        }
        if self.e.shell.docx_exported(Path::new(path)) {
            return;
        }
        self.os.show_item_in_folder(Path::new(path))
    }

    /// the page as the preview shows it, written into `work_dir`
    fn preview_file(
        html: &str,
        doc_path: Option<&str>,
        work_dir: &str,
        name: &str,
    ) -> Result<PathBuf, String> {
        let base = doc_path.map(|p| asset_base_href(&dirname(p)));
        let path = PathBuf::from(join(&[work_dir, name]));
        std::fs::write(&path, build_preview_document(html, base.as_deref())).map_err(message)?;
        Ok(path)
    }

    /// `writeHtmlPdf(html, docPath, target)`
    fn write_pdf(
        self: &Rc<Self>,
        view: ViewId,
        cancel: CancelToken,
        html: String,
        doc_path: Option<String>,
        target: String,
        then: Reply,
    ) {
        let engine = self.engine.clone();
        let me = Rc::clone(self);
        let to = target.clone();
        kit::on_worker(
            &self.services,
            move || -> Result<(), String> {
                let pdf = engine.print_pdf(view, &html, doc_path.as_deref(), &cancel)?;
                if cancel.is_cancelled() {
                    return Err("The export was cancelled".into());
                }
                std::fs::write(&to, pdf).map_err(message)
            },
            move |written| match written {
                Ok(()) => {
                    me.open_exported_pdf(&target);
                    then(saved_at(&target))
                }
                Err(error) => then(failure(error)),
            },
        );
    }

    /// `renderHtmlDocx(html, docPath, workDir)` with its watchdog
    fn render_docx(
        self: &Rc<Self>,
        view: ViewId,
        cancel: CancelToken,
        html: String,
        doc_path: Option<String>,
        then: Box<dyn FnOnce(Result<Vec<u8>, String>)>,
    ) {
        let slot = Rc::new(std::cell::RefCell::new(Some(then)));
        let on_time = Rc::clone(&slot);
        let timeout_cancel = cancel.clone();
        let watchdog = kit::after(&self.services, HTML_EXPORT_TIMEOUT, move || {
            timeout_cancel.cancel();
            let then = on_time.borrow_mut().take();
            if let Some(then) = then {
                then(Err("html export timed out".into()))
            }
        });
        let (engine, work) = (self.engine.clone(), self.work_dir("seuoffice-html-docx-"));
        kit::on_worker(
            &self.services,
            move || -> Result<Vec<u8>, String> {
                let work = work?;
                let docx = if cancel.is_cancelled() {
                    Err("The export was cancelled".into())
                } else {
                    Self::preview_file(&html, doc_path.as_deref(), &work, "export.html")
                        .and_then(|file| engine.html_to_docx(view, &file, &cancel))
                };
                let _ = std::fs::remove_dir_all(&work);
                docx
            },
            move |docx| {
                kit::clear(watchdog);
                let then = slot.borrow_mut().take();
                if let Some(then) = then {
                    then(docx)
                }
            },
        );
    }

    /// `askMarkedExport(format, show)`: true clears the marks for this copy
    fn ask_marked(&self, view: ViewId, format: MarkedFormat) -> MarkedExportChoice {
        let response = self
            .e
            .docs
            .message(view, &marked_export_box(format, &self.lang()));
        if marked_export_clears(response) {
            MarkedExportChoice::Clear
        } else {
            MarkedExportChoice::Cancel
        }
    }

    /// `planMarkedExport(html, ask)`: `None` asks nobody (declined when marked)
    fn plan(
        &self,
        view: ViewId,
        html: &str,
        format: MarkedFormat,
        ask: bool,
    ) -> Result<Option<String>, String> {
        let asked = ask.then_some(|| Ok::<_, PlanError>(self.ask_marked(view, format)));
        match plan_marked_export::<PlanError>(html, asked) {
            Ok(MarkedExportPlan::Write { html }) => Ok(Some(html)),
            Ok(MarkedExportPlan::Declined) => Ok(None),
            Err(PlanError) => Err("the hidden marks could not be cleared".into()),
        }
    }

    /// `writeHtmlDocx(html, docPath, target, win)`
    fn write_docx(
        self: &Rc<Self>,
        view: ViewId,
        cancel: CancelToken,
        html: String,
        doc_path: Option<String>,
        target: String,
        then: Reply,
    ) {
        let headless = self.e.docs.is_headless();
        let html = match self.plan(view, &html, MarkedFormat::Docx, !headless) {
            Ok(Some(html)) => html,
            Ok(None) => {
                return then(if headless {
                    failure(marked_export_refusal(&self.lang()))
                } else {
                    canceled()
                });
            }
            Err(error) => return then(failure(error)),
        };
        let me = Rc::clone(self);
        self.e.shell.docx_export_prepare(
            &PathBuf::from(&target),
            Box::new(move |go| {
                if !go || cancel.is_cancelled() {
                    return then(canceled());
                }
                let me2 = Rc::clone(&me);
                let finish_cancel = cancel.clone();
                me.render_docx(
                    view,
                    cancel,
                    html,
                    doc_path,
                    Box::new(move |docx| match docx {
                        Err(error) => then(failure(error)),
                        Ok(docx) => {
                            let to = target.clone();
                            kit::on_worker(
                                &me2.services.clone(),
                                move || {
                                    if finish_cancel.is_cancelled() {
                                        return Err("The export was cancelled".into());
                                    }
                                    std::fs::write(&to, docx).map_err(message)
                                },
                                move |written| match written {
                                    Ok(()) => {
                                        me2.open_exported_docx(&target);
                                        then(saved_at(&target))
                                    }
                                    Err(error) => then(failure(error)),
                                },
                            );
                        }
                    }),
                );
            }),
        );
    }

    /// `writeHtmlOdt(html, docPath, win, pickPath, skipConfirm)`: the Word
    /// export's bytes through `docxToOdt`, a non-empty report confirmed
    fn write_odt(
        self: &Rc<Self>,
        view: ViewId,
        cancel: CancelToken,
        html: String,
        pick_path: Box<dyn FnOnce() -> Option<String>>,
        skip_confirm: bool,
        then: Reply,
    ) {
        let html = match self.plan(view, &html, MarkedFormat::Odt, !skip_confirm) {
            Ok(Some(html)) => html,
            Ok(None) => {
                return then(if skip_confirm {
                    failure(marked_export_refusal(&self.lang()))
                } else {
                    canceled()
                });
            }
            Err(error) => return then(failure(error)),
        };
        // exportOdt: pick → docx → ODT → confirm → prepare → write
        let Some(path) = pick_path() else {
            return then(canceled());
        };
        let me = Rc::clone(self);
        // the document path is read when the docx is rendered, after the pick
        let doc_path = self.e.docs.save_path(view);
        let finish_cancel = cancel.clone();
        self.render_docx(
            view,
            cancel,
            html,
            doc_path,
            Box::new(move |docx| {
                if finish_cancel.is_cancelled() {
                    return then(canceled());
                }
                let docx = match docx {
                    Ok(docx) => docx,
                    Err(error) => return then(failure(error)),
                };
                let engine = me.engine.clone();
                let me2 = Rc::clone(&me);
                kit::on_worker(
                    &me.services,
                    move || engine.docx_to_odt(docx),
                    move |converted| {
                        if finish_cancel.is_cancelled() {
                            return then(canceled());
                        }
                        let OdtConversion { odt, report } = match converted {
                            Ok(c) => c,
                            Err(error) => return then(failure(error)),
                        };
                        if !report.is_empty() && !skip_confirm {
                            let b = odt_report_box(&report, &me2.lang());
                            if me2.e.docs.message(view, &b) != 0 {
                                return then(canceled());
                            }
                        }
                        let me3 = Rc::clone(&me2);
                        // a docs tab showing the target is closed first, as for the Word export
                        me2.e.shell.docx_export_prepare(
                            &PathBuf::from(&path),
                            Box::new(move |go| {
                                if !go || finish_cancel.is_cancelled() {
                                    return then(canceled());
                                }
                                let to = path.clone();
                                kit::on_worker(
                                    &me3.services.clone(),
                                    move || {
                                        if finish_cancel.is_cancelled() {
                                            return Err("The export was cancelled".into());
                                        }
                                        std::fs::write(&to, odt).map_err(message)
                                    },
                                    move |written| match written {
                                        Ok(()) => {
                                            me3.open_exported_docx(&path);
                                            then(saved_at(&path))
                                        }
                                        Err(error) => then(failure(error)),
                                    },
                                );
                            }),
                        );
                    },
                );
            }),
        );
    }

    /// the dialog an export asks for its target, unless a headless run named it
    fn export_target(
        &self,
        view: ViewId,
        request: &IpcValue,
        default_name: String,
        filter: (String, Vec<&str>),
    ) -> Result<Option<String>, shell_contract::IpcError> {
        if self.e.docs.is_headless()
            && let IpcValue::String(out) = field(request, "outPath")
            && !out.is_empty()
        {
            return Ok(Some(out.clone()));
        }
        let fallback = self.e.docs.default_save_dir()?;
        Ok(self.e.docs.save_dialog(
            view,
            dialog_options(None, Some(default_name), &[filter], &[]),
            Some(&fallback),
        ))
    }
}

/// what `planMarkedExport`'s ask throws: the marks did not all clear
struct PlanError;

impl From<MarksLeft> for PlanError {
    fn from(_: MarksLeft) -> Self {
        PlanError
    }
}

use super::text_doc::owned_write::{self, ResolvedSaveTarget, SaveDialogSpec};

/// `exportHtmlOfSaveText(text)`: the renderer's `serializeDocText` undone
fn export_html_of_save_text(text: &str) -> String {
    let body = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    match body.strip_suffix('\n') {
        Some(cut) => cut.to_owned(),
        None => body,
    }
}

/// `/\.html?$/i`
fn strip_html_ext(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    for ext in [".html", ".htm"] {
        if lower.ends_with(ext) {
            return path[..path.len() - ext.len()].to_owned();
        }
    }
    path.to_owned()
}

impl Exporter {
    /// `resolveSaveTarget(e, mode, suggestedName, defaultName, offerExports)`
    fn resolve_save_target(
        &self,
        view: ViewId,
        save_as: bool,
        suggested: Option<&str>,
        default_name: Option<&str>,
        owned: Option<&OwnedSave>,
    ) -> Result<ResolvedSaveTarget, shell_contract::IpcError> {
        let lang = self.lang();
        let mut filters = vec![(
            tr(&lang, "HTML Documents", "HTML 문서"),
            vec!["html", "htm"],
        )];
        if save_as {
            filters.push((tr(&lang, "PDF Document", "PDF 문서"), vec!["pdf"]));
            filters.push((tr(&lang, "Word Document", "Word 문서"), vec!["docx"]));
            filters.push((odt_filter_name(&lang), vec!["odt"]));
        }
        owned_write::resolve_save_target(
            &self.e.docs,
            || self.e.shell.new_document_dir(view),
            view,
            save_as,
            suggested,
            default_name,
            owned,
            SaveDialogSpec {
                default_ext: ".html",
                offer_exports: save_as,
                append_ext_when_bare: save_as,
                strip_ext: strip_html_ext,
                dialog_title: tr(&lang, "Save HTML Document", "HTML 문서 저장"),
                filters,
            },
        )
    }

    /// `html:save`
    #[allow(clippy::too_many_arguments)]
    fn save(
        self: &Rc<Self>,
        view: ViewId,
        cancel: CancelToken,
        request: &IpcValue,
        mut owned: Option<OwnedSave>,
        resolved: Option<(String, bool)>,
        project_checked: bool,
        conflict_checked: bool,
        done: Reply,
    ) {
        if let Some(owner) = &owned
            && let Err(error) = owner.check_document(&self.e.docs, view)
        {
            return done(failure(error));
        }
        let docs = &self.e.docs;
        let IpcValue::String(text) = field(request, "text") else {
            return done(failure("html: bad save request"));
        };
        let image_sources = match field(request, "imageSources") {
            IpcValue::Undefined => Vec::new(),
            IpcValue::Array(items) if items.iter().all(|s| kit::as_str(s).is_some()) => items
                .iter()
                .filter_map(|s| kit::as_str(s).map(str::to_owned))
                .collect(),
            _ => return done(failure("html: bad image references")),
        };
        let forced = owned
            .as_ref()
            .and_then(|owner| owner.target())
            .map(|path| path.to_string_lossy().into_owned());
        let save_as = forced.is_none()
            && owned.as_ref().map_or_else(
                || kit::as_str(field(request, "mode")) == Some("saveAs"),
                OwnedSave::is_save_as,
            );
        // request input is untrusted: only an explicit automatic-save flag counts
        let auto = matches!(field(request, "auto"), IpcValue::Bool(true));
        let path_at_request = docs.save_path(view);
        let recovery_at_request = docs.recovery().identity_of(view);
        // a copy pair saving onto the document's own path settles the
        // conflict before anything is prepared or written
        if !conflict_checked
            && !save_as
            && let (Some(owner), Some(path)) = (&owned, &path_at_request)
        {
            let me = Rc::clone(self);
            let input = request.clone();
            return docs.conflict_stops_save_owned(
                view,
                path.clone(),
                auto,
                owner.clone(),
                move |stops| match stops {
                    Err(error) => done(failure(error)),
                    Ok(true) => done(failure("external-modified")),
                    Ok(false) => me.save(
                        view,
                        cancel,
                        &input,
                        owned,
                        resolved,
                        project_checked,
                        true,
                        done,
                    ),
                },
            );
        }
        if owned.is_none()
            && !save_as
            && let Some(path) = &path_at_request
            && docs.conflict_stops_save(view, path, auto)
        {
            return done(failure("external-modified"));
        }
        let pending_at_request = path_at_request
            .as_deref()
            .map(pending_owned_assets_for_document)
            .unwrap_or_default();
        let suggested = kit::as_str(field(request, "suggestedName")).map(str::to_owned);
        let default_name = kit::as_str(field(request, "defaultName")).map(str::to_owned);
        // the AI's silent first save lands in the panel's project when it has one
        if !project_checked
            && resolved.is_none()
            && forced.is_none()
            && path_at_request.is_none()
            && !save_as
            && let (Some(owner), Some(suggested)) = (&owned, &suggested)
        {
            let base = file_name_base(suggested);
            if !base.is_empty() {
                let shell = self.e.shell.clone();
                let owner = owner.clone();
                let file_name = format!("{base}.html");
                let bytes = text.as_bytes().to_vec();
                let me = Rc::clone(self);
                let input = request.clone();
                let admission = owner.publication_admission(&self.services);
                let selecting = owner.clone();
                return kit::on_worker(
                    &self.services,
                    move || match owner.authority() {
                        super::text_doc::SaveAuthority::Renderer(origin) => shell
                            .write_new_document_owned(
                                origin,
                                owner.destination(),
                                &owner.cancel(),
                                &owner.pending(),
                                owner.effects(),
                                admission,
                                &file_name,
                                &bytes,
                            ),
                        super::text_doc::SaveAuthority::Native(binding) => shell
                            .write_new_document_existing_document(
                                binding,
                                owner.participants(),
                                &owner.cancel(),
                                &owner.pending(),
                                owner.additional(),
                                owner.effects(),
                                admission,
                                &file_name,
                                &bytes,
                            ),
                    },
                    move |placed| match placed.and_then(|path| {
                        if let Some(path) = &path {
                            selecting.select_project_destination(path)?;
                        }
                        Ok(path)
                    }) {
                        Err(error) => done(failure(error)),
                        Ok(path) => me.save(
                            view,
                            cancel,
                            &input,
                            owned,
                            path.map(|path| (path.to_string_lossy().into_owned(), true)),
                            true,
                            true,
                            done,
                        ),
                    },
                );
            }
        }
        let placed = match (&suggested, &path_at_request) {
            _ if resolved.is_some() || forced.is_some() || owned.is_some() => None,
            (Some(suggested), None) if !save_as => {
                let base = file_name_base(suggested);
                if base.is_empty() {
                    None
                } else {
                    match self.e.shell.write_new_document(
                        view,
                        &format!("{base}.html"),
                        text.as_bytes(),
                    ) {
                        Ok(path) => path.map(|p| p.to_string_lossy().into_owned()),
                        Err(error) => return done(failure(error)),
                    }
                }
            }
            _ => None,
        };
        let target =
            match (&resolved, &forced, &placed) {
                (Some((path, _)), _, _) => path.clone(),
                (_, Some(path), _) => path.clone(),
                (_, _, Some(placed)) => placed.clone(),
                _ => match self.resolve_save_target(
                    view,
                    save_as,
                    suggested.as_deref(),
                    default_name.as_deref(),
                    owned.as_ref(),
                ) {
                    Err(error) => return done(failure(error.message)),
                    Ok(ResolvedSaveTarget::Picked(None)) => return done(canceled()),
                    Ok(ResolvedSaveTarget::DefaultDirectory) => {
                        let owner = owned.clone().expect("owned default directory");
                        let me = Rc::clone(self);
                        let input = request.clone();
                        return docs.prepare_default_directory_owned(owner, move |prepared| {
                            match prepared {
                                Err(error) => done(failure(error)),
                                Ok(()) => me.save(
                                    view,
                                    cancel,
                                    &input,
                                    owned,
                                    resolved,
                                    project_checked,
                                    conflict_checked,
                                    done,
                                ),
                            }
                        });
                    }
                    Ok(ResolvedSaveTarget::Dialog(options)) => {
                        let me = Rc::clone(self);
                        let input = request.clone();
                        let cancel = cancel.clone();
                        let owner = owned.clone().expect("owned save dialog");
                        return docs.save_dialog_owned(view, options, owner, move |picked| {
                            match picked {
                                Err(error) => done(failure(error)),
                                Ok(None) => done(canceled()),
                                Ok(Some(path)) => {
                                    let path = if save_as && extname(&path).is_empty() {
                                        format!("{path}.html")
                                    } else {
                                        path
                                    };
                                    me.save(
                                        view,
                                        cancel,
                                        &input,
                                        owned,
                                        Some((path, false)),
                                        true,
                                        true,
                                        done,
                                    )
                                }
                            }
                        });
                    }
                    Ok(ResolvedSaveTarget::Picked(Some(p))) if p.is_empty() => {
                        return done(failure("html: no save target"));
                    }
                    Ok(ResolvedSaveTarget::Picked(Some(p))) => p,
                },
            };
        let export_as = if save_as {
            match extname(&target).to_ascii_lowercase().as_str() {
                ".pdf" => Some("pdf"),
                ".docx" => Some("docx"),
                ".odt" => Some("odt"),
                _ => None,
            }
        } else {
            None
        };
        if let Some(format) = export_as {
            // Save As › PDF, Word or ODT: a copy written by the export menu's
            // code; the page keeps its path, unsaved edits, copy and assets
            let html = export_html_of_save_text(text);
            let finish: Reply = Box::new(move |exported: IpcValue| {
                let path = kit::as_str(field(&exported, "path")).map(str::to_owned);
                match path {
                    Some(path) if saved_ok(&exported) => done(obj([
                        ("ok", true.into_ipc()),
                        ("path", path.into_ipc()),
                        ("exported", format.into_ipc()),
                    ])),
                    _ => done(exported),
                }
            });
            if let Some(owner) = owned.take() {
                return self.export_owned(
                    view,
                    format,
                    html,
                    path_at_request,
                    target,
                    owner,
                    finish,
                );
            }
            return match format {
                "pdf" => self.write_pdf(view, cancel, html, path_at_request, target, finish),
                "docx" => self.write_docx(view, cancel, html, path_at_request, target, finish),
                _ => self.write_odt(
                    view,
                    cancel,
                    html,
                    Box::new(move || Some(target)),
                    false,
                    finish,
                ),
            };
        }
        let placed_flag = resolved.as_ref().is_some_and(|(_, placed)| *placed) || placed.is_some();
        if let Some(owner) = owned.take() {
            let input = owned_write::Input {
                html: true,
                view,
                text: text.clone(),
                image_sources,
                current: path_at_request,
                target,
                placed: placed_flag,
                save_as,
                pending: pending_at_request,
            };
            let shell = self.e.shell.clone();
            return owned_write::commit_owned_save(
                docs,
                input,
                recovery_at_request,
                owner,
                move |authority,
                      selected,
                      participants,
                      additional,
                      cancel,
                      pending,
                      effects,
                      destination,
                      path,
                      callback| match authority {
                    super::text_doc::SaveAuthority::Renderer(origin) => shell.file_saved_owned(
                        origin,
                        destination,
                        participants,
                        cancel,
                        pending,
                        additional,
                        effects,
                        path,
                        callback,
                    ),
                    super::text_doc::SaveAuthority::Native(_) => match selected {
                        Some(selected) => shell.file_saved_native(
                            selected,
                            participants,
                            cancel,
                            pending,
                            additional,
                            effects,
                            callback,
                        ),
                        None => callback(Err("native save destination was not selected".into())),
                    },
                },
                done,
            );
        }
        let result = owned_write::write_save_plain(
            true,
            docs,
            view,
            text,
            image_sources,
            &path_at_request,
            &target,
            placed_flag,
            save_as,
            &pending_at_request,
            recovery_at_request.as_ref(),
            |path| self.e.shell.file_saved(view, path),
        );
        done(result)
    }
}

fn reply_with(responder: Responder) -> Reply {
    Box::new(move |v| responder.reply(Ok(v)))
}

pub(super) fn entries(
    services: &Services,
    editors: &Rc<HtmlEditors>,
    engine: HtmlEngineHost,
    os: OsShellHost,
) -> Result<Vec<Entry>, RegisterError> {
    let x = Rc::new(Exporter {
        e: Rc::clone(editors),
        engine,
        os,
        services: services.clone(),
    });
    Ok(shell_ipc_common::ipc_routes!(x, {
        later "html:save" => |ex, cx, args, responder| {
            let view = cx.sender.view;
            let owned = match ex.e.docs.take_owned_save_from_call(cx) {
                Ok(owner) => owner,
                Err(error) => return responder.reply(Ok(failure(error))),
            };
            let waiter = ex.e.docs.take_save_waiter(view);
            let done: Reply = Box::new(move |result| {
                if let Some(waiter) = waiter {
                    waiter(saved_ok(&result))
                }
                responder.reply(Ok(result))
            });
            let cancel = owned
                .as_ref()
                .map_or_else(|| cx.cancel.clone(), OwnedSave::cancel);
            ex.save(view, cancel, args.get(0), owned, None, false, false, done)
        },
        invoke "html:pick-image" => |ex, cx, _| {
            let view = cx.sender.view;
            let Some(doc) = ex.e.docs.save_path(view) else {
                return Ok(IpcValue::Null);
            };
            let lang = ex.lang();
            let picked = ex.e.docs.open_dialog(
                view,
                dialog_options(
                    Some(tr(&lang, "Choose an Image", "이미지 선택")),
                    None,
                    // only formats readImage and the DOCX export can round-trip
                    &[(tr(&lang, "Images", "이미지"), EDITABLE_IMAGE_EXTS.to_vec())],
                    &["openFile"],
                ),
                None,
            );
            let Some(source) = picked.and_then(|p| p.into_iter().next()) else {
                return Ok(IpcValue::Null);
            };
            copy_image_into_owned_assets(&doc, &source)
                .map(IntoIpc::into_ipc)
                .map_err(|e| kit::error(e.message))
        },
        later "html:save-image" => |ex, cx, args, responder| {
            let data = args.get(0);
            let doc = ex.e.docs.save_path(cx.sender.view);
            let ext = match field(data, "ext") {
                IpcValue::Undefined | IpcValue::Null => String::new(),
                v => js_string(v),
            }
            .to_lowercase();
            let base64 = match field(data, "base64") {
                IpcValue::String(s) if !s.is_empty() => s.clone(),
                _ => return responder.reply(Ok(IpcValue::Null)),
            };
            let Some(doc) = doc else {
                return responder.reply(Ok(IpcValue::Null));
            };
            // every authored asset must stay DOCX-exportable
            if !EDITABLE_IMAGE_EXTS.contains(&ext.as_str()) {
                return responder.reply(Ok(IpcValue::Null));
            }
            kit::on_worker(
                &ex.services,
                move || {
                    let bytes = jscompat::buffer_from_base64(&base64);
                    write_image_into_owned_assets(&doc, &format!("image.{ext}"), &bytes)
                },
                move |written| {
                    responder.reply(
                        written
                            .map(IntoIpc::into_ipc)
                            .map_err(|e| kit::error(e.message)),
                    )
                },
            );
        },
        later "html:read-image" => |ex, cx, args, responder| {
            let doc = ex.e.docs.save_path(cx.sender.view);
            let (Some(doc), Some(src)) = (doc, args.str(0)) else {
                return responder.reply(Ok(IpcValue::Null));
            };
            if has_scheme(src) {
                return responder.reply(Ok(IpcValue::Null));
            }
            let src = src.to_owned();
            kit::on_worker(
                &ex.services,
                move || read_image(&doc, &src),
                move |image| responder.reply(Ok(image)),
            );
        },
        // remote pictures are downloaded here: the frame's fetch is CORS-bound,
        // and fetchImageBytes gates both the download and the generated store
        later "html:fetch-image" => |ex, _, args, responder| {
            let url = args.str(0).map(str::to_owned);
            let engine = ex.engine.clone();
            // `fetchImageBytes` finds the generated-image store under `os.tmpdir()`
            let temp = std::env::temp_dir().to_string_lossy().into_owned();
            kit::on_worker(
                &ex.services,
                move || {
                    let (mut resolver, mut fetcher) = (engine.resolver(), engine.fetcher());
                    fetch_image_bytes(resolver.as_mut(), fetcher.as_mut(), &temp, url.as_deref())
                        .map(|image| (image.base64, mime_text(&image.mime)))
                },
                move |image| {
                    responder.reply(Ok(match image {
                        Some((base64, mime)) => {
                            obj([("base64", base64.into_ipc()), ("mime", mime.into_ipc())])
                        }
                        None => IpcValue::Null,
                    }))
                },
            );
        },
        later "html:export-docx" => |ex, cx, args, responder| {
            let view = cx.sender.view;
            let request = args.get(0);
            let IpcValue::String(html) = field(request, "html") else {
                return responder.reply(Ok(failure("html: bad export request")));
            };
            let name = format!(
                "{}.docx",
                ex.export_file_name(field(request, "suggestedName"))
            );
            let target = match ex.export_target(view, request, name, ("Word".into(), vec!["docx"]))
            {
                Err(error) => return responder.reply(Err(error)),
                Ok(None) => return responder.reply(Ok(canceled())),
                Ok(Some(t)) => t,
            };
            let doc = ex.e.docs.save_path(view);
            match ex.e.docs.capture_headless_publication(cx, &target, "docx") {
                Err(error) => responder.reply(Err(error)),
                Ok(Some(publication)) => ex.export_invocation(
                    view,
                    "docx",
                    html.clone(),
                    doc,
                    target,
                    publication,
                    reply_with(responder),
                ),
                Ok(None) => ex.write_docx(
                    view,
                    cx.cancel.clone(),
                    html.clone(),
                    doc,
                    target,
                    reply_with(responder),
                ),
            }
        },
        later "html:export-odt" => |ex, cx, args, responder| {
            let view = cx.sender.view;
            let request = args.get(0).clone();
            let IpcValue::String(html) = field(&request, "html").clone() else {
                return responder.reply(Ok(failure("html: bad export request")));
            };
            // a headless export has no dialog to authorize a path or confirm
            let headless_path = match field(&request, "outPath") {
                IpcValue::String(p) if ex.e.docs.is_headless() && !p.is_empty() => Some(p.clone()),
                _ => None,
            };
            let skip = headless_path.is_some();
            let picker = Rc::clone(ex);
            let pick: Box<dyn FnOnce() -> Option<String>> = Box::new(move || {
                if let Some(path) = headless_path {
                    return Some(path);
                }
                let name = format!(
                    "{}.odt",
                    picker.export_file_name(field(&request, "suggestedName"))
                );
                let fallback = picker.e.docs.default_save_dir().ok();
                picker.e.docs.save_dialog(
                    view,
                    dialog_options(
                        None,
                        Some(name),
                        &[(odt_filter_name(&picker.lang()), vec!["odt"])],
                        &[],
                    ),
                    fallback.as_deref(),
                )
            });
            ex.write_odt(
                view,
                cx.cancel.clone(),
                html,
                pick,
                skip,
                reply_with(responder),
            )
        },
        later "html:export-pdf" => |ex, cx, args, responder| {
            let view = cx.sender.view;
            let request = args.get(0);
            let IpcValue::String(html) = field(request, "html") else {
                return responder.reply(Ok(failure("html: bad export request")));
            };
            let name = format!(
                "{}.pdf",
                ex.export_file_name(field(request, "suggestedName"))
            );
            let target = match ex.export_target(view, request, name, ("PDF".into(), vec!["pdf"])) {
                Err(error) => return responder.reply(Err(error)),
                Ok(None) => return responder.reply(Ok(canceled())),
                Ok(Some(t)) => t,
            };
            let doc = ex.e.docs.save_path(view);
            match ex.e.docs.capture_headless_publication(cx, &target, "pdf") {
                Err(error) => responder.reply(Err(error)),
                Ok(Some(publication)) => ex.export_invocation(
                    view,
                    "pdf",
                    html.clone(),
                    doc,
                    target,
                    publication,
                    reply_with(responder),
                ),
                Ok(None) => ex.write_pdf(
                    view,
                    cx.cancel.clone(),
                    html.clone(),
                    doc,
                    target,
                    reply_with(responder),
                ),
            }
        },
        later "html:export-html" => |ex, cx, args, responder| {
            let view = cx.sender.view;
            let request = args.get(0);
            let IpcValue::String(html) = field(request, "html") else {
                return responder.reply(Ok(failure("html: bad export request")));
            };
            let name = format!(
                "{}.html",
                single_file_export_base_name(&ex.export_file_name(field(request, "suggestedName")))
            );
            let target = match ex.export_target(view, request, name, ("HTML".into(), vec!["html"]))
            {
                Err(error) => return responder.reply(Err(error)),
                Ok(None) => return responder.reply(Ok(canceled())),
                Ok(Some(t)) => t,
            };
            let doc = ex.e.docs.save_path(view);
            // inlining the document into itself would silently rewrite the working file
            if doc
                .as_deref()
                .is_some_and(|d| resolve(&[&target]) == resolve(&[d]))
            {
                return responder.reply(Ok(failure(
                    "single-file export cannot overwrite the open document",
                )));
            }
            let (html, me) = (html.clone(), Rc::clone(ex));
            let to = target.clone();
            kit::on_worker(
                &ex.services,
                move || {
                    let result = inline_images_for_single_file(&html, doc.as_deref());
                    std::fs::write(&to, result.html)
                        .map(|()| result.skipped)
                        .map_err(message)
                },
                move |written| {
                    responder.reply(Ok(match written {
                        Err(error) => failure(error),
                        Ok(skipped) => {
                            if !me.e.docs.is_headless() {
                                me.os.show_item_in_folder(Path::new(&target));
                            }
                            if skipped.is_empty() {
                                saved_at(&target)
                            } else {
                                obj([
                                    ("ok", true.into_ipc()),
                                    ("path", target.into_ipc()),
                                    ("skipped", skipped.into_ipc()),
                                ])
                            }
                        }
                    }))
                },
            );
        },
    }))
}

/// `/^[a-z][a-z0-9+.-]*:/i`
pub(crate) fn has_scheme(src: &str) -> bool {
    let mut chars = src.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

fn mime_text(
    mime: &main_core::packages::electron_utils::fetch_image_bytes::FetchedImageMime,
) -> &'static str {
    use main_core::packages::electron_utils::fetch_image_bytes::FetchedImageMime;
    match mime {
        FetchedImageMime::Png => "image/png",
        FetchedImageMime::Jpeg => "image/jpeg",
        FetchedImageMime::Gif => "image/gif",
    }
}

/// `html:read-image`'s file part: an authored picture beside the document
fn read_image(doc: &str, src: &str) -> IpcValue {
    let Some(target) = resolve_safe_relative_image_path(doc, src) else {
        return IpcValue::Null;
    };
    if !Path::new(&target).exists() {
        return IpcValue::Null;
    }
    let by_ext = match extname(&target).to_ascii_lowercase().as_str() {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        _ => None,
    };
    let Ok(bytes) = std::fs::read(&target) else {
        return IpcValue::Null;
    };
    // "save page as, complete" assets have no extension: type them from the signature
    let mime = by_ext.or_else(|| editable_image_mime(&bytes[..bytes.len().min(ASSET_SNIFF_BYTES)]));
    match mime {
        Some(mime) => obj([
            ("base64", jscompat::base64(&bytes).into_ipc()),
            ("mime", mime.into_ipc()),
        ]),
        None => IpcValue::Null,
    }
}
