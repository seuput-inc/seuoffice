//! `ai-attachments.ts`: the AI panel's attachments and the untitled diagram's
//! provisional name, delegated to [`crate::attachments`].

use std::fs;
use std::sync::{Arc, Mutex, PoisonError};

use jscompat::node_path::host::basename;
use jscompat::{js_regex, slice_utf16, trim};
use main_core::node_fs::node_error;
use main_core::packages::electron_utils::dialog_memory::show_open_dialog_with_memory;
use main_core::packages::i18n::Lang;
use shell_contract::ipc::{CallContext, Responder};
use shell_contract::runtime::PathName;
use shell_contract::{IpcError, IpcValue};

use super::DiagramViews;
use super::engine::DiagramEngineHost;
use crate::attachments::{self, PastedOutcome, Policy};
use crate::host::{HostDialog, LocaleHost};
use crate::value::{Args, string};

pub use shell_ipc_common::attachments::{
    IMAGE_MAX_BYTES as ATTACHMENT_IMAGE_MAX_BYTES, MAX_BYTES as ATTACHMENT_MAX_BYTES,
    READ_MAX_CHARS as ATTACHMENT_READ_MAX_CHARS, TextCache,
};

struct DiagramPolicy<'a>(&'a DiagramEngineHost);

impl Policy for DiagramPolicy<'_> {
    fn diagram_picture_ext(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .diagram_picture_ext_of(path)
            .map(|format| format.as_str().to_owned()))
    }

    fn too_large(&self, lang: Lang, ext: &str) -> String {
        attachments::too_large_for(lang, self.max_bytes(ext))
    }

    fn image_too_large(&self, lang: Lang) -> String {
        attachments::image_too_large(lang, self.image_max_bytes() as f64)
    }
}

/// Everything a worker needs to read one attachment's text.
struct TextJob {
    engine: DiagramEngineHost,
    locale: LocaleHost,
    cache: Arc<Mutex<TextCache>>,
}

impl TextJob {
    fn text(&self, path: &str) -> Result<String, String> {
        let lang = self.locale.ui_lang();
        let meta = fs::metadata(path).map_err(|e| node_error(&e, "stat", path).message)?;
        let stamp = attachments::mtime_stamp(&meta);
        if let Some(text) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_recent(path, &stamp)
        {
            return Ok(text);
        }
        let policy = DiagramPolicy(&self.engine);
        let cap_ext = policy.cap_ext(path);
        if meta.len() as f64 > attachments::attachable_max_bytes(&cap_ext) {
            return Err(attachments::tm(lang, "errFileTooLarge").to_owned());
        }
        let parsed = self.engine.parse_file_to_text(path);
        let text = match parsed.text {
            Some(text) if parsed.ok && parsed.is_text => text,
            _ => {
                return Err(match parsed.error {
                    Some(error) if !parsed.damaged && !error.is_empty() => error,
                    _ => attachments::tm(lang, "errParseFailed").to_owned(),
                });
            }
        };
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(path, stamp, text.clone());
        Ok(text)
    }
}

impl DiagramViews {
    fn policy(&self) -> DiagramPolicy<'_> {
        DiagramPolicy(&self.0.engine)
    }

    pub(super) fn files_pick(&self, cx: &CallContext, _args: Args) -> Result<IpcValue, IpcError> {
        let lang = self.lang();
        let exts = attachments::ATTACHABLE_EXTS
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let options = attachments::pick_dialog_options(lang, exts);
        let result = {
            let mut memory = self
                .0
                .shared
                .dialog_memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            show_open_dialog_with_memory(
                &mut memory,
                &mut HostDialog::new(&*self.0.dialogs),
                Some(&cx.sender.window),
                &options,
                None,
            )
        };
        let Some(paths) = attachments::picked_paths(&result) else {
            return Ok(IpcValue::Null);
        };
        Ok(attachments::collect_attachments(
            &self.policy(),
            lang,
            &paths,
        ))
    }

    pub(super) fn files_add(&self, _cx: &CallContext, args: Args) -> Result<IpcValue, IpcError> {
        let lang = self.lang();
        Ok(match args.get(0) {
            IpcValue::Array(paths) => attachments::collect_attachments(&self.policy(), lang, paths),
            _ => attachments::collect_attachments(&self.policy(), lang, []),
        })
    }

    pub(super) fn files_add_pasted_image(
        &self,
        _cx: &CallContext,
        args: Args,
    ) -> Result<IpcValue, IpcError> {
        let lang = self.lang();
        let temp = self.0.services.paths.path(PathName::Temp);
        let now = attachments::now_ms();
        match attachments::save_pasted_image(
            &temp,
            now,
            args.get(0),
            args.get(1),
            attachments::is_image,
            Some(ATTACHMENT_IMAGE_MAX_BYTES),
            |dir| {
                if !self.with_state(|state| std::mem::replace(&mut state.pasted_pruned, true)) {
                    attachments::prune_pasted_dir(dir, now);
                }
            },
            attachments::next_shared_pasted_seq,
        )? {
            PastedOutcome::Saved(path) => Ok(attachments::collect_attachments(
                &self.policy(),
                lang,
                [&string(path)],
            )),
            PastedOutcome::NotImage => {
                Ok(attachments::rejected(attachments::tm(lang, "errNotImage")))
            }
            PastedOutcome::TooLarge => {
                Ok(attachments::rejected(&self.policy().image_too_large(lang)))
            }
        }
    }

    pub(super) fn files_read(&self, _cx: &CallContext, args: Args, reply: Responder) {
        let lang = self.lang();
        let IpcValue::String(path) = args.get(0) else {
            return reply.reply(Ok(attachments::read_error(attachments::tm(
                lang,
                "errUnreadable",
            ))));
        };
        if path.is_empty() {
            return reply.reply(Ok(attachments::read_error(attachments::tm(
                lang,
                "errUnreadable",
            ))));
        }
        let name = basename(path, None);
        let ext = attachments::resolved_ext(&self.policy(), path, &name).unwrap_or_default();
        if !attachments::is_attachable(&ext) {
            return reply.reply(Ok(attachments::read_error(attachments::unsupported_ext(
                lang, &ext,
            ))));
        }
        if attachments::is_image(&ext) {
            return reply.reply(Ok(attachments::read_error(attachments::tm(
                lang,
                "errImageNoText",
            ))));
        }
        let offset = args.get(1).clone();
        let max_chars = args.get(2).clone();
        let job = TextJob {
            engine: self.0.engine.clone(),
            locale: self.0.locale.clone(),
            cache: self.0.text_cache.clone(),
        };
        let path = path.clone();
        let workers = self.0.services.workers.clone();
        self.0.shell.assert_file_saved(
            path.clone(),
            Box::new(move |result| {
                if let Err(message) = result {
                    return reply.reply(Ok(attachments::read_error(message)));
                }
                workers.spawn(Box::new(move || {
                    reply.reply(Ok(match job.text(&path) {
                        Ok(text) => attachments::text_page(&name, &text, &offset, &max_chars),
                        Err(message) => attachments::read_error(message),
                    }));
                }));
            }),
        );
    }

    pub(super) fn files_read_image(
        &self,
        _cx: &CallContext,
        args: Args,
    ) -> Result<IpcValue, IpcError> {
        Ok(attachments::read_image(
            &self.policy(),
            args.str(0).unwrap_or(""),
            self.lang(),
        ))
    }

    pub(super) fn provisional_title(&self, cx: &CallContext, args: Args) -> Result<(), IpcError> {
        let view = cx.sender.view;
        let Some(title) = args.str(0) else {
            return Ok(());
        };
        let has_file = self.with_state(|state| {
            state
                .views
                .get(&view)
                .is_some_and(|v| v.save_path.is_some() || v.import.is_some())
        });
        if has_file {
            return Ok(());
        }
        let squeezed = js_regex!(r"\s+", "g").replace_all(title, |_| " ".to_owned());
        let clean = slice_utf16(trim(&squeezed), 0.0, Some(80.0));
        if !clean.is_empty() {
            self.0.shell.provisional_title(view, &clean);
        }
        Ok(())
    }
}
