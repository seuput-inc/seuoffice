//! Chat attachments of `html-main.ts`, built on `crate::attachments`
//! (`shell_ipc_common::attachments`). Picking, adding and reading are the
//! shared attachment service's (`@seuoffice/electron-utils/ai-attachments`);
//! a pasted picture is saved by the editor's own `savePastedImage`, with its
//! own count.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use jscompat::node_path::host::{basename, extname};
use main_core::packages::i18n::{Lang, normalize_lang};
use shell_contract::IpcValue;
use shell_contract::runtime::{PathName, Services};

use super::{HtmlEditors, HtmlEngineHost};
use crate::attachments::{
    AttachState, attachable_max_bytes, collect_attachments, diagram_picture_ext_of_name, ext_of,
    format_text_page, is_attachable, is_image, js_number, own_pasted_seq, paste_attachment,
    pick_dialog_options, read_error, read_image_attachment, stamp_of, tm,
};
use crate::kit::{self, Entry, IntoIpc};

fn lang_of(editors: &HtmlEditors) -> Lang {
    normalize_lang(Some(&editors.docs.lang()))
}

fn diagram_ext(engine: &HtmlEngineHost, path: &str) -> Option<&'static str> {
    match engine.diagram_picture_ext_of(Path::new(path)).as_deref() {
        Some("drawio.svg") => Some("drawio.svg"),
        Some("drawio.png") => Some("drawio.png"),
        _ => None,
    }
}

pub(super) fn entries(
    services: &Services,
    editors: &Rc<HtmlEditors>,
    engine: HtmlEngineHost,
) -> Vec<Entry> {
    let state: Rc<RefCell<AttachState>> = Rc::default();
    let shared = (Rc::clone(editors), engine, services.clone(), state);

    shell_ipc_common::ipc_routes!(shared, {
        later "html:files-pick" => |(e, en, sv, _), cx, _, responder| {
            let lang = lang_of(e);
            let picked = e.docs.open_dialog(cx.sender.view, pick_dialog_options(lang), None);
            let Some(paths) = picked.filter(|p| !p.is_empty()) else {
                return responder.reply(Ok(IpcValue::Null));
            };
            let ipc_paths: Vec<IpcValue> = paths.into_iter().map(IntoIpc::into_ipc).collect();
            let en = en.clone();
            kit::on_worker(
                sv,
                move || collect_attachments(&ipc_paths, lang, |p| diagram_ext(&en, p)),
                move |result| responder.reply(Ok(result)),
            );
        },
        later "html:files-add" => |(e, en, sv, _), _, args, responder| {
            let paths = match args.get(0) {
                IpcValue::Array(items) => items.clone(),
                _ => Vec::new(),
            };
            let (en, lang) = (en.clone(), lang_of(e));
            kit::on_worker(
                sv,
                move || collect_attachments(&paths, lang, |p| diagram_ext(&en, p)),
                move |result| responder.reply(Ok(result)),
            );
        },
        later "html:files-add-pasted-image" => |(e, en, sv, st), _, args, responder| {
            let lang = lang_of(e);
            let temp = sv.paths.path(PathName::Temp);
            let now = e.docs.now_ms();
            let mut st = st.borrow_mut();
            let reply = paste_attachment(
                &mut st,
                &temp,
                now,
                lang,
                args.get(0),
                args.get(1),
                own_pasted_seq,
                |p| diagram_ext(en, p),
            );
            responder.reply(reply);
        },
        later "html:files-read" => |(e, en, sv, st), cx, args, responder| {
            let lang = lang_of(e);
            let Some(file_path) = args.str(0).filter(|p| !p.is_empty()).map(str::to_owned) else {
                return responder.reply(Ok(read_error(tm(lang, "errUnreadable"))));
            };
            let name = basename(&file_path, None);
            let ext = diagram_ext(en, &file_path).map_or_else(|| ext_of(&name), str::to_owned);
            if !is_attachable(&ext) {
                return responder.reply(Ok(read_error(
                    tm(lang, "errUnsupportedExt").replace("{ext}", &ext),
                )));
            }
            if is_image(&ext) {
                return responder.reply(Ok(read_error(tm(lang, "errImageNoText"))));
            }
            let view = cx.sender.view;
            let (offset, max_chars) = (js_number(args.get(1)), js_number(args.get(2)));
            let (editors, en, sv, st) = (Rc::clone(e), en.clone(), sv.clone(), Rc::clone(st));
            let shell = e.shell.clone();
            let guard_path = file_path.clone();
            shell.assert_file_saved(
                &guard_path,
                Box::new(move |result| {
                    if editors.docs.is_destroyed(view) {
                        return;
                    }
                    if let Err(error) = result {
                        return responder.reply(Ok(read_error(error)));
                    }
                    let stat = match std::fs::metadata(&file_path) {
                        Ok(stat) => stat,
                        Err(error) => {
                            let msg = main_core::node_fs::node_error(&error, "stat", &file_path).message;
                            return responder.reply(Ok(read_error(msg)));
                        }
                    };
                    let stamp = stamp_of(&stat);
                    let cached = st.borrow_mut().text_cache.get_recent(&file_path, &stamp);
                    if let Some(text) = cached {
                        return responder.reply(Ok(format_text_page(&name, &text, offset, max_chars)));
                    }
                    let cap_ext = diagram_picture_ext_of_name(&file_path)
                        .map_or_else(|| extname(&file_path), str::to_owned);
                    if stat.len() as f64 > attachable_max_bytes(&cap_ext) {
                        return responder.reply(Ok(read_error(tm(lang, "errFileTooLarge"))));
                    }
                    let (en, st) = (en.clone(), Rc::clone(&st));
                    let path = file_path.clone();
                    kit::on_worker(
                        &sv,
                        move || en.parse_file_to_text(Path::new(&path)),
                        move |parsed| {
                            if editors.docs.is_destroyed(view) {
                                return;
                            }
                            let text = match parsed {
                                p if p.ok && p.kind.as_deref() == Some("text") && p.text.is_some() => {
                                    p.text.unwrap_or_default()
                                }
                                p => {
                                    let error = p
                                        .error
                                        .filter(|e| !p.damaged && !e.is_empty())
                                        .unwrap_or_else(|| tm(lang, "errParseFailed").to_owned());
                                    return responder.reply(Ok(read_error(error)));
                                }
                            };
                            st.borrow_mut().text_cache.put(&file_path, stamp, text.clone());
                            responder.reply(Ok(format_text_page(&name, &text, offset, max_chars)));
                        },
                    );
                }),
            );
        },
        later "html:files-read-image" => |(e, _, sv, _), _, args, responder| {
            let file_path = args.str(0).unwrap_or_default().to_owned();
            let lang = lang_of(e);
            kit::on_worker(
                sv,
                move || read_image_attachment(&file_path, lang),
                move |result| responder.reply(Ok(result)),
            );
        },
    })
}
