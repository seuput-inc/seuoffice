//! `attachments-ipc.ts`: the slides:files-* channels of the AI panel's
//! attachments, delegated to [`crate::attachments`].

use std::fs;
use std::sync::{Arc, Mutex, PoisonError};

use jscompat::node_path::host::basename;
use main_core::node_fs::node_error;
use shell_contract::ipc::{CallContext, Responder};
use shell_contract::runtime::PathName;
use shell_contract::{IpcError, IpcValue};

use super::engine::SlidesEngineHost;
use super::state::App;
use crate::attachments::{self, PastedOutcome, Policy};
use crate::value::{Args, string, thrown};

pub use shell_ipc_common::attachments::TextCache;

/// Shared state of the text cache.
pub type SharedTextCache = Arc<Mutex<TextCache>>;

type Reply = Result<IpcValue, IpcError>;

struct SlidesPolicy<'a>(&'a SlidesEngineHost);

impl Policy for SlidesPolicy<'_> {
    fn ext_of_name(&self, name: &str) -> String {
        attachments::last_segment(name)
    }

    fn diagram_picture_ext(&self, path: &str) -> Result<Option<String>, String> {
        self.0.diagram_picture_ext_of(path).map_err(|error| error.0)
    }
}

pub fn files_pick(app: &App, _cx: &CallContext, _args: Args) -> Reply {
    let lang = app.lang();
    let exts = attachments::ATTACHABLE_EXTS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let paths = app.pick_open(&attachments::pick_dialog_options(lang, exts));
    if paths.is_empty() {
        return Ok(IpcValue::Null);
    }
    let values: Vec<IpcValue> = paths.into_iter().map(string).collect();
    Ok(attachments::collect_attachments(
        &SlidesPolicy(&app.engine),
        lang,
        &values,
    ))
}

pub fn files_add(app: &App, _cx: &CallContext, args: Args) -> Reply {
    let policy = SlidesPolicy(&app.engine);
    let lang = app.lang();
    Ok(match args.get(0) {
        IpcValue::Array(paths) => attachments::collect_attachments(&policy, lang, paths),
        _ => attachments::collect_attachments(&policy, lang, []),
    })
}

pub fn files_add_pasted_image(app: &App, _cx: &CallContext, args: Args) -> Reply {
    let lang = app.lang();
    let temp = app.services.paths.path(PathName::Temp);
    let policy = SlidesPolicy(&app.engine);
    match attachments::save_pasted_image(
        &temp,
        super::recovery::now_ms(),
        args.get(0),
        args.get(1),
        attachments::is_image,
        Some(attachments::IMAGE_MAX_BYTES),
        |_| {},
        || {
            let mut state = app.state.borrow_mut();
            state.pasted_image_seq += 1;
            u64::from(state.pasted_image_seq)
        },
    )? {
        PastedOutcome::Saved(path) => Ok(attachments::collect_attachments(
            &policy,
            lang,
            [&string(path)],
        )),
        PastedOutcome::NotImage => Ok(attachments::rejected(attachments::tm(lang, "errNotImage"))),
        PastedOutcome::TooLarge => Ok(attachments::rejected(attachments::tm(
            lang,
            "errImageTooLarge",
        ))),
    }
}

pub fn files_read(app: &App, _cx: &CallContext, args: Args, reply: Responder) {
    let IpcValue::String(path) = args.get(0) else {
        // `basename(undefined)` throws in the TypeScript: the invoke rejects
        return reply.reply(Err(IpcError {
            name: Some("TypeError".into()),
            message: "The \"path\" argument must be of type string".into(),
        }));
    };
    let lang = app.lang();
    let name = basename(path, None);
    let policy = SlidesPolicy(&app.engine);
    let ext = match attachments::resolved_ext(&policy, path, &name) {
        Ok(ext) => ext,
        Err(error) => return reply.reply(Err(thrown(error))),
    };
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
    let engine = app.engine.clone();
    let cache = app.text_cache.clone();
    let path = path.clone();
    let workers = app.services.workers.clone();
    app.shell.assert_file_saved(
        path.clone(),
        Box::new(move |result| {
            if let Err(message) = result {
                return reply.reply(Ok(attachments::read_error(message)));
            }
            workers.spawn(Box::new(move || {
                let text = (|| -> Result<String, String> {
                    let meta =
                        fs::metadata(&path).map_err(|e| node_error(&e, "stat", &path).message)?;
                    let stamp = attachments::mtime_stamp(&meta);
                    if let Some(text) = cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&path, &stamp)
                    {
                        return Ok(text);
                    }
                    let cap_ext = SlidesPolicy(&engine).cap_ext(&path);
                    if meta.len() as f64 > attachments::attachable_max_bytes(&cap_ext) {
                        return Err(attachments::tm(lang, "errFileTooLarge").to_owned());
                    }
                    let text = match engine.parse_file_text(&path) {
                        Ok(text) => text,
                        Err(error) if !error.is_empty() => return Err(error),
                        Err(_) => return Err(attachments::tm(lang, "errParseFailed").to_owned()),
                    };
                    cache.lock().unwrap_or_else(PoisonError::into_inner).put(
                        &path,
                        stamp,
                        text.clone(),
                    );
                    Ok(text)
                })();
                reply.reply(Ok(match text {
                    Ok(text) => attachments::text_page(&name, &text, &offset, &max_chars),
                    Err(message) => attachments::read_error(message),
                }));
            }));
        }),
    );
}

pub fn files_read_image(app: &App, _cx: &CallContext, args: Args) -> Reply {
    let path = args.str(0).unwrap_or("");
    let name = basename(path, None);
    let Some(mime) = attachments::image_mime(&attachments::last_segment(&name)) else {
        return Ok(attachments::read_error(format!(
            "{name}: {}",
            attachments::tm(app.lang(), "errNotImage")
        )));
    };
    let lang = app.lang();
    let Ok(meta) = fs::metadata(path) else {
        return Ok(attachments::read_error(format!(
            "{name}: {}",
            attachments::tm(lang, "errUnreadable")
        )));
    };
    if meta.len() > attachments::IMAGE_MAX_BYTES {
        return Ok(attachments::read_error(format!(
            "{name}: {}",
            attachments::tm(lang, "errImageTooLarge")
        )));
    }
    Ok(match fs::read(path) {
        Ok(bytes) => crate::value::obj([
            ("ok", IpcValue::Bool(true)),
            ("base64", string(jscompat::base64(&bytes))),
            ("mime", string(mime)),
        ]),
        Err(_) => attachments::read_error(format!(
            "{name}: {}",
            attachments::tm(lang, "errUnreadable")
        )),
    })
}
