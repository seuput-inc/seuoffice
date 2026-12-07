//! Edit channels that go beyond a plain shim: text edits with autofit
//! write-back, gesture-undo transforms, the AI batch surface (`apply-txn`,
//! `apply-edit-script`), themes, layouts, charts, media reads.

use jscompat::JsonValue;
use main_core::packages::i18n::product_name;
use main_core::slides::session_state::OpSource;
use shell_contract::hosts::MessageBox;
use shell_contract::ipc::CallContext;
use shell_contract::{IpcError, IpcValue};

use super::edits::scale_of;
use super::engine::{Isolation, RenderOwner, TxnRequest, TxnResult};
use super::session::{
    EMU_PER_PX_96, Obj, js_round, js_string, null, number, op, prop, render_owner, slide_index,
    target,
};
use super::state::{App, SlideSession};
use super::{Route, now_render as now};
use crate::value::{Args, as_num, as_str, field, num, obj, or_null, string, thrown, truthy};

type Reply = Result<IpcValue, IpcError>;

fn p(value: &IpcValue, key: &str) -> IpcValue {
    field(value, key).clone()
}

fn with_group(o: Obj, op_value: &IpcValue) -> Obj {
    o.set_if(truthy(field(op_value, "groupId")), "group", || {
        p(op_value, "groupId")
    })
}

fn slide_count(app: &App, s: &SlideSession) -> Result<usize, IpcError> {
    Ok(app
        .engine
        .slide_paths(s.deck())
        .map_err(|e| thrown(e.0))?
        .len())
}

fn first_error(r: &TxnResult) -> Option<String> {
    r.failures
        .as_ref()
        .and_then(|f| f.first())
        .map(|f| f.error.clone())
}

fn pick_fields(value: &IpcValue, keys: &[&str]) -> IpcValue {
    let mut out = Obj::new();
    for key in keys {
        out = out.set(key, p(value, key));
    }
    out.build()
}

pub fn routes(app: &App) -> Vec<Route> {
    vec![
        now(app, "slides:edit-text", edit_text),
        now(app, "slides:set-element-font", set_element_font),
        now(
            app,
            "slides:set-element-paragraph-format",
            set_element_paragraph_format,
        ),
        now(app, "slides:set-text-body-props", set_text_body_props),
        now(app, "slides:edit-transform", edit_transform),
        now(
            app,
            "slides:cancel-transform-preview",
            cancel_transform_preview,
        ),
        now(app, "slides:edit-transform-multi", edit_transform_multi),
        now(app, "slides:set-shape-adjust", set_shape_adjust),
        now(app, "slides:set-shape-geometry", set_shape_geometry),
        now(app, "slides:apply-txn", apply_txn),
        now(app, "slides:apply-edit-script", apply_edit_script),
        now(app, "slides:apply-theme", apply_theme),
        super::now(app, "slides:media-data", media_data),
        super::now(app, "slides:model3d-data", model3d_data),
        super::now(app, "slides:get-layouts", get_layouts),
        now(app, "slides:add-slide-with-layout", add_slide_with_layout),
        now(app, "slides:set-slide-layout", set_slide_layout),
        now(app, "slides:edit-table-style", edit_table_style),
        now(app, "slides:edit-chart", edit_chart),
        super::now(app, "slides:chart-color-schemes", chart_color_schemes),
        super::now(app, "slides:get-chart-data", get_chart_data),
    ]
}

/// `applyAutofitResize` then `syncAutofitScale` of one element
fn autofit_both(
    app: &App,
    s: &SlideSession,
    owner: &RenderOwner,
    slide: &IpcValue,
    id: &IpcValue,
    rendered: Option<IpcValue>,
) -> Result<Option<IpcValue>, IpcError> {
    let len = slide_count(app, s)?;
    let (Some(index), Some(id)) = (slide_index(slide, len), as_str(id)) else {
        return Ok(rendered);
    };
    let resized = app
        .engine
        .autofit_resize(s.deck(), owner, index, id, rendered, s.fit_width_px)
        .map_err(|e| thrown(e.0))?;
    app.engine
        .sync_autofit_scale(s.deck(), owner, index, id, resized, s.fit_width_px)
        .map_err(|e| thrown(e.0))
}

fn level_dirty(result: &TxnResult) -> bool {
    result
        .records
        .as_ref()
        .and_then(|r| r.first())
        .is_some_and(|rec| truthy(field(&rec.after, "levelDirty")))
}

fn ids_of(value: &IpcValue) -> Vec<IpcValue> {
    match value {
        IpcValue::Array(items) => items.clone(),
        _ => Vec::new(),
    }
}

pub fn edit_text(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let o = with_group(
            op("setText")
                .set("target", target(slide, Some(field(op_value, "sourceId"))))
                .set("paragraphs", p(op_value, "paragraphs")),
            op_value,
        )
        .build();
        let owner = render_owner(cx)?;
        let Some(r) =
            app.push_and_journal(s, &owner, OpSource::Edit, &TxnRequest::atomic(vec![o]))?
        else {
            return null();
        };
        let rebuilt = app.rebuild_slide(s, &owner, slide)?;
        if truthy(field(op_value, "groupId")) || level_dirty(&r) {
            return Ok(or_null(rebuilt));
        }
        Ok(or_null(autofit_both(
            app,
            s,
            &owner,
            slide,
            field(op_value, "sourceId"),
            rebuilt,
        )?))
    })
}

fn per_op_autofit_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    op_name: &str,
    payload_key: &str,
    keys: &[&str],
    rematerialize_on_indent: bool,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let payload = pick_fields(op_value, keys);
        let slide = prop(op_value, "slideIndex")?;
        let ids = ids_of(prop(op_value, "sourceIds")?);
        let ops = ids
            .iter()
            .map(|id| {
                with_group(
                    op(op_name)
                        .set("target", target(slide, Some(id)))
                        .set(payload_key, payload.clone()),
                    op_value,
                )
                .build()
            })
            .collect();
        let owner = render_owner(cx)?;
        // all non-text elements: nothing happened, the pushed history is popped
        if app
            .push_and_journal(s, &owner, OpSource::Edit, &TxnRequest::per_op(ops))?
            .is_none()
        {
            return null();
        }
        if rematerialize_on_indent && truthy(field(op_value, "indentDelta")) {
            // level changes affect inherited defaults; bake into bytes then reparse
            if let Some(index) = slide_index(slide, slide_count(app, s)?) {
                app.engine
                    .materialize_slide(s.deck(), index)
                    .map_err(|e| thrown(e.0))?;
            }
            return Ok(or_null(app.rebuild_slide(s, &owner, slide)?));
        }
        let mut rendered = app.rebuild_slide(s, &owner, slide)?;
        for id in &ids {
            rendered = autofit_both(app, s, &owner, slide, id, rendered)?;
        }
        Ok(or_null(rendered))
    })
}

pub fn set_element_font(app: &App, cx: &CallContext, args: Args) -> Reply {
    per_op_autofit_shim(
        app,
        cx,
        &args,
        "setFont",
        "font",
        &[
            "fontFamily",
            "fontSizePt",
            "fontSizeStep",
            "strike",
            "bold",
            "italic",
            "underline",
            "color",
            "highlight",
            "letterSpacingPt",
        ],
        false,
    )
}

pub fn set_element_paragraph_format(app: &App, cx: &CallContext, args: Args) -> Reply {
    per_op_autofit_shim(
        app,
        cx,
        &args,
        "setParagraphFormat",
        "format",
        &[
            "bullet",
            "bulletChar",
            "bulletFont",
            "numType",
            "startAt",
            "bulletImage",
            "bulletHangEmu",
            "bulletSizePct",
            "bulletColor",
            "lineSpacingPct",
            "spaceBeforePt",
            "spaceAfterPt",
            "align",
            "rtl",
            "indentDelta",
        ],
        true,
    )
}

pub fn set_text_body_props(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let o = op("setTextBodyProps")
            .set("target", target(slide, Some(field(op_value, "sourceId"))))
            .set("props", p(op_value, "props"))
            .build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        // autofit must take effect immediately on toggle
        let rebuilt = app.rebuild_slide(s, &owner, slide)?;
        Ok(or_null(autofit_both(
            app,
            s,
            &owner,
            slide,
            field(op_value, "sourceId"),
            rebuilt,
        )?))
    })
}

// ---- transforms ----

/// `transformPayload(session, slideIndex, fitWidthPx, item)`: px to EMU
/// (inverting the viewport scale) for one setTransform
fn transform_payload(
    app: &App,
    s: &SlideSession,
    slide: &IpcValue,
    fit: &IpcValue,
    item: &IpcValue,
) -> Result<Option<IpcValue>, IpcError> {
    let Some(index) = slide_index(slide, slide_count(app, s)?) else {
        return Ok(None);
    };
    let group_id = field(item, "groupId");
    let frame = if truthy(group_id) {
        let Some(frame) = app
            .engine
            .group_child_frame(
                s.deck(),
                index,
                as_str(group_id).unwrap_or(""),
                as_str(field(item, "sourceId")).unwrap_or(""),
            )
            .map_err(|e| thrown(e.0))?
        else {
            return Ok(None);
        };
        Some(frame)
    } else {
        None
    };
    let scale = scale_of(app, s, fit)?;
    let to_emu = |px: f64| js_round((px / scale) * EMU_PER_PX_96);
    let (x, y, w, h) = (
        number(field(item, "xPx")),
        number(field(item, "yPx")),
        number(field(item, "wPx")),
        number(field(item, "hPx")),
    );
    let boxed = match &frame {
        Some(frame) => {
            let ch = frame.child_offset;
            let ch_x = ch.map_or(frame.group_offset[0], |c| c[0]);
            let ch_y = ch.map_or(frame.group_offset[1], |c| c[1]);
            let g = frame.group_offset;
            let gsx = match ch {
                Some(c) if c[2] != 0.0 => g[2] / c[2],
                _ => 1.0,
            };
            let gsy = match ch {
                Some(c) if c[3] != 0.0 => g[3] / c[3],
                _ => 1.0,
            };
            obj([
                ("x", num(to_emu(x / gsx) + ch_x)),
                ("y", num(to_emu(y / gsy) + ch_y)),
                ("cx", num(to_emu(w / gsx))),
                ("cy", num(to_emu(h / gsy))),
            ])
        }
        None => obj([
            ("x", num(to_emu(x))),
            ("y", num(to_emu(y))),
            ("cx", num(to_emu(w))),
            ("cy", num(to_emu(h))),
        ]),
    };
    let o = op("setTransform")
        .set("target", target(slide, Some(field(item, "sourceId"))))
        .set("box", boxed)
        .set("rotDeg", p(item, "rotationDeg"));
    // tables redistribute gridCol widths / tr heights so the file matches the frame
    Ok(Some(
        if truthy(group_id) {
            o.set("group", group_id.clone())
        } else {
            o.set("resizeTableGrid", IpcValue::Bool(true))
        }
        .build(),
    ))
}

fn dry_fails(
    app: &App,
    s: &SlideSession,
    owner: &RenderOwner,
    payload: &IpcValue,
) -> Result<bool, IpcError> {
    Ok(app
        .engine
        .run_txn(
            s.deck(),
            owner,
            &TxnRequest::atomic(vec![payload.clone()]).dry(),
        )
        .map_err(|e| thrown(e.0))?
        .failure_count()
        > 0)
}

/// Shared gesture-undo runner for `edit_transform`, `set_shape_adjust`, and `set_shape_geometry`.
fn gesture_step(
    app: &App,
    s: &mut SlideSession,
    owner: &RenderOwner,
    slide: &IpcValue,
    payload: IpcValue,
    preview: bool,
    save_redo_and_defer_journal: bool,
) -> Reply {
    if dry_fails(app, s, owner, &payload)? {
        return null();
    }
    let mut pushed = false;
    if preview {
        if !s.transform_preview {
            let redo = save_redo_and_defer_journal.then(|| s.core.redo_stack.clone());
            s.core.push_history().map_err(|e| thrown(e.0))?;
            if let Some(redo) = redo {
                s.preview_redo = Some(redo);
            }
            s.transform_preview = true;
            pushed = true;
        }
    } else if s.transform_preview {
        s.transform_preview = false;
        if save_redo_and_defer_journal {
            s.preview_redo = None;
        }
    } else {
        s.core.push_history().map_err(|e| thrown(e.0))?;
        pushed = true;
    }
    let request = TxnRequest::atomic(vec![payload]);
    let applied = if preview && save_redo_and_defer_journal {
        app.engine
            .run_txn(s.deck(), owner, &request)
            .map_err(|e| thrown(e.0))?
            .applied
    } else {
        app.journaled_txn(s, owner, OpSource::Edit, &request)?
            .applied
    };
    if !applied {
        if pushed {
            s.core.undo_stack.pop();
            if preview {
                s.transform_preview = false;
                if save_redo_and_defer_journal && let Some(redo) = s.preview_redo.take() {
                    s.core.redo_stack = redo;
                }
            }
        }
        return null();
    }
    Ok(or_null(app.rebuild_slide(s, owner, slide)?))
}

pub fn edit_transform(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let Some(payload) =
            transform_payload(app, s, slide, field(op_value, "fitWidthPx"), op_value)?
        else {
            return null();
        };
        let owner = render_owner(cx)?;
        gesture_step(
            app,
            s,
            &owner,
            slide,
            payload,
            truthy(field(op_value, "preview")),
            true,
        )
    })
}

pub fn cancel_transform_preview(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        if !s.transform_preview {
            return null();
        }
        if let Some(snapshot) = s.core.undo_stack.last().cloned() {
            s.core
                .restore_snapshot(&snapshot)
                .map_err(|e| thrown(e.0))?;
            s.core.undo_stack.pop();
        }
        s.transform_preview = false;
        if let Some(redo) = s.preview_redo.take() {
            s.core.redo_stack = redo;
        }
        s.core.schedule_history_notify();
        s.core.schedule_deck_broadcast();
        Ok(or_null(app.rebuild_slide(
            s,
            &render_owner(cx)?,
            prop(op_value, "slideIndex")?,
        )?))
    })
}

pub fn edit_transform_multi(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let mut ops = Vec::new();
        for item in ids_of(prop(op_value, "items")?) {
            match transform_payload(app, s, slide, field(op_value, "fitWidthPx"), &item)? {
                Some(payload) => ops.push(payload),
                None => return null(),
            }
        }
        if ops.is_empty() {
            return null();
        }
        let owner = render_owner(cx)?;
        Ok(
            match app.session_txn(s, &owner, TxnRequest::atomic(ops), OpSource::Edit)? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

fn gesture_edit(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(&App, &SlideSession, &IpcValue) -> Result<IpcValue, IpcError>,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let payload = build(app, s, op_value)?;
        let slide = prop(op_value, "slideIndex")?;
        let owner = render_owner(cx)?;
        gesture_step(
            app,
            s,
            &owner,
            slide,
            payload,
            truthy(field(op_value, "preview")),
            false,
        )
    })
}

pub fn set_shape_adjust(app: &App, cx: &CallContext, args: Args) -> Reply {
    gesture_edit(app, cx, &args, |_, _, o| {
        let slide = prop(o, "slideIndex")?;
        Ok(with_group(
            op("setShapeAdjust")
                .set("target", target(slide, Some(field(o, "sourceId"))))
                .set("adjust", p(o, "adjust")),
            o,
        )
        .build())
    })
}

pub fn set_shape_geometry(app: &App, cx: &CallContext, args: Args) -> Reply {
    gesture_edit(app, cx, &args, |app, s, o| {
        let scale = scale_of(app, s, prop(o, "fitWidthPx")?)?;
        let to_emu = |v: &IpcValue| num(js_round((number(v) / scale) * EMU_PER_PX_96));
        let slide = prop(o, "slideIndex")?;
        let path_px = prop(o, "pathPx")?;
        let cmds = ids_of(field(path_px, "cmds"))
            .iter()
            .map(|c| {
                obj([
                    ("op", p(c, "op")),
                    (
                        "pts",
                        IpcValue::Array(ids_of(field(c, "pts")).iter().map(to_emu).collect()),
                    ),
                ])
            })
            .collect();
        Ok(with_group(
            op("setShapeCustomGeometry")
                .set("target", target(slide, Some(field(o, "sourceId"))))
                .set(
                    "path",
                    obj([
                        ("w", to_emu(field(path_px, "w"))),
                        ("h", to_emu(field(path_px, "h"))),
                        ("cmds", IpcValue::Array(cmds)),
                    ]),
                ),
            o,
        )
        .build())
    })
}

// ---- the AI batch surface ----

fn compact(failures: &Option<Vec<super::engine::TxnFailure>>) -> IpcValue {
    match failures {
        Some(items) => IpcValue::Array(
            items
                .iter()
                .map(|f| {
                    obj([
                        ("index", num(f.index as f64)),
                        ("error", string(f.error.as_str())),
                    ])
                })
                .collect(),
        ),
        None => IpcValue::Undefined,
    }
}

pub fn apply_txn(app: &App, cx: &CallContext, args: Args) -> Reply {
    apply_txn_view(app, &render_owner(cx)?, args.get(0))
}

pub(super) fn apply_txn_view(app: &App, owner: &RenderOwner, req: &IpcValue) -> Reply {
    app.with_session(owner.view, |app, s| {
        let ops = match field(req, "ops") {
            IpcValue::Array(ops) => ops.clone(),
            _ => Vec::new(),
        };
        if ops.is_empty() || ops.len() > 50 {
            return Ok(obj([
                ("applied", IpcValue::Bool(false)),
                (
                    "failures",
                    IpcValue::Array(vec![obj([
                        ("index", num(0.0)),
                        (
                            "error",
                            string("ops must be a non-empty array (at most 50 per transaction)."),
                        ),
                    ])]),
                ),
            ]));
        }
        let isolation = if as_str(field(req, "isolation")) == Some("per_op") {
            Isolation::PerOp
        } else {
            Isolation::Atomic
        };
        let request = TxnRequest {
            ops: ops.clone(),
            isolation,
            dry_run: false,
            parts: Vec::new(),
            withhold: truthy(field(req, "withhold")),
        };
        if truthy(field(req, "dryRun")) {
            let r = app
                .engine
                .run_txn(s.deck(), owner, &request.dry())
                .map_err(|e| thrown(e.0))?;
            let o = Obj::new()
                .set("applied", IpcValue::Bool(false))
                .set("dryRun", IpcValue::Bool(true))
                .set(
                    "plan",
                    r.plan.clone().unwrap_or(IpcValue::Array(Vec::new())),
                )
                .set_if(r.failure_count() > 0, "failures", || compact(&r.failures));
            return Ok(o.build());
        }
        // plan before pushing history (a no-op request must not clear the redo stack)
        let plan = app
            .engine
            .run_txn(s.deck(), owner, &request.dry())
            .map_err(|e| thrown(e.0))?;
        let invalid = plan.failure_count();
        let refused = match isolation {
            Isolation::Atomic => invalid > 0,
            Isolation::PerOp => invalid >= ops.len(),
        };
        if refused {
            return Ok(obj([
                ("applied", IpcValue::Bool(false)),
                ("failures", compact(&plan.failures)),
            ]));
        }
        let r = app.pushed_txn(s, owner, OpSource::Batch, &request)?;
        if !r.applied {
            return Ok(obj([
                ("applied", IpcValue::Bool(false)),
                ("failures", compact(&r.failures)),
            ]));
        }
        // some ops change only package state: without this the session would still look clean
        s.core.mark_meta_dirty();
        // post-pass mirroring the dedicated shims: slides are re-found by the
        // executor-stamped durable id
        let mut rendered: Vec<(usize, Option<IpcValue>)> = Vec::new();
        for rec in r.records.iter().flatten() {
            let Some(id) = rec.slide_id.as_deref().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(index) = app
                .engine
                .slide_index_of_id(s.deck(), id)
                .map_err(|e| thrown(e.0))?
            else {
                continue;
            };
            let name = as_str(field(&rec.op, "op")).unwrap_or("");
            if name == "setTableStyle" || name == "setChart" {
                app.rebuild_slide_with_reparse(s, owner, &num(index as f64))?;
                rendered.retain(|(i, _)| *i != index);
                continue;
            }
            let el = field(field(&rec.op, "target"), "el");
            if !truthy(el)
                || truthy(field(&rec.op, "group"))
                || !matches!(name, "setText" | "setFont" | "setParagraphFormat")
                || (name == "setText" && truthy(field(&rec.after, "levelDirty")))
            {
                continue;
            }
            if name == "setParagraphFormat"
                && truthy(field(field(&rec.op, "format"), "indentDelta"))
            {
                app.engine
                    .materialize_slide(s.deck(), index)
                    .map_err(|e| thrown(e.0))?;
                rendered.retain(|(i, _)| *i != index);
                continue;
            }
            let cached = rendered.iter().position(|(i, _)| *i == index);
            let slide_value = num(index as f64);
            let current = match cached {
                Some(at) => rendered[at].1.clone(),
                None => app.rebuild_slide(s, owner, &slide_value)?,
            };
            let next = autofit_both(app, s, owner, &slide_value, el, current)?;
            match cached {
                Some(at) => rendered[at].1 = next,
                None => rendered.push((index, next)),
            }
        }
        let records = r
            .records
            .iter()
            .flatten()
            .map(|rec| {
                let t = field(&rec.op, "target");
                let mut record = Obj::new().set("op", p(&rec.op, "op"));
                if truthy(t) {
                    let el = field(t, "el");
                    let text = format!(
                        "{}{}",
                        js_string(field(t, "slide")),
                        if truthy(el) {
                            format!("/{}", js_string(el))
                        } else {
                            String::new()
                        }
                    );
                    record = record.set("target", string(text));
                }
                if let Some(created) = &rec.created {
                    record = record.set("created", IpcValue::Array(created.clone()));
                }
                record.build()
            })
            .collect();
        let o = Obj::new()
            .set("applied", IpcValue::Bool(true))
            .set("records", IpcValue::Array(records))
            .set_if(r.failure_count() > 0, "failures", || compact(&r.failures))
            .set("slides", app.render_all(s, owner)?);
        Ok(o.build())
    })
}

/// Dry-run `ops`, then push + execute; returns `Ok(Ok(result))` or `Ok(Err(error_obj))`.
fn plan_and_push_atomic(
    app: &App,
    s: &mut SlideSession,
    owner: &RenderOwner,
    source: OpSource,
    ops: Vec<IpcValue>,
    fallback_error: &str,
) -> Result<Result<TxnResult, IpcValue>, IpcError> {
    let plan = app
        .engine
        .run_txn(s.deck(), owner, &TxnRequest::atomic(ops.clone()).dry())
        .map_err(|e| thrown(e.0))?;
    if plan.failure_count() > 0 {
        return Ok(Err(obj([(
            "error",
            string(first_error(&plan).unwrap_or_default()),
        )])));
    }
    let r = app.pushed_txn(s, owner, source, &TxnRequest::atomic(ops))?;
    if !r.applied {
        return Ok(Err(obj([(
            "error",
            string(first_error(&r).unwrap_or_else(|| fallback_error.into())),
        )])));
    }
    Ok(Ok(r))
}

pub fn apply_edit_script(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let ops = app
            .engine
            .map_script_ops(s.deck(), op_value)
            .map_err(|e| thrown(e.0))?;
        if ops.is_empty() {
            return null();
        }
        let owner = render_owner(cx)?;
        let r = match plan_and_push_atomic(
            app,
            s,
            &owner,
            OpSource::Script,
            ops,
            "the transaction could not be applied",
        )? {
            Ok(r) => r,
            Err(err_obj) => return Ok(err_obj),
        };
        let slide = field(op_value, "slideIndex");
        let mut rendered = app.rebuild_slide(s, &owner, slide)?;
        for rec in r.records.iter().flatten() {
            let o = &rec.op;
            let el = field(field(o, "target"), "el");
            if !truthy(el) || truthy(field(o, "group")) || rendered.is_none() {
                continue;
            }
            match as_str(field(o, "op")) {
                Some("setText") if truthy(field(&rec.after, "levelDirty")) => continue,
                Some("setText" | "setFont" | "setParagraphFormat") => {
                    rendered = autofit_both(app, s, &owner, slide, el, rendered)?;
                }
                _ => {}
            }
        }
        Ok(match rendered {
            Some(slide) => obj([("slide", slide)]),
            None => IpcValue::Null,
        })
    })
}

pub fn apply_theme(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let payload = op("applyTheme")
            .set("name", prop(op_value, "name")?.clone())
            .set("colors", p(op_value, "colors"))
            .set_if(truthy(field(op_value, "majorFont")), "majorFont", || {
                p(op_value, "majorFont")
            })
            .set_if(truthy(field(op_value, "minorFont")), "minorFont", || {
                p(op_value, "minorFont")
            })
            .build();
        let owner = render_owner(cx)?;
        let r = match plan_and_push_atomic(
            app,
            s,
            &owner,
            OpSource::Edit,
            vec![payload],
            "applyTheme failed",
        )? {
            Ok(r) => r,
            Err(err_obj) => return Ok(err_obj),
        };
        let after = r
            .records
            .as_ref()
            .and_then(|r| r.first())
            .map_or(IpcValue::Undefined, |rec| rec.after.clone());
        if as_num(field(&after, "patched")) == Some(0.0)
            && as_num(field(&after, "remapped")) == Some(0.0)
        {
            // nothing matched the spec; the op only baked pending edits: not an undo step
            s.core.undo_stack.pop();
            return null();
        }
        // reparse so every element's resolved colors/fonts refresh
        app.engine.reparse_deck(s.deck()).map_err(|e| thrown(e.0))?;
        // the session-level flag preserves the "unsaved" state (reset on save)
        s.core.mark_meta_dirty();
        s.fit_width_px = number(field(op_value, "fitWidthPx"));
        app.render_all(s, &owner)
    })
}

// ---- media reads ----

fn av_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp4" | "m4v" | "mov" => "video/mp4",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        _ => return None,
    })
}

/// The largest model or recording read whole (`ATTACHABLE_MAX_BYTES`)
const MEDIA_MAX_BYTES: usize = 50 * 1024 * 1024;

impl App {
    /// `refuseOversizedMedia(limit)`: tells the user, answers null
    pub fn refuse_oversized_media(&self, limit_bytes: usize) {
        let detail = self.tm(
            "errTooLarge",
            &[(
                "mb",
                JsonValue::Number(limit_bytes as f64 / 1024.0 / 1024.0),
            )],
        );
        self.show_presentation_error(detail);
    }

    /// `showPresentationError(detail)`: a message box not awaited
    pub fn show_presentation_error(&self, detail: String) {
        let parent = self.shell.dialog_parent();
        let dialogs = self.dialogs.clone();
        let message = MessageBox {
            kind: Some("error".into()),
            title: None,
            message: product_name(Some(self.lang().as_str())).to_owned(),
            detail: Some(detail),
            buttons: Vec::new(),
            default_id: None,
            cancel_id: None,
            checkbox_label: None,
        };
        self.services.workers.spawn(Box::new(move || {
            dialogs.message(parent, &message);
        }));
    }
}

pub fn media_data(app: &App, cx: &CallContext, args: Args) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        let Some(index) = slide_index(args.get(0), slide_count(app, s)?) else {
            return null();
        };
        let Some(media) = app
            .engine
            .picture_media(s.deck(), index, as_str(args.get(1)).unwrap_or(""))
            .map_err(|e| thrown(e.0))?
        else {
            return null();
        };
        if media.external {
            return Ok(obj([
                ("kind", string(media.kind)),
                ("dataUrl", string(media.target)),
            ]));
        }
        let Some(bytes) = app
            .engine
            .read_part(s.deck(), &media.target)
            .map_err(|e| thrown(e.0))?
        else {
            return null();
        };
        let ext = media.target.rsplit('.').next().unwrap_or("").to_lowercase();
        let mime = av_mime(&ext).unwrap_or(if media.kind == "video" {
            "video/mp4"
        } else {
            "audio/mpeg"
        });
        Ok(obj([
            ("kind", string(media.kind)),
            (
                "dataUrl",
                string(format!("data:{mime};base64,{}", jscompat::base64(&bytes))),
            ),
        ]))
    })
}

pub fn model3d_data(app: &App, cx: &CallContext, args: Args) -> Reply {
    let (bytes, oversized) = {
        let state = app.state.borrow();
        let Some(s) = state.session(cx.sender.view) else {
            return null();
        };
        let target = match slide_index(args.get(0), slide_count(app, s)?) {
            Some(i) => app
                .engine
                .model3d_target(s.deck(), i, as_str(args.get(1)).unwrap_or(""))
                .map_err(|e| thrown(e.0))?,
            None => None,
        };
        let bytes = match target {
            Some(target) => app
                .engine
                .read_part(s.deck(), &target)
                .map_err(|e| thrown(e.0))?,
            None => None,
        };
        let oversized = bytes.as_ref().is_some_and(|b| b.len() > MEDIA_MAX_BYTES);
        (bytes, oversized)
    };
    if oversized {
        app.refuse_oversized_media(MEDIA_MAX_BYTES);
        return null();
    }
    Ok(bytes.map_or(IpcValue::Null, crate::value::buffer))
}

// ---- layouts ----

/// `resolveLayoutPath(session, layoutPath)`: 'builtin:<key>' virtual paths
/// get injected into the package on first use
fn resolve_layout_path(
    app: &App,
    s: &SlideSession,
    layout: &IpcValue,
) -> Result<Option<IpcValue>, IpcError> {
    match as_str(layout).and_then(|l| l.strip_prefix("builtin:")) {
        Some(key) => Ok(app
            .engine
            .ensure_builtin_layout(s.deck(), key)
            .map_err(|e| thrown(e.0))?
            .map(string)),
        None => Ok(match layout {
            IpcValue::Undefined | IpcValue::Null => None,
            other => Some(other.clone()),
        }),
    }
}

pub fn get_layouts(app: &App, cx: &CallContext, _args: Args) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        Ok(obj([
            (
                "layouts",
                app.engine.layouts(s.deck()).map_err(|e| thrown(e.0))?,
            ),
            (
                "size",
                app.size_value(app.engine.size(s.deck()).map_err(|e| thrown(e.0))?),
            ),
        ]))
    })
}

pub fn add_slide_with_layout(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let owner = render_owner(cx)?;
        let before = app.engine.slide_paths(s.deck()).map_err(|e| thrown(e.0))?;
        let source = field(op_value, "sourceIndex");
        // 'builtin:' resolution may inject a layout part: it runs inside the undo step
        let applied = app.history_step(s, |s| {
            let layout = resolve_layout_path(app, s, prop(op_value, "layoutPath")?)?;
            let applied = if let Some(layout) = layout {
                let o = op("addSlideWithLayout")
                    .set("target", target(source, None))
                    .set("layoutPath", layout)
                    .build();
                app.journaled_txn(s, &owner, OpSource::Edit, &TxnRequest::atomic(vec![o]))?
                    .applied
            } else {
                false
            };
            Ok((applied, applied))
        })?;
        if !applied {
            return null();
        }
        s.fit_width_px = number(field(op_value, "fitWidthPx"));
        s.core.mark_meta_dirty();
        let update = app.build_slide_update(s, &owner, &before, &[])?;
        Ok(Obj::from_value(update)
            .set("index", num(number(source) + 1.0))
            .build())
    })
}

pub fn set_slide_layout(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let owner = render_owner(cx)?;
        let slide = field(op_value, "slideIndex");
        let applied = app.history_step(s, |s| {
            let layout_value = prop(op_value, "layoutPath")?;
            let layout = resolve_layout_path(app, s, layout_value)?;
            // a named layout that fails to resolve is an error; an absent layoutPath means reset
            let applied = if truthy(layout_value) && layout.is_none() {
                false
            } else {
                let mut o = op("setSlideLayout").set("target", target(slide, None));
                if let Some(layout) = layout.filter(truthy) {
                    o = o.set("layoutPath", layout);
                }
                app.journaled_txn(
                    s,
                    &owner,
                    OpSource::Edit,
                    &TxnRequest::atomic(vec![o.build()]),
                )?
                .applied
            };
            Ok((applied, applied))
        })?;
        if !applied {
            return null();
        }
        Ok(or_null(app.rebuild_slide(s, &owner, slide)?))
    })
}

// ---- tables and charts ----

fn reparse_and_rebind(
    app: &App,
    s: &mut SlideSession,
    owner: &RenderOwner,
    slide: &IpcValue,
    el_index: Option<usize>,
) -> Reply {
    let Some(rebuilt) = app.rebuild_slide_with_reparse(s, owner, slide)? else {
        return null();
    };
    let new_id = slide_index(slide, slide_count(app, s)?)
        .zip(el_index)
        .map(|(i, e)| app.engine.element_id_at(s.deck(), i, e))
        .transpose()
        .map_err(|e| thrown(e.0))?
        .flatten();
    Ok(obj([
        ("slide", rebuilt),
        ("sourceId", new_id.map_or(IpcValue::Null, string)),
    ]))
}

pub fn edit_table_style(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let Some(index) = slide_index(slide, slide_count(app, s)?) else {
            return null();
        };
        // a reparse regenerates element ids: look up the new id by element index
        let el_index = app
            .engine
            .element_index(
                s.deck(),
                index,
                as_str(field(op_value, "sourceId")).unwrap_or(""),
            )
            .map_err(|e| thrown(e.0))?;
        let mut o =
            op("setTableStyle").set("target", target(slide, Some(field(op_value, "sourceId"))));
        if let IpcValue::Object(entries) = op_value {
            for (key, value) in entries {
                if key != "slideIndex" && key != "sourceId" {
                    o = o.set(key, value.clone());
                }
            }
        }
        let owner = render_owner(cx)?;
        if app
            .push_and_journal(
                s,
                &owner,
                OpSource::Edit,
                &TxnRequest::atomic(vec![o.build()]),
            )?
            .is_none()
        {
            return null();
        }
        reparse_and_rebind(app, s, &owner, slide, el_index)
    })
}

/// `mixHex(hex, target, ratio)`
fn mix_hex(hex: &str, target: f64, ratio: f64) -> String {
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    let Some(v) = (digits.len() == 6)
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
    else {
        return hex.to_owned();
    };
    let ch = |x: u32| js_round(f64::from(x) + (target - f64::from(x)) * ratio) as u32;
    let (r, g, b) = (ch((v >> 16) & 255), ch((v >> 8) & 255), ch(v & 255));
    format!("#{:06X}", (r << 16) | (g << 8) | b)
}

const FALLBACK_ACCENTS: [&str; 6] = [
    "#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47",
];

/// `chartColorSchemes(opened)`: `[{ key, label, colors }]`
fn color_schemes(
    app: &App,
    s: &SlideSession,
) -> Result<Vec<(String, String, Vec<String>)>, IpcError> {
    let acc: Vec<String> = app
        .engine
        .theme_accents(s.deck())
        .map_err(|e| thrown(e.0))?
        .unwrap_or_else(|| FALLBACK_ACCENTS.iter().map(|c| (*c).to_owned()).collect());
    let mut rot: Vec<String> = acc.iter().skip(3).cloned().collect();
    rot.extend(acc.iter().take(3).cloned());
    let mono = |c: &str| {
        vec![
            mix_hex(c, 0.0, 0.25),
            c.to_owned(),
            mix_hex(c, 255.0, 0.25),
            mix_hex(c, 255.0, 0.45),
            mix_hex(c, 255.0, 0.65),
        ]
    };
    let mut out = vec![
        (
            "default".to_owned(),
            app.tm("schemeThemeDefault", &[]),
            Vec::new(),
        ),
        (
            "colorful".to_owned(),
            app.tm("schemeColorful", &[]),
            acc.clone(),
        ),
        ("colorful2".to_owned(), app.tm("schemeColorful2", &[]), rot),
    ];
    for (i, c) in acc.iter().enumerate() {
        out.push((
            format!("mono-accent{}", i + 1),
            app.tm("schemeMono", &[("n", JsonValue::Number((i + 1) as f64))]),
            mono(c),
        ));
    }
    Ok(out)
}

/// the legacy fixed schemes, kept as fallback
fn legacy_scheme(key: &str) -> Option<Vec<&'static str>> {
    Some(match key {
        "default" => vec![],
        "blue" => vec!["#2E75B6", "#4472C4", "#5B9BD5", "#70AD47", "#ED7D31"],
        "warm" => vec!["#ED7D31", "#FFC000", "#FF0000", "#C55A11", "#833C00"],
        "cool" => vec!["#0070C0", "#00B0F0", "#00B0A0", "#7030A0", "#2E75B6"],
        "mono" => vec!["#404040", "#666666", "#888888", "#AAAAAA", "#CCCCCC"],
        _ => return None,
    })
}

pub fn chart_color_schemes(app: &App, cx: &CallContext, _args: Args) -> Reply {
    let state = app.state.borrow();
    let Some(s) = state.session(cx.sender.view) else {
        return null();
    };
    Ok(IpcValue::Array(
        color_schemes(app, s)?
            .into_iter()
            .map(|(key, label, colors)| {
                obj([
                    ("key", string(key)),
                    ("label", string(label)),
                    (
                        "colors",
                        IpcValue::Array(colors.into_iter().map(string).collect()),
                    ),
                ])
            })
            .collect(),
    ))
}

pub fn get_chart_data(app: &App, cx: &CallContext, args: Args) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        let Some(index) = slide_index(args.get(0), slide_count(app, s)?) else {
            return null();
        };
        app.engine
            .chart_data(s.deck(), index, as_str(args.get(1)).unwrap_or(""))
            .map_err(|e| thrown(e.0))
    })
}

pub fn edit_chart(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    let view = cx.sender.view;
    // the confirmation needs no state: ask first when the chart comes from another app
    let (el_index, imported, ai_run) = {
        let state = app.state.borrow();
        let Some(s) = state.session(view) else {
            return null();
        };
        let slide = prop(op_value, "slideIndex")?;
        let Some(index) = slide_index(slide, slide_count(app, s)?) else {
            return null();
        };
        let id = as_str(field(op_value, "sourceId")).unwrap_or("");
        (
            app.engine
                .element_index(s.deck(), index, id)
                .map_err(|e| thrown(e.0))?,
            app.engine
                .is_imported_chart(s.deck(), index, id)
                .map_err(|e| thrown(e.0))?,
            s.core.ai_run,
        )
    };
    if imported {
        // confirm before the first edit of a chart from an imported file
        let options = MessageBox {
            kind: Some("warning".into()),
            title: None,
            message: app.tm("chartSimplifyTitle", &[]),
            detail: Some(app.tm("chartSimplifyBody", &[])),
            buttons: vec![app.tm("chartSimplifyOk", &[]), app.tm("btnCancel", &[])],
            default_id: Some(0),
            cancel_id: Some(1),
            checkbox_label: None,
        };
        if app.message_box(app.shell.dialog_parent(), &options) != 0 {
            return null();
        }
    }
    app.with_session(view, |app, s| {
        if s.core.ai_run != ai_run {
            return null();
        }
        let slide = field(op_value, "slideIndex");
        let kind = field(op_value, "kind");
        let bar_h = as_str(kind) == Some("barH");
        let mut patch = Obj::new()
            .set_if(truthy(kind), "kind", || {
                if bar_h { string("bar") } else { kind.clone() }
            })
            .set_if(bar_h, "barDir", || string("bar"));
        for key in ["categories", "series"] {
            patch = patch.set_if(truthy(field(op_value, key)), key, || p(op_value, key));
        }
        patch = patch.set_if(
            !matches!(field(op_value, "title"), IpcValue::Undefined),
            "title",
            || p(op_value, "title"),
        );
        if let Some(scheme) = as_str(field(op_value, "colorScheme")).filter(|k| !k.is_empty()) {
            let colors = color_schemes(app, s)?
                .into_iter()
                .find(|(key, _, _)| key == scheme)
                .map(|(_, _, colors)| colors)
                .or_else(|| {
                    legacy_scheme(scheme).map(|c| c.into_iter().map(str::to_owned).collect())
                });
            patch = patch.set(
                "colorScheme",
                colors.map_or(IpcValue::Undefined, |c| {
                    IpcValue::Array(c.into_iter().map(string).collect())
                }),
            );
        }
        patch = patch.set_if(truthy(field(op_value, "legendPos")), "legendPos", || {
            p(op_value, "legendPos")
        });
        for key in [
            "dataLabels",
            "gridlines",
            "catAxisTitle",
            "valAxisTitle",
            "gapWidthPct",
        ] {
            patch = patch.set_if(
                !matches!(field(op_value, key), IpcValue::Undefined),
                key,
                || p(op_value, key),
            );
        }
        let patch = patch
            .set_if(
                truthy(field(op_value, "switchRowCol")),
                "switchRowCol",
                || IpcValue::Bool(true),
            )
            .set_if(
                truthy(field(op_value, "pointColors")),
                "pointColors",
                || p(op_value, "pointColors"),
            )
            .build();
        let o = op("setChart")
            .set("target", target(slide, Some(field(op_value, "sourceId"))))
            .set("patch", patch)
            .build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        reparse_and_rebind(app, s, &owner, slide, el_index)
    })
}
