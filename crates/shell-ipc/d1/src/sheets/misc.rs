//! The smaller handlers of sheets-main.ts: cross-workbook range picking, the
//! queue and headless-export flags, the close guard's renderer side, the
//! chat attachments and screen capture.

use std::fs;

use jscompat::node_path::host::basename;
use shell_contract::{IpcError, IpcValue, ViewId};

use super::core::{Core, Env, HeadlessReport};
use super::dialogs::{dialog_parent, open_dialog};
use super::recovery::io_err;
use super::schema;
use crate::value::{field, num, obj, string, thrown};

// ---- cross-workbook range picking ----

impl Core {
    /// `broadcastPickCancelled`
    fn broadcast_pick_cancelled(&self, pick_id: &str, except: ViewId) {
        for view in self.tab_views() {
            if view == except || !self.env.alive(view) {
                continue;
            }
            self.send(
                view,
                "workbook:pick-cancelled",
                vec![obj([("pickId", string(pick_id))])],
            );
        }
    }
}

/// `listWorkbookTabs`
pub fn list_tabs(core: &Core, view: ViewId) -> IpcValue {
    let tabs: Vec<(ViewId, String)> = core
        .state
        .borrow()
        .tabs
        .iter()
        .filter(|(id, _)| *id != view)
        .filter(|(id, _)| core.env.alive(*id))
        .filter_map(|(id, tab)| tab.current_path.clone().map(|path| (*id, path)))
        .collect();
    obj([(
        "tabs",
        IpcValue::Array(
            tabs.into_iter()
                .map(|(id, path)| {
                    obj([
                        ("wcId", num(f64::from(id.0))),
                        ("name", string(basename(&path, None))),
                        ("path", string(path)),
                    ])
                })
                .collect(),
        ),
    )])
}

/// `armWorkbookPick`
pub fn arm_pick(core: &Core, view: ViewId, input: &IpcValue) -> Result<IpcValue, IpcError> {
    schema::parse(&schema::strict(vec![("wcId", schema::int())]), input)?;
    let target = match field(input, "wcId") {
        IpcValue::Number(n) => ViewId(*n as u32),
        _ => view,
    };
    let pick_id = format!("pick-{}", core.env.uuid());
    let previous = core
        .state
        .borrow()
        .pending_pick
        .as_ref()
        .map(|p| p.pick_id.clone());
    if let Some(previous) = previous {
        core.broadcast_pick_cancelled(&previous, view);
    }
    core.state.borrow_mut().pending_pick = Some(super::core::PendingPick {
        pick_id: pick_id.clone(),
        source: view,
        target,
    });
    // only the tab holding the selected link's source workbook is armed
    let armed =
        core.state.borrow().tab(target).is_some() && target != view && core.env.alive(target);
    if armed {
        core.send(
            target,
            "workbook:pick-armed",
            vec![obj([("pickId", string(pick_id.clone()))])],
        );
    }
    Ok(obj([("pickId", string(pick_id))]))
}

/// `sendWorkbookPickSelection`
pub fn pick_select(core: &Core, view: ViewId, input: &IpcValue) -> Result<IpcValue, IpcError> {
    schema::parse(
        &schema::strict(vec![
            ("pickId", schema::string().min(1)),
            ("sheetName", schema::string().min(1)),
            ("startRow", schema::int().nonneg()),
            ("endRow", schema::int().nonneg()),
            ("startColumn", schema::int().nonneg()),
            ("endColumn", schema::int().nonneg()),
            ("rangeType", schema::int().optional()),
        ]),
        input,
    )?;
    let pick_id = match field(input, "pickId") {
        IpcValue::String(id) => id.clone(),
        _ => String::new(),
    };
    let pending = core
        .state
        .borrow()
        .pending_pick
        .as_ref()
        .map(|p| (p.pick_id.clone(), p.source, p.target));
    // only the tab the pick was armed against answers
    let Some((pending_id, source, target)) = pending else {
        return Ok(IpcValue::Undefined);
    };
    if pending_id != pick_id || view != target {
        return Ok(IpcValue::Undefined);
    }
    core.state.borrow_mut().pending_pick = None;
    if core.state.borrow().tab(source).is_some() && core.env.alive(source) {
        let mut selection = Vec::new();
        for key in [
            "pickId",
            "sheetName",
            "startRow",
            "endRow",
            "startColumn",
            "endColumn",
            "rangeType",
        ] {
            let value = field(input, key);
            if !matches!(value, IpcValue::Undefined) {
                selection.push((key.to_owned(), value.clone()));
            }
        }
        core.send(
            source,
            "workbook:pick-selected",
            vec![IpcValue::Object(selection)],
        );
    }
    core.broadcast_pick_cancelled(&pending_id, source);
    core.env.shell.activate_tab(source);
    Ok(IpcValue::Undefined)
}

/// `cancelWorkbookPick`
pub fn pick_cancel(core: &Core, view: ViewId, input: &IpcValue) -> Result<IpcValue, IpcError> {
    schema::parse(
        &schema::strict(vec![("pickId", schema::string().min(1))]),
        input,
    )?;
    let pick_id = match field(input, "pickId") {
        IpcValue::String(id) => id.clone(),
        _ => String::new(),
    };
    let matches = core
        .state
        .borrow()
        .pending_pick
        .as_ref()
        .is_some_and(|p| p.pick_id == pick_id);
    if !matches {
        return Ok(IpcValue::Undefined);
    }
    core.state.borrow_mut().pending_pick = None;
    core.broadcast_pick_cancelled(&pick_id, view);
    Ok(IpcValue::Undefined)
}

// ---- flags the shell and the renderer share ----

/// `failHeadlessExport`: end a headless run early
impl Core {
    pub fn fail_headless_export(
        &self,
        view: ViewId,
        expected: Option<&shell_contract::runtime::RendererGeneration>,
        message: &str,
    ) {
        let mut state = self.state.borrow_mut();
        if let Some(created) = state
            .tab(view)
            .and_then(|tab| tab.headless_target.as_ref())
            .map(|target| target.created())
            && !expected.is_some_and(|actual| actual.same_generation(created))
        {
            return;
        }
        let waiter = state.headless_waiters.remove(&view);
        drop(state);
        if let Some(settle) = waiter {
            settle(HeadlessReport {
                ok: false,
                error: Some(message.to_owned()),
            });
        }
    }
}

/// `workbook:pending-edits`: the renderer mirrors its pending-save count here
pub fn pending_edits(core: &Core, view: ViewId, count: &IpcValue) {
    let IpcValue::Number(count) = count else {
        return;
    };
    if !count.is_finite() || *count < 0.0 {
        return;
    }
    let mut state = core.state.borrow_mut();
    state.pending_edit_counts.insert(view, count.floor());
    state.tracked_edit_senders.insert(view);
}

/// `workbook:close-save-result`
pub fn close_save_result(core: &Core, view: ViewId, ok: &IpcValue) {
    let waiter = core.state.borrow_mut().close_waiters.remove(&view);
    if let Some(waiter) = waiter {
        (waiter.resume)(matches!(ok, IpcValue::Bool(true)));
    }
}

/// `workbook:recovery-write-now-done`
pub fn recovery_write_now_done(core: &Core, view: ViewId, nonce: &IpcValue, outcome: &IpcValue) {
    let IpcValue::String(nonce) = nonce else {
        return;
    };
    let result = match outcome {
        IpcValue::Null => Ok(()),
        IpcValue::String(message) => Err(main_core::shell::renderer_disposal::Failure(
            message.clone(),
        )),
        _ => return,
    };
    let waiter = {
        let mut state = core.state.borrow_mut();
        if !state
            .write_now_waiters
            .get(nonce)
            .is_some_and(|(owner, _)| *owner == view)
        {
            return;
        }
        state.write_now_waiters.remove(nonce)
    };
    if let Some((_, done)) = waiter {
        done(result);
    }
}

// ---- chat attachments ----

struct SheetsPolicy<'a>(&'a Env);

impl crate::attachments::Policy for SheetsPolicy<'_> {
    fn ext_of_name(&self, name: &str) -> String {
        crate::attachments::last_segment(name)
    }

    fn diagram_picture_ext(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .engine
            .diagram_picture_ext_of(path)
            .map(str::to_owned))
    }
}

/// `sheets:files-pick`
pub fn files_pick(env: &Env, view: ViewId) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    let lang = env.tm.lang();
    let exts = crate::attachments::ATTACHABLE_EXTS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let picked = open_dialog(
        env,
        dialog_parent(env, view),
        &crate::attachments::pick_dialog_options(lang, exts),
    );
    if picked.canceled || picked.paths.is_empty() {
        return Ok(IpcValue::Null);
    }
    let values: Vec<IpcValue> = picked.paths.into_iter().map(string).collect();
    Ok(crate::attachments::collect_attachments(
        &SheetsPolicy(env),
        lang,
        &values,
    ))
}

/// `sheets:files-add`
pub fn files_add(env: &Env, view: ViewId, paths: &IpcValue) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    schema::parse(
        &schema::array(schema::string().min(1).max(1024)).max(50),
        paths,
    )?;
    let lang = env.tm.lang();
    Ok(match paths {
        IpcValue::Array(items) => {
            crate::attachments::collect_attachments(&SheetsPolicy(env), lang, items)
        }
        _ => crate::attachments::collect_attachments(&SheetsPolicy(env), lang, []),
    })
}

/// `sheets:files-add-pasted-image`
pub fn files_add_pasted_image(
    env: &Env,
    view: ViewId,
    data: &IpcValue,
    ext: &IpcValue,
) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    let lang = env.tm.lang();
    let temp = std::path::PathBuf::from(env.temp_dir());
    let saved = crate::attachments::save_pasted_image(
        &temp,
        env.shell.now_ms(),
        data,
        ext,
        crate::attachments::is_image,
        None,
        |_| {},
        || {
            env.core(|core| {
                let mut state = core.state.borrow_mut();
                state.pasted_image_seq += 1;
                state.pasted_image_seq
            })
        },
    )
    .ok();
    Ok(match saved {
        Some(crate::attachments::PastedOutcome::Saved(path)) => {
            crate::attachments::collect_attachments(&SheetsPolicy(env), lang, [&string(path)])
        }
        _ => crate::attachments::rejected(crate::attachments::tm(lang, "errNotImage")),
    })
}

/// `extractAttachmentText`
fn extract_attachment_text(env: &Env, path: &str) -> Result<String, IpcError> {
    // a file open with unsaved changes is not read: a withholding mark only reaches the file on save
    env.assert_file_saved(path).map_err(thrown)?;
    let meta = fs::metadata(path).map_err(|e| io_err(e, "stat", path))?;
    let stamp = crate::attachments::mtime_stamp(&meta);
    let key = path.to_owned();
    let cached = env.core({
        let stamp = stamp.clone();
        move |core| core.state.borrow().attachment_text_cache.get(&key, &stamp)
    });
    if let Some(text) = cached {
        return Ok(text);
    }
    let cap_ext = crate::attachments::Policy::cap_ext(&SheetsPolicy(env), path);
    if meta.len() as f64 > crate::attachments::attachable_max_bytes(&cap_ext) {
        return Err(thrown(env.tm.t("errFileTooLarge")));
    }
    let parsed = env.engine.parse_file_to_text(path);
    let Some(text) = parsed.text.clone().filter(|_| parsed.ok && parsed.is_text) else {
        return Err(thrown(
            parsed
                .error
                .clone()
                .filter(|_| !parsed.damaged)
                .filter(|error| !error.is_empty())
                .unwrap_or_else(|| env.tm.t("errParseFailed")),
        ));
    };
    let (key, cached_text) = (path.to_owned(), text.clone());
    env.core(move |core| {
        core.state
            .borrow_mut()
            .attachment_text_cache
            .put(&key, stamp, cached_text);
    });
    Ok(text)
}

/// `sheets:files-read`
pub fn files_read(
    env: &Env,
    view: ViewId,
    file_path: &IpcValue,
    offset: &IpcValue,
    max_chars: &IpcValue,
) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    schema::parse(&schema::string().min(1).max(1024), file_path)?;
    let IpcValue::String(path) = file_path else {
        return Ok(IpcValue::Undefined);
    };
    let lang = env.tm.lang();
    let name = basename(path, None);
    let ext = crate::attachments::resolved_ext(&SheetsPolicy(env), path, &name).unwrap_or_default();
    if !crate::attachments::is_attachable(&ext) {
        return Ok(crate::attachments::read_error(
            crate::attachments::unsupported_ext(lang, &ext),
        ));
    }
    if crate::attachments::is_image(&ext) {
        return Ok(crate::attachments::read_error(crate::attachments::tm(
            lang,
            "errImageNoText",
        )));
    }
    Ok(match extract_attachment_text(env, path) {
        Ok(text) => crate::attachments::text_page(&name, &text, offset, max_chars),
        Err(error) => crate::attachments::read_error(error.message),
    })
}

/// `sheets:files-read-image`
pub fn files_read_image(
    env: &Env,
    view: ViewId,
    file_path: &IpcValue,
) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    schema::parse(&schema::string().min(1).max(1024), file_path)?;
    let IpcValue::String(path) = file_path else {
        return Ok(IpcValue::Undefined);
    };
    Ok(crate::attachments::read_image(
        path,
        env.tm.lang(),
        crate::attachments::IMAGE_MAX_BYTES,
        crate::attachments::last_segment,
    ))
}

// ---- screen capture ----

/// `sheets:capture-screen-sources`
pub fn capture_screen_sources(
    env: &Env,
    view: ViewId,
    origin: &shell_contract::ipc::NativeRequestOwner,
    cancel: &shell_contract::runtime::CancelToken,
) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    capture_screen_sources_of(env, view, origin, cancel)
}

fn capture_screen_sources_of(
    env: &Env,
    view: ViewId,
    origin: &shell_contract::ipc::NativeRequestOwner,
    cancel: &shell_contract::runtime::CancelToken,
) -> Result<IpcValue, IpcError> {
    let denied = || {
        obj([
            ("status", string("denied")),
            ("sources", IpcValue::Array(Vec::new())),
        ])
    };
    // macOS gates desktopCapturer behind the Screen Recording permission and
    // returns black frames instead of failing; elsewhere there is no gate
    let gated = cfg!(target_os = "macos");
    if gated {
        let status = env
            .screen
            .media_access_status(origin, cancel)
            .map_err(thrown)?;
        if status != "granted" && status != "not-determined" {
            return Ok(denied());
        }
    }
    let sources = env
        .screen
        .list_sources(origin, cancel, dialog_parent(env, view))
        .map_err(thrown)?;
    if gated
        && env
            .screen
            .media_access_status(origin, cancel)
            .map_err(thrown)?
            != "granted"
    {
        return Ok(denied());
    }
    Ok(obj([
        ("status", string("ok")),
        (
            "sources",
            IpcValue::Array(
                sources
                    .into_iter()
                    .map(|source| {
                        let kind = if source.id.starts_with("screen") {
                            "screen"
                        } else {
                            "window"
                        };
                        obj([
                            ("id", string(source.id)),
                            ("name", string(source.name)),
                            ("kind", string(kind)),
                            ("thumbnail", string(source.thumbnail)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]))
}

/// `sheets:capture-screen-source`
pub fn capture_screen_source(
    env: &Env,
    view: ViewId,
    input: &IpcValue,
    origin: &shell_contract::ipc::NativeRequestOwner,
    cancel: &shell_contract::runtime::CancelToken,
) -> Result<IpcValue, IpcError> {
    env.core(move |core| core.require_tab(view))?;
    schema::parse(
        &schema::strict(vec![("id", schema::string().min(1).max(256))]),
        input,
    )?;
    let id = match field(input, "id") {
        IpcValue::String(id) => id.clone(),
        _ => String::new(),
    };
    Ok(
        match env.screen.capture(origin, cancel, &id).map_err(thrown)? {
            None => IpcValue::Null,
            Some(image) => obj([
                ("mediaType", string("image/png")),
                ("base64", string(jscompat::base64(&image.png))),
                ("width", num(image.width)),
                ("height", num(image.height)),
            ]),
        },
    )
}
