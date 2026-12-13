//! Chat attachment channels of the Hangul editor (`apps/hwp/src/main/attachments-ipc.ts`),
//! built on `crate::attachments` (`shell_ipc_common::attachments`). All but
//! `hwp:files-read-document` are the shared attachment service's
//! (`@seuoffice/electron-utils/ai-attachments`).

use std::cell::RefCell;
use std::fs;
use std::io::Read;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use jscompat::node_path::host::{basename, extname};
use main_core::node_fs::{node_error, node_error_fd};
use main_core::packages::electron_utils::dialog_memory::{
    DialogMemory, show_open_dialog_with_memory,
};
use main_core::packages::i18n::{Lang, normalize_lang};
use shell_contract::hosts::{ContentsHost, DialogsHost};
use shell_contract::ipc::RegisterError;
use shell_contract::runtime::{PathName, Services};
use shell_contract::{Batch, IpcValue};

use super::{FileDialogs, HwpEngine, HwpEngineHost, HwpShell, HwpShellHost};
use crate::attachments::{
    AttachState, MAX_BYTES, assert_open_files_saved, attachable_max_bytes, collect_attachments,
    diagram_picture_ext_of_name, ext_of, format_text_page, is_attachable, is_image, js_number,
    last_ext, paste_attachment, path_type_error, pick_dialog_options, picked_paths, read_error,
    read_image_attachment, shared_pasted_seq, stamp_of, tm,
};
use crate::kit::{self, Entry, IntoIpc, obj};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(test, feature = "probe")), allow(dead_code))]
pub enum ParsedFileKind {
    Text,
    Image,
    Unsupported,
}

/// `ParsedFile` of `parseFileToText`, the members the attachment reader reads
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFile {
    pub ok: bool,
    pub kind: ParsedFileKind,
    pub text: Option<String>,
    pub error: Option<String>,
    pub damaged: bool,
}

fn exceeds_max_bytes(size: u64, ext: &str) -> bool {
    (size as f64) > attachable_max_bytes(ext)
}

fn tm_ext(lang: Lang, ext: &str) -> String {
    tm(lang, "errUnsupportedExt").replace("{ext}", ext)
}

fn diagram_picture_ext_of(engine: &dyn HwpEngine, path: &str) -> Option<&'static str> {
    let name = basename(path, None);
    let ext = diagram_picture_ext_of_name(&name)?;
    let no_original = (|| {
        if fs::metadata(path).ok()?.len() > MAX_BYTES {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        Some(engine.diagram_picture_has_no_original(name, bytes))
    })()
    .unwrap_or(false);
    (!no_original).then_some(ext)
}

fn lang_of(shell: &dyn HwpShell) -> Lang {
    normalize_lang(Some(&shell.ui_lang()))
}

fn parsed_text(parsed: ParsedFile, lang: Lang) -> Result<String, String> {
    match parsed {
        ParsedFile {
            ok: true,
            kind: ParsedFileKind::Text,
            text: Some(text),
            ..
        } => Ok(text),
        ParsedFile { damaged, error, .. } => Err(error
            .filter(|e| !damaged && !e.is_empty())
            .unwrap_or_else(|| tm(lang, "errParseFailed").to_owned())),
    }
}

fn read_file_sync(path: &str) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(path).map_err(|e| node_error(&e, "open", path).message)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| node_error_fd(&e, "read").message)?;
    Ok(bytes)
}

#[derive(Clone)]
struct HwpAttach {
    services: Services,
    dialog_memory: Arc<Mutex<DialogMemory>>,
    engine: HwpEngineHost,
    dialogs: DialogsHost,
    contents: ContentsHost,
    shell: HwpShellHost,
    state: Rc<RefCell<AttachState>>,
}

pub(super) fn entries(services: &Services) -> Result<Vec<Entry>, RegisterError> {
    let shared = HwpAttach {
        services: services.clone(),
        dialog_memory: services.hosts.need::<Arc<Mutex<DialogMemory>>>(Batch::D2)?,
        engine: services.hosts.need::<HwpEngineHost>(Batch::D2)?,
        dialogs: services.hosts.need::<DialogsHost>(Batch::D2)?,
        contents: services.hosts.need::<ContentsHost>(Batch::D2)?,
        shell: services.hosts.need::<HwpShellHost>(Batch::D2)?,
        state: Rc::default(),
    };

    Ok(shell_ipc_common::ipc_routes!(shared, {
        invoke "hwp:files-pick" => |s, cx, _args| {
            let lang = lang_of(&*s.shell);
            let parent = s
                .contents
                .window_of(cx.sender.view)
                .or_else(|| s.shell.focused_window());
            let picked = show_open_dialog_with_memory(
                &mut s.dialog_memory.lock().unwrap_or_else(|e| e.into_inner()),
                &mut FileDialogs(Arc::clone(&s.dialogs)),
                parent.as_ref(),
                &pick_dialog_options(lang),
                None,
            );
            Ok(match picked_paths(&picked) {
                Some(paths) => {
                    collect_attachments(&paths, lang, |p| diagram_picture_ext_of(&*s.engine, p))
                }
                None => IpcValue::Null,
            })
        },
        invoke "hwp:files-add" => |s, _cx, args| {
            let paths = match args.get(0) {
                IpcValue::Array(items) => items.as_slice(),
                _ => &[],
            };
            Ok(collect_attachments(paths, lang_of(&*s.shell), |p| {
                diagram_picture_ext_of(&*s.engine, p)
            }))
        },
        invoke "hwp:files-add-pasted-image" => |s, _cx, args| {
            let lang = lang_of(&*s.shell);
            let temp = s.services.paths.path(PathName::Temp);
            let now = s.shell.now_ms();
            let mut state = s.state.borrow_mut();
            paste_attachment(
                &mut state,
                &temp,
                now,
                lang,
                args.get(0),
                args.get(1),
                shared_pasted_seq,
                |p| diagram_picture_ext_of(&*s.engine, p),
            )
        },
        later "hwp:files-read" => |s, cx, args, responder| {
            let lang = lang_of(&*s.shell);
            let Some(path) = args.str(0).filter(|p| !p.is_empty()) else {
                return responder.reply(Ok(read_error(tm(lang, "errUnreadable"))));
            };
            let path = path.to_owned();
            let name = basename(&path, None);
            let ext = diagram_picture_ext_of(&*s.engine, &path)
                .map_or_else(|| ext_of(&name), str::to_owned);
            if !is_attachable(&ext) {
                return responder.reply(Ok(read_error(tm_ext(lang, &ext))));
            }
            if is_image(&ext) {
                return responder.reply(Ok(read_error(tm(lang, "errImageNoText"))));
            }
            let (offset, max_chars) = (js_number(args.get(1)), js_number(args.get(2)));
            let view = cx.sender.view;
            let services = s.services.clone();
            let state = Rc::clone(&s.state);
            let parser = Arc::clone(&s.engine);
            s.engine.open_files(Box::new(move |files| {
                if services.views.sender_of(view).is_none() {
                    return;
                }
                if let Err(error) = assert_open_files_saved(files, &path) {
                    return responder.reply(Ok(read_error(error)));
                }
                let stat = match fs::metadata(&path) {
                    Ok(stat) => stat,
                    Err(e) => return responder.reply(Ok(read_error(node_error(&e, "stat", &path).message))),
                };
                let stamp = stamp_of(&stat);
                let cached = state.borrow_mut().text_cache.get_recent(&path, &stamp);
                if let Some(text) = cached {
                    return responder.reply(Ok(format_text_page(&name, &text, offset, max_chars)));
                }
                let cap_ext = diagram_picture_ext_of_name(&path)
                    .map_or_else(|| extname(&path), str::to_owned);
                if exceeds_max_bytes(stat.len(), &cap_ext) {
                    return responder.reply(Ok(read_error(tm(lang, "errFileTooLarge"))));
                }
                let parse_path = path.clone();
                let views = services.views.clone();
                kit::on_worker(
                    &services,
                    move || parser.parse_file_to_text(parse_path),
                    move |parsed| {
                        if views.sender_of(view).is_none() {
                            return;
                        }
                        responder.reply(Ok(match parsed_text(parsed, lang) {
                            Err(error) => read_error(error),
                            Ok(text) => {
                                state.borrow_mut().text_cache.put(&path, stamp, text.clone());
                                format_text_page(&name, &text, offset, max_chars)
                            }
                        }))
                    },
                );
            }));
        },
        invoke "hwp:files-read-image" => |s, _cx, args| {
            Ok(read_image_attachment(args.str(0).unwrap_or_default(), lang_of(&*s.shell)))
        },
        later "hwp:files-read-document" => |s, cx, args, responder| {
            let Some(path) = args.str(0) else {
                return responder.reply(Err(path_type_error(args.get(0))));
            };
            let path = path.to_owned();
            let lang = lang_of(&*s.shell);
            let name = basename(&path, None);
            let ext = last_ext(&name);
            if ext != "hwp" && ext != "hwpx" {
                return responder.reply(Ok(read_error(format!(
                    "{name} is not an .hwp or .hwpx file: only those can be read for their formatting (read_attachment reads its text)"
                ))));
            }
            let view = cx.sender.view;
            let services = s.services.clone();
            let checker = Arc::clone(&s.engine);
            s.engine.open_files(Box::new(move |files| {
                if services.views.sender_of(view).is_none() {
                    return;
                }
                let checked = (|| {
                    assert_open_files_saved(files, &path)?;
                    let stat =
                        fs::metadata(&path).map_err(|e| node_error(&e, "stat", &path).message)?;
                    if exceeds_max_bytes(stat.len(), &ext) {
                        return Err(tm(lang, "errFileTooLarge").to_owned());
                    }
                    Ok(())
                })();
                if let Err(error) = checked {
                    return responder.reply(Ok(read_error(error)));
                }
                let views = services.views.clone();
                kit::on_worker(
                    &services,
                    move || {
                        let bytes = read_file_sync(&path)?;
                        let bytes = checker.checked_hwp_bytes(bytes, ext)?;
                        Ok::<_, String>(jscompat::base64(&bytes))
                    },
                    move |result| {
                        if views.sender_of(view).is_none() {
                            return;
                        }
                        responder.reply(Ok(match result {
                            Ok(base64) => obj([("ok", true.into_ipc()), ("base64", base64.into_ipc())]),
                            Err(error) => read_error(error),
                        }))
                    },
                );
            }));
        },
    }))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;
    use shell_contract::runtime::Services;
    use shell_contract::{BytesKind, Provided, Surface, WindowId};

    use super::*;
    use crate::testing::{HostCall, Rt};

    fn reg(services: &Services, _provided: &Rc<Provided>) -> Result<Vec<Entry>, RegisterError> {
        super::entries(services)
    }

    fn rt(case: serde_json::Value) -> Rt {
        let mut rt = Rt::new(|h| crate::hwp::fakes(h, &case));
        rt.register(reg).unwrap();
        rt
    }

    fn s(text: &str) -> IpcValue {
        IpcValue::String(text.to_owned())
    }

    fn strs(items: &[&str]) -> IpcValue {
        IpcValue::Array(items.iter().map(|i| s(i)).collect())
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> String {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// a file of `len` bytes without writing them
    fn sparse(dir: &Path, name: &str, len: u64) -> String {
        let path = dir.join(name);
        fs::File::create(&path).unwrap().set_len(len).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn add(rt: &mut Rt, paths: &[&str]) -> IpcValue {
        let from = rt.view(1, Surface::Hwp);
        rt.invoke_now("hwp:files-add", from, vec![strs(paths)])
            .unwrap()
    }

    fn rejected(result: &IpcValue) -> Vec<String> {
        match kit::field(result, "rejected") {
            IpcValue::Array(items) => items
                .iter()
                .map(|i| kit::as_str(i).unwrap().to_owned())
                .collect(),
            other => panic!("rejected is {other:?}"),
        }
    }

    fn accepted_names(result: &IpcValue) -> Vec<(String, String)> {
        match kit::field(result, "accepted") {
            IpcValue::Array(items) => items
                .iter()
                .map(|m| {
                    (
                        kit::as_str(kit::field(m, "name")).unwrap().to_owned(),
                        kit::as_str(kit::field(m, "ext")).unwrap().to_owned(),
                    )
                })
                .collect(),
            other => panic!("accepted is {other:?}"),
        }
    }

    #[test]
    fn add_splits_files_into_accepted_and_rejected_with_the_reasons() {
        let mut rt = rt(json!({}));
        let dir = rt.dir.clone();
        let ok = write(&dir, "Notes.TXT", b"hello");
        let exe = write(&dir, "tool.exe", b"MZ");
        fs::create_dir(dir.join("folder.txt")).unwrap();
        let folder = dir.join("folder.txt").to_string_lossy().into_owned();
        let missing = dir.join("gone.md").to_string_lossy().into_owned();
        let big_png = sparse(&dir, "big.png", 5 * 1024 * 1024 + 1);
        let big_txt = sparse(&dir, "big.txt", 50 * 1024 * 1024 + 1);
        // a zip-based document is read at any size
        let big_docx = sparse(&dir, "big.docx", 60 * 1024 * 1024);
        let from = rt.view(1, Surface::Hwp);

        let reply = rt
            .invoke_now(
                "hwp:files-add",
                from,
                vec![IpcValue::Array(vec![
                    s(&ok),
                    s(&exe),
                    IpcValue::Number(7.0),
                    s(&folder),
                    s(&missing),
                    s(&big_png),
                    s(&big_txt),
                    s(&big_docx),
                ])],
            )
            .unwrap();

        assert_eq!(
            accepted_names(&reply),
            vec![
                ("Notes.TXT".to_owned(), "txt".to_owned()),
                ("big.docx".to_owned(), "docx".to_owned())
            ]
        );
        assert_eq!(
            rejected(&reply),
            vec![
                "tool.exe: .exe files are not supported",
                "folder.txt: not a file",
                "gone.md: cannot be read",
                "big.png: image exceeds the 5MB limit",
                "big.txt: exceeds the 50MB limit",
            ]
        );
        let first = match kit::field(&reply, "accepted") {
            IpcValue::Array(items) => items[0].clone(),
            _ => unreachable!(),
        };
        assert_eq!(
            first,
            obj([
                ("path", s(&ok)),
                ("name", s("Notes.TXT")),
                ("ext", s("txt")),
                ("sizeBytes", IpcValue::Number(5.0)),
            ])
        );
    }

    #[test]
    fn add_takes_a_list_only() {
        let mut rt = rt(json!({}));
        let from = rt.view(1, Surface::Hwp);
        let reply = rt
            .invoke_now("hwp:files-add", from, vec![s("not-a-list")])
            .unwrap();
        assert_eq!(
            reply,
            obj([
                ("accepted", IpcValue::Array(vec![])),
                ("rejected", IpcValue::Array(vec![]))
            ])
        );
    }

    #[test]
    fn a_draw_io_picture_is_a_diagram_only_when_it_holds_the_diagram() {
        let mut rt = rt(json!({ "diagram_picture_has_no_original": [false, true] }));
        let dir = rt.dir.clone();
        let holds = write(&dir, "a.drawio.png", b"png");
        let plain = write(&dir, "b.drawio.png", b"png");
        let reply = add(&mut rt, &[&holds, &plain]);
        assert_eq!(
            accepted_names(&reply),
            vec![
                ("a.drawio.png".to_owned(), "drawio.png".to_owned()),
                ("b.drawio.png".to_owned(), "png".to_owned())
            ]
        );
    }

    #[test]
    fn errors_come_in_the_ui_language() {
        let mut rt = rt(json!({ "ui_lang": "ko" }));
        let exe = write(&rt.dir.clone(), "tool.exe", b"MZ");
        let reply = add(&mut rt, &[&exe]);
        let expected = format!("tool.exe: {}", tm_ext(Lang::Ko, "exe"));
        assert_eq!(rejected(&reply), vec![expected.clone()]);
        assert_ne!(expected, "tool.exe: .exe files are not supported");
    }

    #[test]
    fn size_caps_follow_the_extension() {
        assert!(exceeds_max_bytes(51 * 1024 * 1024, "txt"));
        assert!(!exceeds_max_bytes(50 * 1024 * 1024, ".TXT"));
        assert!(!exceeds_max_bytes(u64::MAX, "hwpx"));
        assert!(exceeds_max_bytes(51 * 1024 * 1024, "hwp"));
        assert!(exceeds_max_bytes(5 * 1024 * 1024 + 1, "jpg"));
        assert!(!exceeds_max_bytes(5 * 1024 * 1024, "jpg"));
    }

    #[test]
    fn pasted_images_are_saved_under_temp_and_counted() {
        let mut rt = rt(json!({}));
        let from = rt.view(1, Surface::Hwp);
        let png = IpcValue::Bytes(BytesKind::ArrayBuffer, vec![1, 2, 3]);

        let first = rt
            .invoke_now("hwp:files-add-pasted-image", from, vec![png, s("PNG")])
            .unwrap();
        let second = rt
            .invoke_now(
                "hwp:files-add-pasted-image",
                from,
                vec![
                    IpcValue::Bytes(BytesKind::Uint8Array, vec![9; 10]),
                    s("jpg"),
                ],
            )
            .unwrap();

        let path_of = |reply: &IpcValue| match kit::field(reply, "accepted") {
            IpcValue::Array(items) => kit::as_str(kit::field(&items[0], "path"))
                .unwrap()
                .to_owned(),
            other => panic!("accepted is {other:?}"),
        };
        let (p1, p2) = (path_of(&first), path_of(&second));
        let dir = rt.dir.join("temp").join("seuoffice-pasted");
        let name1 = Path::new(&p1)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let name2 = Path::new(&p2)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(Path::new(&p1).parent().unwrap(), dir);
        // pasted-YYYYMMDD-HHMMSS-<seq>.<ext>
        let shape = |name: &str, seq: &str, ext: &str| {
            let tail = format!("-{seq}.{ext}");
            let stamp = name
                .strip_prefix("pasted-")
                .and_then(|rest| rest.strip_suffix(tail.as_str()))
                .unwrap_or_else(|| panic!("{name}"));
            assert_eq!(stamp.len(), 15, "{name}");
            assert_eq!(stamp.as_bytes()[8], b'-', "{name}");
            assert!(
                stamp
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 8 || b.is_ascii_digit())
            );
        };
        shape(&name1, "1", "png");
        shape(&name2, "2", "jpg");
        assert_eq!(fs::read(&p1).unwrap(), vec![1, 2, 3]);
        assert_eq!(fs::read(&p2).unwrap(), vec![9; 10]);
        assert_eq!(accepted_names(&first), vec![(name1, "png".to_owned())]);
        assert_eq!(rejected(&first), Vec::<String>::new());
    }

    #[test]
    fn pasted_images_that_cannot_be_kept_say_why() {
        let mut rt = rt(json!({}));
        let from = rt.view(1, Surface::Hwp);
        let mut paste = |data: IpcValue, ext: IpcValue| {
            let reply = rt
                .invoke_now("hwp:files-add-pasted-image", from, vec![data, ext])
                .unwrap();
            assert_eq!(accepted_names(&reply), vec![]);
            rejected(&reply)
        };
        let bytes = |n: usize| IpcValue::Bytes(BytesKind::ArrayBuffer, vec![0; n]);
        assert_eq!(
            paste(bytes(4), s("bmp")),
            vec!["not a supported image type"]
        );
        assert_eq!(
            paste(bytes(4), IpcValue::Undefined),
            vec!["not a supported image type"]
        );
        assert_eq!(
            paste(bytes(0), s("png")),
            vec!["not a supported image type"]
        );
        assert_eq!(
            paste(s("bytes"), s("png")),
            vec!["not a supported image type"]
        );
        assert_eq!(
            paste(bytes(5 * 1024 * 1024 + 1), s("png")),
            vec!["image exceeds the 5MB limit"]
        );
        // a refused paste leaves no file and does not advance the counter
        assert!(!rt.dir.join("temp").join("seuoffice-pasted").exists());
    }

    #[test]
    fn pick_answers_the_chosen_files_or_null() {
        let mut rt = rt(json!({}));
        let from = rt.view(3, Surface::Hwp);
        let dir = rt.dir.clone();
        let a = write(&dir, "a.txt", b"a");
        let b = write(&dir, "b.exe", b"b");
        {
            let mut script = rt.script();
            script
                .open
                .push_back(Some(vec![a.clone().into(), b.clone().into()]));
            script.open.push_back(None);
            script.open.push_back(Some(vec![]));
        }

        let picked = rt.invoke_now("hwp:files-pick", from, vec![]).unwrap();
        assert_eq!(
            accepted_names(&picked),
            vec![("a.txt".to_owned(), "txt".to_owned())]
        );
        assert_eq!(
            rejected(&picked),
            vec!["b.exe: .exe files are not supported"]
        );
        assert_eq!(
            rt.invoke_now("hwp:files-pick", from, vec![]).unwrap(),
            IpcValue::Null
        );
        assert_eq!(
            rt.invoke_now("hwp:files-pick", from, vec![]).unwrap(),
            IpcValue::Null
        );

        let calls = rt.script().calls.clone();
        let HostCall::Open(parent, first) = &calls[0] else {
            panic!("{calls:?}")
        };
        assert_eq!(*parent, Some(WindowId(3)));
        assert_eq!(first.title.as_deref(), Some("Add Attachments"));
        assert_eq!(first.properties, vec!["openFile", "multiSelections"]);
        assert_eq!(first.filters[0].name, "Supported Files");
        assert_eq!(first.filters[0].extensions[0], "txt");
        assert!(
            first.filters[0]
                .extensions
                .iter()
                .any(|e| e == "drawio.png")
        );
        assert_eq!(first.filters[1].name, "All Files");
        assert_eq!(first.filters[1].extensions, vec!["*"]);
        // the next dialog opens where the last pick was
        let HostCall::Open(_, second) = &calls[1] else {
            panic!("{calls:?}")
        };
        assert_eq!(second.default_path.as_deref(), Some(dir.as_path()));
    }

    fn read(rt: &mut Rt, path: &str, offset: IpcValue, max: IpcValue) -> IpcValue {
        let from = rt.view(1, Surface::Hwp);
        rt.invoke_now("hwp:files-read", from, vec![s(path), offset, max])
            .unwrap()
    }

    fn num(n: f64) -> IpcValue {
        IpcValue::Number(n)
    }

    fn read_ok(name: &str, total: f64, offset: f64, text: &str) -> IpcValue {
        obj([
            ("ok", IpcValue::Bool(true)),
            ("name", s(name)),
            ("totalChars", num(total)),
            ("offset", num(offset)),
            ("text", s(text)),
        ])
    }

    fn read_err(error: &str) -> IpcValue {
        obj([("ok", IpcValue::Bool(false)), ("error", s(error))])
    }

    #[test]
    fn read_slices_the_text_in_utf16_units_and_clamps_the_window() {
        let mut rt = rt(json!({}));
        let path = write(
            &rt.dir.clone(),
            "doc.txt",
            "\u{AC00}\u{B098}\u{B2E4}\u{B77C}\u{B9C8}".as_bytes(),
        );
        assert_eq!(
            read(&mut rt, &path, num(1.0), num(2.0)),
            read_ok("doc.txt", 5.0, 1.0, "\u{B098}\u{B2E4}")
        );
        // negative offsets start at 0, a size of 0 or less reads one character
        assert_eq!(
            read(&mut rt, &path, num(-3.0), num(0.0)),
            read_ok("doc.txt", 5.0, 0.0, "\u{AC00}")
        );
        assert_eq!(
            read(&mut rt, &path, IpcValue::Undefined, num(2.9)),
            read_ok("doc.txt", 5.0, 0.0, "\u{AC00}\u{B098}")
        );
        // past the end is empty; an astral character counts as two units
        assert_eq!(
            read(&mut rt, &path, num(9.0), num(5.0)),
            read_ok("doc.txt", 5.0, 9.0, "")
        );
        let emoji = write(&rt.dir.clone(), "e.txt", "a\u{1F600}b".as_bytes());
        assert_eq!(
            read(&mut rt, &emoji, num(0.0), num(10.0)),
            read_ok("e.txt", 4.0, 0.0, "a\u{1F600}b")
        );
    }

    #[test]
    fn read_returns_at_most_48000_characters() {
        let mut rt = rt(json!({}));
        let path = write(&rt.dir.clone(), "long.txt", "x".repeat(50_000).as_bytes());
        let reply = read(&mut rt, &path, num(0.0), num(1_000_000.0));
        assert_eq!(kit::field(&reply, "totalChars"), &num(50_000.0));
        assert_eq!(
            kit::as_str(kit::field(&reply, "text")).unwrap().len(),
            48_000
        );
    }

    #[test]
    fn read_refuses_what_has_no_text() {
        let mut rt = rt(json!({}));
        let dir = rt.dir.clone();
        assert_eq!(
            read(&mut rt, "/x/tool.exe", num(0.0), num(5.0)),
            read_err(".exe files are not supported")
        );
        assert_eq!(
            read(&mut rt, "/x/pic.PNG", num(0.0), num(5.0)),
            read_err(
                "Image attachments have no text; the image is sent along with the user message"
            )
        );
        let big = sparse(&dir, "big.txt", 50 * 1024 * 1024 + 1);
        assert_eq!(
            read(&mut rt, &big, num(0.0), num(5.0)),
            read_err("File exceeds the size limit")
        );
        let missing = dir.join("none.txt").to_string_lossy().into_owned();
        assert_eq!(
            read(&mut rt, &missing, num(0.0), num(5.0)),
            read_err(&format!(
                "ENOENT: no such file or directory, stat '{missing}'"
            ))
        );
    }

    #[test]
    fn a_path_that_is_not_a_string_is_no_attachment_and_no_document() {
        let mut rt = rt(json!({}));
        let from = rt.view(1, Surface::Hwp);
        // the shared attachment service answers what is no path
        for path in [IpcValue::Number(5.0), IpcValue::Null, s("")] {
            assert_eq!(
                rt.invoke_now("hwp:files-read", from, vec![path.clone()])
                    .unwrap(),
                read_err("cannot be read")
            );
        }
        assert_eq!(
            rt.invoke_now("hwp:files-read", from, vec![]).unwrap(),
            read_err("cannot be read")
        );
        assert_eq!(
            rt.invoke_now("hwp:files-read-image", from, vec![IpcValue::Number(5.0)])
                .unwrap(),
            read_err(": not a supported image type")
        );
        // the editor's own document reader still hands it to `basename`
        let err = rt
            .invoke_now("hwp:files-read-document", from, vec![IpcValue::Number(5.0)])
            .unwrap_err();
        assert_eq!(
            err.name.as_deref(),
            Some("TypeError [ERR_INVALID_ARG_TYPE]")
        );
        assert_eq!(
            err.message,
            "The \"path\" argument must be of type string. Received type number (5)"
        );
    }

    #[test]
    fn read_parses_once_until_the_file_changes() {
        let mut rt = rt(json!({ "parse_file_to_text": [
            { "ok": true, "kind": "text", "text": "first" },
            { "ok": true, "kind": "text", "text": "second" },
        ]}));
        let dir = rt.dir.clone();
        let path = write(&dir, "a.docx", b"v1");
        assert_eq!(
            read(&mut rt, &path, num(0.0), num(99.0)),
            read_ok("a.docx", 5.0, 0.0, "first")
        );
        // the same file is not parsed again
        assert_eq!(
            read(&mut rt, &path, num(1.0), num(99.0)),
            read_ok("a.docx", 5.0, 1.0, "irst")
        );
        // a changed size parses again
        write(&dir, "a.docx", b"version two");
        assert_eq!(
            read(&mut rt, &path, num(0.0), num(99.0)),
            read_ok("a.docx", 6.0, 0.0, "second")
        );
    }

    #[test]
    fn the_text_cache_keeps_eight_files_and_drops_the_oldest() {
        let answers: Vec<_> = (0..9)
            .map(|i| json!({ "ok": true, "kind": "text", "text": format!("t{i}") }))
            .chain([json!({ "ok": true, "kind": "text", "text": "again" })])
            .collect();
        let mut rt = rt(json!({ "parse_file_to_text": answers }));
        let dir = rt.dir.clone();
        let paths: Vec<String> = (0..9)
            .map(|i| write(&dir, &format!("f{i}.txt"), b"x"))
            .collect();
        for (i, path) in paths.iter().enumerate() {
            let name = format!("f{i}.txt");
            assert_eq!(
                read(&mut rt, path, num(0.0), num(9.0)),
                read_ok(&name, 2.0, 0.0, &format!("t{i}"))
            );
        }
        // the newest is still cached, the first was dropped
        assert_eq!(
            read(&mut rt, &paths[8], num(0.0), num(9.0)),
            read_ok("f8.txt", 2.0, 0.0, "t8")
        );
        assert_eq!(
            read(&mut rt, &paths[0], num(0.0), num(9.0)),
            read_ok("f0.txt", 5.0, 0.0, "again")
        );
    }

    #[test]
    fn read_reports_why_a_parse_failed() {
        let mut rt = rt(json!({ "parse_file_to_text": [
            { "ok": false, "kind": "text", "error": "Content mismatch: .pdf file has zip magic bytes" },
            { "ok": false, "kind": "text", "error": "technical detail", "damaged": true },
            { "ok": true, "kind": "image" },
            { "ok": false, "kind": "text", "error": "" },
        ]}));
        let dir = rt.dir.clone();
        let path = write(&dir, "a.pdf", b"x");
        assert_eq!(
            read(&mut rt, &path, num(0.0), num(9.0)),
            read_err("Content mismatch: .pdf file has zip magic bytes")
        );
        // a damaged container is not shown as the parser worded it
        for _ in 0..3 {
            assert_eq!(
                read(&mut rt, &path, num(0.0), num(9.0)),
                read_err("Failed to parse file")
            );
        }
    }

    #[test]
    fn read_and_read_document_refuse_a_file_open_with_unsaved_changes() {
        let dir = std::env::temp_dir().join(format!("hwp-unsaved-{}", kit::unique()));
        fs::create_dir_all(&dir).unwrap();
        let doc = write(&dir, "open.hwp", &[0xD0, 0xCF, 0x11, 0xE0]);
        let dirty_text = write(&dir, "dirty.txt", b"unsaved");
        let clean_text = write(&dir, "clean.txt", b"saved");
        let mut rt = rt(json!({ "open_files": { "files": [
            { "filePath": doc, "dirty": true },
            { "filePath": dirty_text, "dirty": true },
            { "filePath": clean_text, "dirty": false },
        ]}}));
        let from = rt.view(1, Surface::Hwp);
        let message = "This file is open with unsaved changes. Save it, then try again.";
        assert_eq!(
            rt.invoke_now("hwp:files-read-document", from, vec![s(&doc)])
                .unwrap(),
            read_err(message)
        );
        assert_eq!(
            read(&mut rt, &dirty_text, num(0.0), num(9.0)),
            read_err(message)
        );
        assert_eq!(
            read(&mut rt, &clean_text, num(0.0), num(9.0)),
            read_ok("clean.txt", 5.0, 0.0, "saved")
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failing_open_files_source_blocks_every_read() {
        let mut rt = rt(json!({ "open_files": { "failed": true } }));
        let path = write(&rt.dir.clone(), "t.txt", b"hi");
        assert_eq!(
            read(&mut rt, &path, num(0.0), num(9.0)),
            read_err("This file is open with unsaved changes. Save it, then try again.")
        );
    }

    #[test]
    fn delayed_source_failure_blocks_read_and_destroy_cancels_continuation() {
        let mut rt = rt(json!({ "open_files": { "failed": true }, "defer_open_files": true }));
        let path = write(&rt.dir.clone(), "deferred.txt", b"secret");
        let from = rt.view(1, Surface::Hwp);
        let pending = rt.invoke("hwp:files-read", from, vec![s(&path), num(0.0), num(9.0)]);
        assert!(pending.take().is_none());
        super::super::fake::answer_open_files();
        assert_eq!(
            pending.take().unwrap().unwrap(),
            read_err("This file is open with unsaved changes. Save it, then try again.")
        );

        let other = rt.view(2, Surface::Hwp);
        let pending = rt.invoke("hwp:files-read", other, vec![s(&path), num(0.0), num(9.0)]);
        rt.destroy(other.view);
        super::super::fake::answer_open_files();
        assert!(pending.take().is_none());
    }

    #[test]
    fn read_image_answers_base64_and_mime() {
        let mut rt = rt(json!({}));
        let dir = rt.dir.clone();
        let from = rt.view(1, Surface::Hwp);
        let png = write(&dir, "a.png", &[1, 2, 3]);
        let jpg = write(&dir, "b.JPG", &[1, 2, 3]);
        let bmp = write(&dir, "c.bmp", &[1]);
        let big = sparse(&dir, "d.webp", 5 * 1024 * 1024 + 1);
        let missing = dir.join("e.gif").to_string_lossy().into_owned();
        let mut call = |path: &str| {
            rt.invoke_now("hwp:files-read-image", from, vec![s(path)])
                .unwrap()
        };
        assert_eq!(
            call(&png),
            obj([
                ("ok", IpcValue::Bool(true)),
                ("base64", s("AQID")),
                ("mime", s("image/png"))
            ])
        );
        assert_eq!(
            call(&jpg),
            obj([
                ("ok", IpcValue::Bool(true)),
                ("base64", s("AQID")),
                ("mime", s("image/jpeg"))
            ])
        );
        assert_eq!(call(&bmp), read_err("c.bmp: not a supported image type"));
        assert_eq!(call(&big), read_err("d.webp: image exceeds the 5MB limit"));
        assert_eq!(call(&missing), read_err("e.gif: cannot be read"));
    }

    #[test]
    fn read_document_answers_the_checked_bytes_of_hangul_files_only() {
        let mut rt = rt(
            json!({ "checked_hwp_bytes": [json!(null), json!("Content mismatch: the .hwpx file is not a Hangul document")] }),
        );
        let dir = rt.dir.clone();
        let from = rt.view(1, Surface::Hwp);
        let hwp = write(&dir, "a.hwp", &[1, 2, 3]);
        let hwpx = write(&dir, "b.hwpx", &[1, 2, 3]);
        let txt = write(&dir, "c.txt", &[1]);
        let big = sparse(&dir, "d.hwp", 50 * 1024 * 1024 + 1);
        let mut call = |path: &str| {
            rt.invoke_now("hwp:files-read-document", from, vec![s(path)])
                .unwrap()
        };
        assert_eq!(
            call(&hwp),
            obj([("ok", IpcValue::Bool(true)), ("base64", s("AQID"))])
        );
        assert_eq!(
            call(&hwpx),
            read_err("Content mismatch: the .hwpx file is not a Hangul document")
        );
        assert_eq!(
            call(&txt),
            read_err(
                "c.txt is not an .hwp or .hwpx file: only those can be read for their formatting (read_attachment reads its text)"
            )
        );
        assert_eq!(call(&big), read_err("File exceeds the size limit"));
        let missing = dir.join("m.hwp").to_string_lossy().into_owned();
        assert_eq!(
            call(&missing),
            read_err(&format!(
                "ENOENT: no such file or directory, stat '{missing}'"
            ))
        );
    }
}
