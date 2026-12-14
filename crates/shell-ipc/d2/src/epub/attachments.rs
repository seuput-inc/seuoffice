//! `apps/epub/src/main/ai-attachments.ts`: the AI panel's attachments,
//! delegating shared validation, caching, pasting, and formatting to
//! `crate::attachments` (`shell_ipc_common::attachments`).

use std::fs;
use std::rc::Rc;

use jscompat::node_path::host::{basename, extname};
use main_core::node_fs::{namespaced, node_error};
use main_core::packages::electron_utils::dialog_memory::show_open_dialog_with_memory;
use main_core::packages::electron_utils::unsaved_files::OpenFilesSourceFailed;
use shell_contract::ipc::Responder;
use shell_contract::runtime::PathName;
use shell_contract::{IpcError, IpcValue, ViewId};

use super::{Epub, HostDialog};
use crate::attachments::{
    self, MAX_BYTES, assert_open_files_saved, attachable_max_bytes, collect_attachments,
    diagram_picture_ext_of_name, ext_of, format_text_page, is_attachable, is_image, js_number,
    paste_attachment, pick_dialog_options, picked_paths, read_error, read_image_attachment,
    shared_pasted_seq, stamp_of, tm,
};
use crate::kit::{self, Args};

pub(super) type AttachState = attachments::AttachState;

impl Epub {
    fn diagram_picture_ext_of(&self, path: &str) -> Option<&'static str> {
        let ext = diagram_picture_ext_of_name(&basename(path, None))?;
        match fs::metadata(namespaced(path)) {
            Ok(meta) if meta.len() <= MAX_BYTES => {
                self.engine.picture_holds_diagram(path).then_some(ext)
            }
            _ => Some(ext),
        }
    }

    pub(super) fn collect_attachments(&self, paths: &[IpcValue]) -> IpcValue {
        collect_attachments(paths, self.lang(), |path| self.diagram_picture_ext_of(path))
    }

    pub(super) fn files_pick(&self, view: ViewId) -> IpcValue {
        let options = pick_dialog_options(self.lang());
        let parent = self.parent(view);
        let result = show_open_dialog_with_memory(
            &mut self.dialog_memory.lock().unwrap_or_else(|e| e.into_inner()),
            &mut HostDialog::none_only_cancel(&*self.dialogs),
            parent.as_ref(),
            &options,
            None,
        );
        match picked_paths(&result) {
            Some(paths) => self.collect_attachments(&paths),
            None => IpcValue::Null,
        }
    }

    pub(super) fn files_add_pasted_image(
        &self,
        data: &IpcValue,
        ext: &IpcValue,
    ) -> Result<IpcValue, IpcError> {
        let lang = self.lang();
        let temp = self.services.paths.path(PathName::Temp);
        let now = self.shell.now();
        let mut state = self.state.borrow_mut();
        paste_attachment(
            &mut state.attach,
            &temp,
            now,
            lang,
            data,
            ext,
            shared_pasted_seq,
            |path| self.diagram_picture_ext_of(path),
        )
    }

    pub(super) fn read_attachment_page(
        self: &Rc<Self>,
        view: ViewId,
        args: Args,
        reply: Responder,
    ) {
        let lang = self.lang();
        let Some(path) = args.str(0).filter(|p| !p.is_empty()).map(str::to_owned) else {
            return reply.reply(Ok(read_error(tm(lang, "errUnreadable"))));
        };
        let name = basename(&path, None);
        let ext = self
            .diagram_picture_ext_of(&path)
            .map_or_else(|| ext_of(&name), str::to_owned);
        if !is_attachable(&ext) {
            return reply.reply(Ok(read_error(
                tm(lang, "errUnsupportedExt").replace("{ext}", &ext),
            )));
        }
        if is_image(&ext) {
            return reply.reply(Ok(read_error(tm(lang, "errImageNoText"))));
        }
        let offset = js_number(args.get(1));
        let max_chars = js_number(args.get(2));
        self.attachment_text(view, path, move |text| {
            reply.reply(Ok(match text {
                Err(error) => read_error(error),
                Ok(text) => format_text_page(&name, &text, offset, max_chars),
            }))
        });
    }

    fn attachment_text(
        self: &Rc<Self>,
        view: ViewId,
        path: String,
        then: impl FnOnce(Result<String, String>) + 'static,
    ) {
        let epub = Rc::clone(self);
        self.shell.open_files(Box::new(move |files| {
            if epub.services.views.sender_of(view).is_none() {
                return;
            }
            let mapped = files.map(|res| res.map_err(|()| OpenFilesSourceFailed));
            if let Err(message) = assert_open_files_saved(mapped, &path) {
                return then(Err(message));
            }
            epub.attachment_text_saved(view, path, then);
        }));
    }

    fn attachment_text_saved(
        self: &Rc<Self>,
        view: ViewId,
        path: String,
        then: impl FnOnce(Result<String, String>) + 'static,
    ) {
        let lang = self.lang();
        let meta = match fs::metadata(namespaced(&path)) {
            Ok(meta) => meta,
            Err(e) => return then(Err(node_error(&e, "stat", &path).message)),
        };
        let stamp = stamp_of(&meta);
        let cached = self
            .state
            .borrow_mut()
            .attach
            .text_cache
            .get_recent(&path, &stamp);
        if let Some(text) = cached {
            return then(Ok(text));
        }
        let cap_ext =
            diagram_picture_ext_of_name(&path).map_or_else(|| extname(&path), str::to_owned);
        if meta.len() as f64 > attachable_max_bytes(&cap_ext) {
            return then(Err(tm(lang, "errFileTooLarge").to_owned()));
        }
        let engine = self.engine.clone();
        let epub = Rc::clone(self);
        let parse_path = path.clone();
        kit::on_worker(
            &self.services,
            move || engine.parse_file_to_text(&parse_path),
            move |parsed| {
                if epub.services.views.sender_of(view).is_none() {
                    return;
                }
                match parsed {
                    Err(error) => then(Err(
                        error.unwrap_or_else(|| tm(lang, "errParseFailed").to_owned())
                    )),
                    Ok(text) => {
                        epub.state
                            .borrow_mut()
                            .attach
                            .text_cache
                            .put(&path, stamp, text.clone());
                        then(Ok(text))
                    }
                }
            },
        );
    }

    pub(super) fn read_attachment_image(&self, file_path: &IpcValue) -> IpcValue {
        read_image_attachment(kit::as_str(file_path).unwrap_or(""), self.lang())
    }
}
