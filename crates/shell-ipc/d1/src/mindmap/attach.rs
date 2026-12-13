//! `ai-attachments.ts` and the fetch of `ai-image.ts`: the AI panel's
//! attachments, the provisional name of an untitled map, and a picture by
//! address.

use std::fs;

use jscompat::node_path::host::{basename, extname};
use main_core::node_fs::node_error;
use main_core::packages::electron_utils::dialog_memory::show_open_dialog_with_memory;
use main_core::packages::electron_utils::fetch_image_bytes::fetch_image_bytes;
use main_core::packages::i18n::Lang;
use shell_contract::IpcValue;
use shell_contract::ipc::Responder;
use shell_contract::runtime::PathName;

use super::app::{MindmapApp, now_ms};
use super::hosts::FileParseHost;
use super::util::{one_line, slice};
use crate::attachments::{self, PastedOutcome, Policy};
use crate::host::{HostDialog, path_string};
use crate::route::Route;
use crate::value::{Args, string};

struct MindmapPolicy<'a>(&'a FileParseHost);

impl Policy for MindmapPolicy<'_> {
    fn is_attachable(&self, ext: &str) -> bool {
        self.0.attachable_exts().iter().any(|e| e == ext)
    }

    fn is_image(&self, ext: &str) -> bool {
        self.0.attachable_image_exts().iter().any(|e| e == ext)
    }

    fn max_bytes(&self, ext: &str) -> f64 {
        self.0.attachable_max_bytes(ext) as f64
    }

    fn image_max_bytes(&self) -> u64 {
        self.0.attachable_image_max_bytes()
    }

    fn too_large(&self, lang: Lang, ext: &str) -> String {
        attachments::too_large_for(lang, self.max_bytes(ext))
    }

    fn image_too_large(&self, lang: Lang) -> String {
        attachments::image_too_large(lang, self.image_max_bytes() as f64)
    }

    fn diagram_picture_ext(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.diagram_picture_ext_of(path))
    }

    fn cap_ext(&self, path: &str) -> String {
        self.0
            .diagram_picture_ext_of_name(path)
            .unwrap_or_else(|| extname(path))
    }
}

fn files_read(app: &MindmapApp, args: Args, responder: Responder) {
    let lang = app.lang();
    let path = match args.get(0) {
        IpcValue::String(path) if !path.is_empty() => path.clone(),
        _ => {
            return responder.reply(Ok(attachments::read_error(attachments::tm(
                lang,
                "errUnreadable",
            ))));
        }
    };
    let name = basename(&path, None);
    let policy = MindmapPolicy(&app.0.parse);
    let ext = attachments::resolved_ext(&policy, &path, &name).unwrap_or_default();
    if !policy.is_attachable(&ext) {
        return responder.reply(Ok(attachments::read_error(attachments::unsupported_ext(
            lang, &ext,
        ))));
    }
    if policy.is_image(&ext) {
        return responder.reply(Ok(attachments::read_error(attachments::tm(
            lang,
            "errImageNoText",
        ))));
    }
    let offset = args.get(1).clone();
    let max_chars = args.get(2).clone();
    let core = app.0.services.core.clone();
    app.0.shell.assert_file_saved(
        path.clone(),
        Box::new(move |result| {
            core.post(Box::new(move || {
                super::with_app(|app| match result {
                    Ok(()) => files_read_checked(app, path, name, offset, max_chars, responder),
                    Err(message) => responder.reply(Ok(attachments::read_error(message))),
                });
            }));
        }),
    );
}

fn files_read_checked(
    app: &MindmapApp,
    path: String,
    name: String,
    offset: IpcValue,
    max_chars: IpcValue,
    responder: Responder,
) {
    let lang = app.lang();
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) => {
            return responder.reply(Ok(attachments::read_error(
                node_error(&error, "stat", &path).message,
            )));
        }
    };
    let stamp = attachments::mtime_stamp(&meta);
    let cached = app
        .0
        .state
        .borrow_mut()
        .text_cache
        .get_recent(&path, &stamp);
    if let Some(text) = cached {
        return responder.reply(Ok(attachments::text_page(
            &name, &text, &offset, &max_chars,
        )));
    }
    let policy = MindmapPolicy(&app.0.parse);
    let cap_ext = policy.cap_ext(&path);
    if meta.len() > app.0.parse.attachable_max_bytes(&cap_ext) {
        return responder.reply(Ok(attachments::read_error(attachments::tm(
            lang,
            "errFileTooLarge",
        ))));
    }
    let engine = app.0.parse.clone();
    let parse_path = path.clone();
    app.offload(
        move || engine.parse_file_to_text(&parse_path),
        move |app, parsed| {
            let text = match (parsed.ok, parsed.kind.as_deref(), parsed.text) {
                (true, Some("text"), Some(text)) => text,
                _ => {
                    let message = match parsed.error {
                        Some(error) if !parsed.damaged && !error.is_empty() => error,
                        _ => attachments::tm(lang, "errParseFailed").to_owned(),
                    };
                    return responder.reply(Ok(attachments::read_error(message)));
                }
            };
            app.0
                .state
                .borrow_mut()
                .text_cache
                .put(&path, stamp, text.clone());
            responder.reply(Ok(attachments::text_page(
                &name, &text, &offset, &max_chars,
            )))
        },
    );
}

fn files_pick(app: &MindmapApp, view: shell_contract::ViewId) -> IpcValue {
    let lang = app.lang();
    let options = attachments::pick_dialog_options(lang, app.0.parse.attachable_exts());
    let parent = app.window_of(view);
    let picked = {
        let mut memory = app
            .0
            .shared
            .dialog_memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut dialog = HostDialog::new(&*app.0.dialogs);
        show_open_dialog_with_memory(&mut memory, &mut dialog, parent.as_ref(), &options, None)
    };
    let Some(paths) = attachments::picked_paths(&picked) else {
        return IpcValue::Null;
    };
    attachments::collect_attachments(&MindmapPolicy(&app.0.parse), lang, &paths)
}

pub(super) fn routes(app: &MindmapApp) -> Vec<Route> {
    let app = app.clone();
    shell_ipc_common::ipc_routes!(app, {
        invoke "mindmap:files-pick" => |a, cx, _args| Ok(files_pick(a, cx.sender.view)),
        invoke "mindmap:files-add" => |a, _cx, args| {
            let policy = MindmapPolicy(&a.0.parse);
            Ok(match args.get(0) {
                IpcValue::Array(paths) => attachments::collect_attachments(&policy, a.lang(), paths),
                _ => attachments::collect_attachments(&policy, a.lang(), []),
            })
        },
        invoke "mindmap:files-add-pasted-image" => |a, _cx, args| {
            let lang = a.lang();
            let temp = a.0.services.paths.path(PathName::Temp);
            let now = now_ms();
            let policy = MindmapPolicy(&a.0.parse);
            match attachments::save_pasted_image(
                &temp,
                now,
                args.get(0),
                args.get(1),
                |ext| policy.is_image(ext),
                Some(policy.image_max_bytes()),
                |dir| {
                    if !std::mem::replace(&mut a.0.state.borrow_mut().pasted_pruned, true) {
                        attachments::prune_pasted_dir(dir, now);
                    }
                },
                attachments::next_shared_pasted_seq,
            )? {
                PastedOutcome::Saved(path) => {
                    Ok(attachments::collect_attachments(&policy, lang, [&string(path)]))
                }
                PastedOutcome::NotImage => Ok(attachments::rejected(attachments::tm(lang, "errNotImage"))),
                PastedOutcome::TooLarge => {
                    Ok(attachments::rejected(&policy.image_too_large(lang)))
                }
            }
        },
        later "mindmap:files-read" => |a, _cx, args, responder| files_read(a, args, responder),
        invoke "mindmap:files-read-image" => |a, _cx, args| {
            Ok(attachments::read_image(
                &MindmapPolicy(&a.0.parse),
                args.str(0).unwrap_or(""),
                a.lang(),
            ))
        },
        send "mindmap:provisional-title" => |a, cx, args| {
            let view = cx.sender.view;
            let Some(title) = args.str(0) else {
                return Ok(());
            };
            if a.file_path(view).is_some() {
                return Ok(());
            }
            let clean = slice(&one_line(title), 0, 80);
            if !clean.is_empty() {
                a.0.shell.provisional_title(view, &clean);
            }
            Ok(())
        },
        later "mindmap:fetch-image" => |a, _cx, args, responder| {
            let net = a.0.net.clone();
            let tmpdir = path_string(a.0.services.paths.path(PathName::Temp));
            let url = args.str(0).map(str::to_owned);
            a.offload(
                move || {
                    let mut resolver = net.resolver();
                    let mut fetcher = net.fetcher();
                    fetch_image_bytes(&mut *resolver, &mut *fetcher, &tmpdir, url.as_deref())
                },
                move |_app, image| {
                    responder.reply(Ok(match image {
                        Some(image) => super::preview::image_value(image),
                        None => IpcValue::Null,
                    }))
                },
            );
        },
    })
}
