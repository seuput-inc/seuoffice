//! The edit channels of `slides-main.ts` that are shims over one pptx-ops
//! transaction: the handler turns the renderer's operation into ops,
//! `session_txn` wraps them in one undo step, and the answer is the rebuilt
//! slide or a slide update. See [`super::session`] for the pattern.

use main_core::slides::session_state::OpSource;
use shell_contract::ipc::CallContext;
use shell_contract::{IpcError, IpcValue};

use super::engine::{RenderOwner, TxnRequest, TxnResult};
use super::session::{
    EMU_PER_PT, EMU_PER_PX_96, Obj, emu_box, js_round, null, number, op, prop, render_owner,
    slide_index, target,
};
use super::state::{App, SlideSession};
use super::{Route, now_render as now};
use crate::value::{
    Args, as_num, as_str, field, is_nullish, num, obj, or_null, string, thrown, truthy,
};

type Reply = Result<IpcValue, IpcError>;

fn p(value: &IpcValue, key: &str) -> IpcValue {
    field(value, key).clone()
}

/// `op.fitWidthPx / (deck.size.cx / EMU_PER_PX_96)`
pub(super) fn scale_of(app: &App, s: &SlideSession, fit: &IpcValue) -> Result<f64, IpcError> {
    Ok(number(fit) / (app.engine.size(s.deck()).map_err(|e| thrown(e.0))?.cx / EMU_PER_PX_96))
}

/// `...(op.groupId ? { group: op.groupId } : {})`
fn with_group(o: Obj, op_value: &IpcValue) -> Obj {
    o.set_if(truthy(field(op_value, "groupId")), "group", || {
        p(op_value, "groupId")
    })
}

fn before_paths(app: &App, s: &SlideSession) -> Result<Vec<String>, IpcError> {
    app.engine.slide_paths(s.deck()).map_err(|e| thrown(e.0))
}

fn first_created(r: &TxnResult) -> IpcValue {
    r.records
        .as_ref()
        .and_then(|r| r.first())
        .and_then(|r| r.created.as_ref())
        .and_then(|c| c.first())
        .cloned()
        .unwrap_or(IpcValue::Undefined)
}

/// A shim of one atomic transaction answering the rebuilt slide of `op.slideIndex`.
fn rebuild_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(&App, &SlideSession, &IpcValue) -> Result<Vec<IpcValue>, IpcError>,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let ops = build(app, s, op_value)?;
        let slide = prop(op_value, "slideIndex")?;
        let owner = render_owner(cx)?;
        Ok(
            match app.session_txn(s, &owner, TxnRequest::atomic(ops), OpSource::Edit)? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

/// Same as [`rebuild_shim`] but using `push_and_journal` instead of `session_txn`.
fn journal_rebuild_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(&IpcValue, &IpcValue) -> Result<IpcValue, IpcError>,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let o = build(op_value, slide)?;
        let owner = render_owner(cx)?;
        Ok(
            match app.push_and_journal(s, &owner, OpSource::Edit, &TxnRequest::atomic(vec![o]))? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

/// `{ slide, sourceId }` of an insert.
fn inserted(
    app: &App,
    s: &SlideSession,
    owner: &RenderOwner,
    slide: &IpcValue,
    r: &TxnResult,
) -> Reply {
    Ok(match app.rebuild_slide(s, owner, slide)? {
        Some(rebuilt) => obj([("slide", rebuilt), ("sourceId", first_created(r))]),
        None => IpcValue::Null,
    })
}

pub(super) fn stroke_value(stroke: &IpcValue) -> IpcValue {
    obj([
        ("color", p(stroke, "color")),
        (
            "widthEmu",
            num(js_round(number(field(stroke, "widthPt")) * EMU_PER_PT)),
        ),
    ])
}

/// Macro for simple single-op `rebuild_shim` handlers.
macro_rules! simple_rebuild_shim {
    // Element target (`target(slide, Some(sourceId))`), optional group wrapper, direct copied fields.
    ($fn_name:ident, el $op_name:literal $(, $group:ident)? ; [$($dst:literal : $src:literal),* $(,)?]) => {
        pub fn $fn_name(app: &App, cx: &CallContext, args: Args) -> Reply {
            rebuild_shim(app, cx, &args, |_, _, o| {
                let slide = prop(o, "slideIndex")?;
                let built = op($op_name).set("target", target(slide, Some(field(o, "sourceId"))));
                $(let built = built.set($dst, p(o, $src));)*
                $(let built = $group(built, o);)?
                Ok(vec![built.build()])
            })
        }
    };
    // Slide target (`target(slide, None)`), optional group wrapper, direct copied fields.
    ($fn_name:ident, slide $op_name:literal $(, $group:ident)? ; [$($dst:literal : $src:literal),* $(,)?]) => {
        pub fn $fn_name(app: &App, cx: &CallContext, args: Args) -> Reply {
            rebuild_shim(app, cx, &args, |_, _, o| {
                let slide = prop(o, "slideIndex")?;
                let built = op($op_name).set("target", target(slide, None));
                $(let built = built.set($dst, p(o, $src));)*
                $(let built = $group(built, o);)?
                Ok(vec![built.build()])
            })
        }
    };
}

pub fn routes(app: &App) -> Vec<Route> {
    vec![
        now(app, "slides:add-element", add_element),
        now(app, "slides:delete-element", delete_element),
        now(app, "slides:delete-elements", delete_elements),
        now(app, "slides:edit-stroke", edit_stroke),
        now(app, "slides:flip-elements", flip_elements),
        now(app, "slides:edit-picture-src-rect", edit_picture_src_rect),
        now(app, "slides:group-elements", group_elements),
        now(app, "slides:ungroup-element", ungroup_element),
        now(app, "slides:edit-fill", edit_fill),
        now(app, "slides:edit-picture-opacity", edit_picture_opacity),
        now(app, "slides:batch-edit-transform", batch_edit_transform),
        now(
            app,
            "slides:edit-connector-endpoints",
            edit_connector_endpoints,
        ),
        now(app, "slides:reorder-element", reorder_element),
        now(app, "slides:change-shape", change_shape),
        now(app, "slides:set-text-anchor", set_text_anchor),
        now(app, "slides:set-effects", set_effects),
        now(app, "slides:set-element-hidden", set_element_hidden),
        now(app, "slides:set-element-name", set_element_name),
        now(app, "slides:edit-table-cell", edit_table_cell),
        now(app, "slides:table-merge", table_merge),
        now(app, "slides:table-structure", table_structure),
        now(app, "slides:set-table-row-height", set_table_row_height),
        now(app, "slides:set-table-cell-anchor", set_table_cell_anchor),
        now(app, "slides:set-table-col-width", set_table_col_width),
        now(app, "slides:add-table", add_table),
        now(app, "slides:add-chart", add_chart),
        now(app, "slides:add-smartart", add_smartart),
        now(app, "slides:add-slide", add_slide),
        now(app, "slides:add-blank-slide", add_blank_slide),
        now(app, "slides:delete-slide", delete_slide),
        now(app, "slides:delete-slides", delete_slides),
        now(app, "slides:duplicate-slides", duplicate_slides),
        now(app, "slides:set-slides-hidden", set_slides_hidden),
        now(app, "slides:set-hidden", set_hidden),
        now(app, "slides:set-slide-size", set_slide_size),
        super::now(app, "slides:get-slide-size", get_slide_size),
        now(app, "slides:find-replace", find_replace),
        now(app, "slides:apply-header-footer", apply_header_footer),
        now(app, "slides:set-transition", set_transition),
        now(app, "slides:set-advance-times", set_advance_times),
        now(app, "slides:set-animations", set_animations),
        now(app, "slides:set-notes", set_notes),
        super::now(app, "slides:get-sections", get_sections),
        now(app, "slides:set-sections", set_sections),
        now(app, "slides:add-section", add_section),
        now(app, "slides:rename-section", rename_section),
        now(app, "slides:remove-section", remove_section),
        now(app, "slides:move-section", move_section),
        now(app, "slides:move-slide", move_slide),
    ]
}

pub fn add_element(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let scale = scale_of(app, s, prop(op_value, "fitWidthPx")?)?;
        let slide = prop(op_value, "slideIndex")?;
        let paragraphs = match field(op_value, "paragraphs") {
            IpcValue::Array(items) if !items.is_empty() => Some(IpcValue::Array(items.clone())),
            _ => as_str(field(op_value, "text"))
                .filter(|t| !t.is_empty())
                .map(|text| {
                    IpcValue::Array(
                        text.split('\n')
                            .map(|line| {
                                obj([(
                                    "runs",
                                    IpcValue::Array(vec![obj([("text", string(line))])]),
                                )])
                            })
                            .collect(),
                    )
                }),
        };
        let o = op("addElement")
            .set("target", target(slide, None))
            .set("kind", p(op_value, "kind"))
            .set(
                "offset",
                emu_box(
                    scale,
                    number(field(op_value, "xPx")),
                    number(field(op_value, "yPx")),
                    number(field(op_value, "wPx")),
                    number(field(op_value, "hPx")),
                ),
            )
            .set_if(paragraphs.is_some(), "paragraphs", || {
                paragraphs.clone().unwrap_or(IpcValue::Undefined)
            })
            .set_if(truthy(field(op_value, "fillColor")), "fill", || {
                p(op_value, "fillColor")
            })
            .set_if(truthy(field(op_value, "stroke")), "stroke", || {
                stroke_value(field(op_value, "stroke"))
            })
            .set_if(truthy(field(op_value, "bodyPr")), "bodyPr", || {
                p(op_value, "bodyPr")
            })
            .build();
        let owner = render_owner(cx)?;
        let Some(r) = app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
        else {
            return null();
        };
        inserted(app, s, &owner, slide, &r)
    })
}

pub fn delete_element(app: &App, cx: &CallContext, args: Args) -> Reply {
    journal_rebuild_shim(app, cx, &args, |o, slide| {
        Ok(op("deleteElement")
            .set("target", target(slide, Some(field(o, "sourceId"))))
            .build())
    })
}

pub fn delete_elements(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let ids = match prop(op_value, "sourceIds")? {
            IpcValue::Array(ids) => ids.clone(),
            _ => return Err(super::session::prop(&IpcValue::Undefined, "length").unwrap_err()),
        };
        if ids.is_empty() {
            return null();
        }
        let slide = field(op_value, "slideIndex");
        let ops = ids
            .iter()
            .map(|id| {
                op("deleteElement")
                    .set("target", target(slide, Some(id)))
                    .build()
            })
            .collect();
        let owner = render_owner(cx)?;
        Ok(
            match app.session_txn(s, &owner, TxnRequest::per_op(ops), OpSource::Edit)? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

pub fn edit_stroke(app: &App, cx: &CallContext, args: Args) -> Reply {
    journal_rebuild_shim(app, cx, &args, |op_value, slide| {
        let stroke = field(op_value, "stroke");
        let patch = if truthy(stroke) {
            let mut o = Obj::new().set("color", p(stroke, "color")).set(
                "widthEmu",
                num(js_round(number(field(stroke, "widthPt")) * EMU_PER_PT)),
            );
            for key in ["dash", "cap", "join", "compound"] {
                o = o.set_if(truthy(field(stroke, key)), key, || p(stroke, key));
            }
            let gradient = field(stroke, "gradient");
            o = o.set_if(truthy(gradient), "gradient", || {
                obj([
                    ("stops", p(gradient, "stops")),
                    (
                        "angle",
                        num(js_round(number(field(gradient, "angleDeg")) * 60000.0)),
                    ),
                ])
            });
            o.build()
        } else {
            IpcValue::Null
        };
        Ok(with_group(
            op("setStroke")
                .set("target", target(slide, Some(field(op_value, "sourceId"))))
                .set("stroke", patch),
            op_value,
        )
        .build())
    })
}

simple_rebuild_shim!(flip_elements, slide "flipElements", with_group; ["els": "sourceIds", "axis": "axis"]);

pub fn edit_picture_src_rect(app: &App, cx: &CallContext, args: Args) -> Reply {
    rebuild_shim(app, cx, &args, |app, s, o| {
        let slide = prop(o, "slideIndex")?;
        let box_px = field(o, "boxPx");
        let boxed = if truthy(box_px) && truthy(field(o, "fitWidthPx")) {
            Some(emu_box(
                scale_of(app, s, field(o, "fitWidthPx"))?,
                number(field(box_px, "x")),
                number(field(box_px, "y")),
                number(field(box_px, "w")),
                number(field(box_px, "h")),
            ))
        } else {
            None
        };
        Ok(vec![
            op("setPictureSrcRect")
                .set("target", target(slide, Some(field(o, "sourceId"))))
                .set("srcRect", p(o, "srcRect"))
                .set_if(boxed.is_some(), "box", || {
                    boxed.clone().unwrap_or(IpcValue::Undefined)
                })
                .build(),
        ])
    })
}

pub fn group_elements(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let o = op("groupElements")
            .set("target", target(slide, None))
            .set("els", p(op_value, "sourceIds"))
            .build();
        let owner = render_owner(cx)?;
        let Some(r) = app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
        else {
            return null();
        };
        Ok(match app.rebuild_slide(s, &owner, slide)? {
            Some(rendered) => obj([("slide", rendered), ("groupId", first_created(&r))]),
            None => IpcValue::Null,
        })
    })
}

simple_rebuild_shim!(ungroup_element, el "ungroupElement"; []);

/// IPC gradient to the engine's fill (`gradientStops`, `gradientPathKind`, `gradientFillTo`)
pub fn fill_value(fill: &IpcValue) -> IpcValue {
    if let IpcValue::String(_) = fill {
        return fill.clone();
    }
    let g = field(fill, "gradient");
    let stops = match field(g, "stops") {
        IpcValue::Array(items) if !items.is_empty() => IpcValue::Array(items.clone()),
        _ => IpcValue::Array(vec![
            obj([("pos", num(0.0)), ("color", p(g, "from"))]),
            obj([("pos", num(1.0)), ("color", p(g, "to"))]),
        ]),
    };
    let path = if truthy(field(g, "path")) {
        Some(p(g, "path"))
    } else if truthy(field(g, "radial")) {
        Some(string("circle"))
    } else {
        None
    };
    let o = Obj::new().set("stops", stops);
    match path {
        Some(path) => {
            let center = field(g, "center");
            o.set("path", path)
                .set_if(truthy(center), "fillTo", || {
                    let (x, y) = (number(field(center, "x")), number(field(center, "y")));
                    obj([
                        ("l", num(x)),
                        ("t", num(y)),
                        ("r", num(1.0 - x)),
                        ("b", num(1.0 - y)),
                    ])
                })
                .build()
        }
        None => o
            .set(
                "angle",
                num(js_round(
                    as_num(field(g, "angleDeg")).unwrap_or(0.0) * 60000.0,
                )),
            )
            .build(),
    }
}

pub fn edit_fill(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let fill = fill_value(prop(op_value, "fill")?);
        let slide = prop(op_value, "slideIndex")?;
        let o = with_group(
            op("setFill")
                .set("target", target(slide, Some(field(op_value, "sourceId"))))
                .set("fill", fill),
            op_value,
        )
        .build();
        let owner = render_owner(cx)?;
        Ok(
            match app.push_and_journal(s, &owner, OpSource::Edit, &TxnRequest::atomic(vec![o]))? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

simple_rebuild_shim!(edit_picture_opacity, el "setPictureOpacity"; ["opacity": "opacity"]);

/// the box of one item of a transform batch (`toEmu` of the px box)
fn item_box(scale: f64, item: &IpcValue) -> IpcValue {
    emu_box(
        scale,
        number(field(item, "xPx")),
        number(field(item, "yPx")),
        number(field(item, "wPx")),
        number(field(item, "hPx")),
    )
}

pub fn batch_edit_transform(app: &App, cx: &CallContext, args: Args) -> Reply {
    rebuild_shim(app, cx, &args, |app, s, o| {
        let scale = scale_of(app, s, prop(o, "fitWidthPx")?)?;
        let slide = prop(o, "slideIndex")?;
        let items = match prop(o, "items")? {
            IpcValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        // legacy parity: the batch path never redistributed table grids
        Ok(items
            .iter()
            .map(|item| {
                op("setTransform")
                    .set("target", target(slide, Some(field(item, "sourceId"))))
                    .set("box", item_box(scale, item))
                    .set("rotDeg", p(item, "rotationDeg"))
                    .build()
            })
            .collect())
    })
}

pub fn edit_connector_endpoints(app: &App, cx: &CallContext, args: Args) -> Reply {
    rebuild_shim(app, cx, &args, |app, s, o| {
        let scale = scale_of(app, s, prop(o, "fitWidthPx")?)?;
        let slide = prop(o, "slideIndex")?;
        let to_emu = |px: &IpcValue| num(js_round((number(px) / scale) * EMU_PER_PX_96));
        Ok(vec![
            op("setConnectorEndpoints")
                .set("target", target(slide, Some(field(o, "sourceId"))))
                .set(
                    "p1",
                    obj([
                        ("x", to_emu(field(o, "x1Px"))),
                        ("y", to_emu(field(o, "y1Px"))),
                    ]),
                )
                .set(
                    "p2",
                    obj([
                        ("x", to_emu(field(o, "x2Px"))),
                        ("y", to_emu(field(o, "y2Px"))),
                    ]),
                )
                .set("start", p(o, "start"))
                .set("end", p(o, "end"))
                .build(),
        ])
    })
}

simple_rebuild_shim!(reorder_element, el "reorderElement"; ["dir": "dir"]);
simple_rebuild_shim!(change_shape, el "setShapeGeometry", with_group; ["prst": "prst"]);
simple_rebuild_shim!(set_text_anchor, el "setTextAnchor"; ["anchor": "anchor"]);
simple_rebuild_shim!(set_effects, el "setEffects"; ["effects": "effects"]);
simple_rebuild_shim!(set_element_hidden, el "setElementHidden"; ["hidden": "hidden"]);
simple_rebuild_shim!(set_element_name, el "renameElement"; ["name": "name"]);
simple_rebuild_shim!(edit_table_cell, el "setTableCell"; ["row": "row", "col": "col", "paragraphs": "paragraphs"]);
simple_rebuild_shim!(set_table_cell_anchor, el "setTableCellAnchor"; ["row": "row", "col": "col", "anchor": "anchor"]);
simple_rebuild_shim!(set_hidden, slide "setHidden"; ["hidden": "hidden"]);

/// A table op answering `{ slide, sourceId: records[0].after.elementId }`
fn table_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(&IpcValue, &IpcValue) -> IpcValue,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        let o = build(op_value, slide);
        let owner = render_owner(cx)?;
        let Some(r) = app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
        else {
            return null();
        };
        Ok(match app.rebuild_slide(s, &owner, slide)? {
            Some(rebuilt) => obj([
                ("slide", rebuilt),
                (
                    "sourceId",
                    r.records
                        .as_ref()
                        .and_then(|r| r.first())
                        .map_or(IpcValue::Undefined, |rec| p(&rec.after, "elementId")),
                ),
            ]),
            None => IpcValue::Null,
        })
    })
}

pub fn table_merge(app: &App, cx: &CallContext, args: Args) -> Reply {
    table_shim(app, cx, &args, |o, slide| {
        op("tableMerge")
            .set("target", target(slide, Some(field(o, "sourceId"))))
            .set("kind", p(o, "kind"))
            .set("row", p(o, "row"))
            .set("col", p(o, "col"))
            .build()
    })
}

pub fn table_structure(app: &App, cx: &CallContext, args: Args) -> Reply {
    table_shim(app, cx, &args, |o, slide| {
        op("tableStructure")
            .set("target", target(slide, Some(field(o, "sourceId"))))
            .set("kind", p(o, "kind"))
            .set("index", p(o, "index"))
            .set_if(truthy(field(o, "before")), "before", || {
                IpcValue::Bool(true)
            })
            .build()
    })
}

fn table_dim_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    op_name: &str,
    index_key: &str,
    px_key: &str,
    emu_key: &str,
) -> Reply {
    rebuild_shim(app, cx, args, |app, s, o| {
        let scale = scale_of(app, s, prop(o, "fitWidthPx")?)?;
        let slide = prop(o, "slideIndex")?;
        Ok(vec![
            op(op_name)
                .set("target", target(slide, Some(field(o, "sourceId"))))
                .set(index_key, p(o, index_key))
                .set(
                    emu_key,
                    num((number(field(o, px_key)) / scale) * EMU_PER_PX_96),
                )
                .build(),
        ])
    })
}

pub fn set_table_row_height(app: &App, cx: &CallContext, args: Args) -> Reply {
    table_dim_shim(app, cx, &args, "setTableRowHeight", "row", "hPx", "hEmu")
}

pub fn set_table_col_width(app: &App, cx: &CallContext, args: Args) -> Reply {
    table_dim_shim(app, cx, &args, "setTableColWidth", "col", "wPx", "wEmu")
}

/// An insert answering `{ slide, sourceId }` of the created element
fn insert_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(f64, &IpcValue, &IpcValue) -> IpcValue,
) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let slide = prop(op_value, "slideIndex")?;
        if slide_index(slide, before_paths(app, s)?.len()).is_none() {
            return null();
        }
        let scale = scale_of(app, s, field(op_value, "fitWidthPx"))?;
        let o = build(scale, op_value, slide);
        let owner = render_owner(cx)?;
        let Some(r) = app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
        else {
            return null();
        };
        s.fit_width_px = number(field(op_value, "fitWidthPx"));
        inserted(app, s, &owner, slide, &r)
    })
}

pub fn add_table(app: &App, cx: &CallContext, args: Args) -> Reply {
    insert_shim(app, cx, &args, |scale, o, slide| {
        let to_emu = |px: &IpcValue| js_round((number(px) / scale) * EMU_PER_PX_96);
        let row_h = as_num(field(o, "rowHeightEmu"))
            .filter(|h| *h > 0.0)
            .map(js_round);
        let rows = number(field(o, "rows"));
        op("addTable")
            .set("target", target(slide, None))
            .set("rows", p(o, "rows"))
            .set("cols", p(o, "cols"))
            .set(
                "offset",
                obj([
                    ("x", num(to_emu(field(o, "xPx")))),
                    ("y", num(to_emu(field(o, "yPx")))),
                    ("cx", num(to_emu(field(o, "wPx")))),
                    (
                        "cy",
                        num(row_h.map_or_else(|| to_emu(field(o, "hPx")), |h| h * rows)),
                    ),
                ]),
            )
            .set_if(row_h.is_some(), "rowHeightsEmu", || {
                IpcValue::Array(
                    (0..rows.max(0.0) as usize)
                        .map(|_| num(row_h.unwrap_or(0.0)))
                        .collect(),
                )
            })
            .build()
    })
}

pub fn add_chart(app: &App, cx: &CallContext, args: Args) -> Reply {
    insert_shim(app, cx, &args, |scale, o, slide| {
        let bar_h = as_str(field(o, "kind")) == Some("barH");
        op("addChart")
            .set("target", target(slide, None))
            .set("kind", if bar_h { string("bar") } else { p(o, "kind") })
            .set_if(bar_h, "barDir", || string("bar"))
            .set_if(truthy(field(o, "title")), "title", || p(o, "title"))
            .set("categories", p(o, "categories"))
            .set("series", p(o, "series"))
            .set("offset", item_box(scale, o))
            .build()
    })
}

pub fn add_smartart(app: &App, cx: &CallContext, args: Args) -> Reply {
    insert_shim(app, cx, &args, |scale, o, slide| {
        op("addSmartArt")
            .set("target", target(slide, None))
            .set("layout", p(o, "layout"))
            .set("items", p(o, "items"))
            .set("offset", item_box(scale, o))
            .build()
    })
}

// ---- slides ----

fn slide_update_with_index(
    app: &App,
    cx: &CallContext,
    op_value: &IpcValue,
    build: impl FnOnce(&[String], &IpcValue) -> Result<Option<(Vec<IpcValue>, f64)>, IpcError>,
) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let Some((ops, index)) = build(&before, op_value)? else {
            return null();
        };
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(ops), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.fit_width_px = number(field(op_value, "fitWidthPx"));
        s.core.mark_meta_dirty();
        let update = app.build_slide_update(s, &owner, &before, &[])?;
        Ok(Obj::from_value(update).set("index", num(index)).build())
    })
}

pub fn add_slide(app: &App, cx: &CallContext, args: Args) -> Reply {
    slide_update_with_index(app, cx, args.get(0), |_, o| {
        let source = prop(o, "sourceIndex")?;
        let step = op("duplicateSlide")
            .set("target", target(source, None))
            .set_if(truthy(field(o, "clearText")), "clearText", || {
                IpcValue::Bool(true)
            })
            .build();
        Ok(Some((vec![step], number(source) + 1.0)))
    })
}

pub fn add_blank_slide(app: &App, cx: &CallContext, args: Args) -> Reply {
    slide_update_with_index(app, cx, args.get(0), |_, o| {
        let source = prop(o, "sourceIndex")?;
        let mut ops = vec![
            op("addBlankSlide")
                .set("target", target(source, None))
                .build(),
        ];
        // ops are validated against the pre-transaction deck, so move the existing
        // source slide down past the new one rather than targeting the new index
        let before_flag = truthy(field(o, "before"));
        if before_flag {
            ops.push(
                op("moveSlide")
                    .set("target", target(source, None))
                    .set("to", num(number(source) + 1.0))
                    .build(),
            );
        }
        let index = if before_flag {
            number(source)
        } else {
            number(source) + 1.0
        };
        Ok(Some((ops, index)))
    })
}

pub fn delete_slide(app: &App, cx: &CallContext, args: Args) -> Reply {
    let index = args.get(0).clone();
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let o = op("deleteSlide")
            .set("target", target(&index, None))
            .build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.core.mark_meta_dirty();
        app.build_slide_update(s, &owner, &before, &[])
    })
}

fn numbers(value: &IpcValue) -> Vec<f64> {
    match value {
        IpcValue::Array(items) => items.iter().map(number).collect(),
        _ => Vec::new(),
    }
}

/// `[...new Set(xs)].sort((a, b) => b - a)`
fn unique_desc(xs: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for x in xs {
        if !out.iter().any(|y| y == x || (x.is_nan() && y.is_nan())) {
            out.push(*x);
        }
    }
    out.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    out
}

pub fn delete_slides(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let indexes = unique_desc(&numbers(prop(op_value, "slideIndexes")?));
        if indexes.is_empty() || indexes.len() >= before.len() {
            return null();
        }
        let ops = indexes
            .iter()
            .map(|i| {
                op("deleteSlide")
                    .set("target", target(&num(*i), None))
                    .build()
            })
            .collect();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(ops), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.core.mark_meta_dirty();
        app.build_slide_update(s, &owner, &before, &[])
    })
}

/// `planSlideDuplicates(selected)`: the last slide is duplicated first so no
/// step targets an index that does not exist in the pre-transaction deck
fn plan_slide_duplicates(selected: &[f64]) -> Vec<IpcValue> {
    let mut block = unique_desc(selected);
    block.reverse();
    let Some(last) = block.last().copied() else {
        return Vec::new();
    };
    let dup = |i: f64| {
        op("duplicateSlide")
            .set("target", target(&num(i), None))
            .build()
    };
    let mut steps = vec![dup(last)];
    for (j, i) in block[..block.len() - 1].iter().enumerate() {
        steps.push(dup(*i));
        steps.push(
            op("moveSlide")
                .set("target", target(&num(*i + 1.0), None))
                .set("to", num(last + 1.0 + j as f64))
                .build(),
        );
    }
    steps
}

pub fn duplicate_slides(app: &App, cx: &CallContext, args: Args) -> Reply {
    slide_update_with_index(app, cx, args.get(0), |_, o| {
        let indexes = numbers(prop(o, "slideIndexes")?);
        let steps = plan_slide_duplicates(&indexes);
        if steps.is_empty() {
            return Ok(None);
        }
        let max = indexes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Ok(Some((steps, max + 1.0)))
    })
}

pub fn set_slides_hidden(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let indexes = match prop(op_value, "slideIndexes")? {
            IpcValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        if indexes.is_empty() {
            return null();
        }
        let before = before_paths(app, s)?;
        let ops = indexes
            .iter()
            .map(|i| {
                op("setHidden")
                    .set("target", target(i, None))
                    .set("hidden", p(op_value, "hidden"))
                    .build()
            })
            .collect();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(ops), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        app.build_slide_update(s, &owner, &before, &numbers(&IpcValue::Array(indexes)))
    })
}

pub fn set_slide_size(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let o = op("setSlideSize")
            .set("cx", prop(op_value, "cx")?.clone())
            .set("cy", p(op_value, "cy"))
            .build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.core.mark_meta_dirty();
        app.render_all(s, &owner)
    })
}

pub fn get_slide_size(app: &App, cx: &CallContext, _args: Args) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        Ok(app.size_value(app.engine.size(s.deck()).map_err(|e| thrown(e.0))?))
    })
}

pub fn find_replace(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let o = op("findReplace")
            .set("find", prop(op_value, "find")?.clone())
            .set("replace", p(op_value, "replace"))
            .set("matchCase", p(op_value, "matchCase"))
            .set("firstOnly", p(op_value, "firstOnly"))
            .set("slideIndex", p(op_value, "slideIndex"))
            .set("elementId", p(op_value, "elementId"))
            .build();
        let owner = render_owner(cx)?;
        let Some(r) = app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
        else {
            return Ok(obj([("count", num(0.0)), ("update", IpcValue::Null)]));
        };
        let after = r
            .records
            .as_ref()
            .and_then(|r| r.first())
            .map_or(IpcValue::Undefined, |r| r.after.clone());
        let changed = numbers(field(&after, "changedSlides"));
        let update = app.build_slide_update(s, &owner, &before, &changed)?;
        Ok(obj([("count", p(&after, "count")), ("update", update)]))
    })
}

pub fn apply_header_footer(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let nullish_to_null = |v: &IpcValue| {
            if is_nullish(v) {
                IpcValue::Null
            } else {
                v.clone()
            }
        };
        let settings = Obj::new()
            .set("footer", nullish_to_null(prop(op_value, "footer")?))
            .set(
                "slideNum",
                IpcValue::Bool(truthy(field(op_value, "slideNum"))),
            )
            .set("date", nullish_to_null(field(op_value, "date")))
            .set_if(truthy(field(op_value, "dateAuto")), "dateAuto", || {
                IpcValue::Bool(true)
            })
            .build();
        let o = op("applyHeaderFooter").set("settings", settings).build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.fit_width_px = number(field(op_value, "fitWidthPx"));
        app.render_all(s, &owner)
    })
}

fn bool_txn_shim(
    app: &App,
    cx: &CallContext,
    args: &Args,
    mark_meta_dirty: bool,
    build: impl FnOnce(&App, &SlideSession, &IpcValue) -> Result<Vec<IpcValue>, IpcError>,
) -> Reply {
    let op_value = args.get(0);
    app.with_session_or(cx.sender.view, IpcValue::Bool(false), |app, s| {
        let ops = build(app, s, op_value)?;
        if ops.is_empty() {
            return Ok(IpcValue::Bool(false));
        }
        let applied = app
            .session_txn(
                s,
                &render_owner(cx)?,
                TxnRequest::atomic(ops),
                OpSource::Edit,
            )?
            .is_some();
        if applied && mark_meta_dirty {
            s.core.mark_meta_dirty();
        }
        Ok(IpcValue::Bool(applied))
    })
}

pub fn set_transition(app: &App, cx: &CallContext, args: Args) -> Reply {
    bool_txn_shim(app, cx, &args, false, |app, s, o| {
        let len = before_paths(app, s)?.len();
        let slide = prop(o, "slideIndex")?;
        let indexes: Vec<f64> = if as_num(slide) == Some(-1.0) {
            (0..len).map(|i| i as f64).collect()
        } else if slide_index(slide, len).is_some() {
            vec![number(slide)]
        } else {
            Vec::new()
        };
        Ok(indexes
            .iter()
            .map(|i| {
                op("setTransition")
                    .set("target", target(&num(*i), None))
                    .set("kind", p(o, "kind"))
                    .build()
            })
            .collect())
    })
}

pub fn set_advance_times(app: &App, cx: &CallContext, args: Args) -> Reply {
    bool_txn_shim(app, cx, &args, false, |app, s, o| {
        let len = before_paths(app, s)?.len();
        let times = match prop(o, "times")? {
            IpcValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        Ok(times
            .iter()
            .filter(|t| slide_index(field(t, "slideIndex"), len).is_some())
            .map(|t| {
                op("setAdvanceTime")
                    .set("target", target(field(t, "slideIndex"), None))
                    .set("ms", p(t, "ms"))
                    .build()
            })
            .collect())
    })
}

pub fn set_animations(app: &App, cx: &CallContext, args: Args) -> Reply {
    bool_txn_shim(app, cx, &args, false, |_, _, o| {
        let slide = prop(o, "slideIndex")?;
        Ok(vec![
            op("setAnimations")
                .set("target", target(slide, None))
                .set("items", p(o, "items"))
                .build(),
        ])
    })
}

pub fn set_notes(app: &App, cx: &CallContext, args: Args) -> Reply {
    bool_txn_shim(app, cx, &args, true, |_, _, o| {
        let slide = prop(o, "slideIndex")?;
        Ok(vec![
            op("setNotes")
                .set("target", target(slide, None))
                .set("text", p(o, "text"))
                .build(),
        ])
    })
}

// ---- sections ----

pub fn get_sections(app: &App, cx: &CallContext, _args: Args) -> Reply {
    let state = app.state.borrow();
    Ok(match state.session(cx.sender.view) {
        Some(s) => app.engine.sections(s.deck()).map_err(|e| thrown(e.0))?,
        None => IpcValue::Array(Vec::new()),
    })
}

/// `sectionShim(e, op)`: single op, metaDirty, the op's `after` echoed back
fn section_shim(
    app: &App,
    s: &mut SlideSession,
    owner: &RenderOwner,
    o: IpcValue,
) -> Result<Option<IpcValue>, IpcError> {
    let Some(r) = app.session_txn(s, owner, TxnRequest::atomic(vec![o]), OpSource::Edit)? else {
        return Ok(None);
    };
    s.core.mark_meta_dirty();
    Ok(Some(
        r.records
            .and_then(|r| r.into_iter().next())
            .map_or(IpcValue::Undefined, |rec| rec.after),
    ))
}

pub fn set_sections(app: &App, cx: &CallContext, args: Args) -> Reply {
    let sections = args.get(0).clone();
    app.with_session(cx.sender.view, |app, s| {
        let o = op("setSections").set("sections", sections).build();
        // a falsy `after` (the op answers nothing) is a failure to the TypeScript
        match section_shim(app, s, &render_owner(cx)?, o)?.filter(truthy) {
            Some(_) => app.engine.sections(s.deck()).map_err(|e| thrown(e.0)),
            None => null(),
        }
    })
}

fn section_echo(app: &App, cx: &CallContext, o: IpcValue) -> Reply {
    app.with_session(cx.sender.view, |app, s| {
        Ok(section_shim(app, s, &render_owner(cx)?, o)?
            .filter(|v| !matches!(v, IpcValue::Undefined))
            .unwrap_or(IpcValue::Null))
    })
}

macro_rules! section_echo_shim {
    ($fn_name:ident, $op_name:literal, $req:literal $(, $extra:literal)*) => {
        pub fn $fn_name(app: &App, cx: &CallContext, args: Args) -> Reply {
            let o = args.get(0);
            // the TypeScript reads the op's fields before the session lookup
            let req = prop(o, $req)?.clone();
            let built = op($op_name).set($req, req);
            $(let built = built.set($extra, p(o, $extra));)*
            section_echo(app, cx, built.build())
        }
    };
}

section_echo_shim!(add_section, "addSection", "atSlideIndex", "name");
section_echo_shim!(rename_section, "renameSection", "id", "name");
section_echo_shim!(remove_section, "removeSection", "id");

pub fn move_slide(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let o = op("moveSlide")
            .set("target", target(prop(op_value, "fromIndex")?, None))
            .set("to", p(op_value, "toIndex"))
            .build();
        let owner = render_owner(cx)?;
        if app
            .session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)?
            .is_none()
        {
            return null();
        }
        s.core.mark_meta_dirty();
        let update = app.build_slide_update(s, &owner, &before, &[])?;
        let sections = app.engine.sections(s.deck()).map_err(|e| thrown(e.0))?;
        Ok(Obj::from_value(update).set("sections", sections).build())
    })
}

pub fn move_section(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let before = before_paths(app, s)?;
        let o = op("moveSection")
            .set("id", prop(op_value, "id")?.clone())
            .set("dir", p(op_value, "dir"))
            .build();
        let owner = render_owner(cx)?;
        let Some(sections) = section_shim(app, s, &owner, o)?.filter(truthy) else {
            return null();
        };
        let update = app.build_slide_update(s, &owner, &before, &[])?;
        Ok(Obj::from_value(update).set("sections", sections).build())
    })
}
