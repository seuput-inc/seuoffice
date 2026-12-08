use jscompat::JsNum;
use pptx_engine::deck::{
    ElementFill, FillOpts, edit_group_child_stroke, set_element_fill, set_element_fill_on_slide,
    stroke_patch_to_model,
};
use pptx_engine::generate::{GradientFillPatch, StrokeGradient, StrokePatch};
use pptx_engine::types::{
    ArrowEnd, ArrowEndSize, Fill, GradientPath, GradientStop, ImageMode, Insets, LineCap,
    LineCompound, LineJoin, SlideElement, Stroke,
};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, SlideTarget, bool_field, check_hex, element_type_name, ensure_op, field,
    field_clone, finite_num, ipc_obj, map_str, nonempty_str, num_v, obj, op_name, opt_field,
    push_opt, record, resolve_element, resolve_element_id, resolve_group_child, str_field,
    str_owned, text,
};

fn color(value: Option<&IpcValue>, name: &str, field_name: &str) -> Result<String, String> {
    check_hex(value, name, field_name, None)
}

fn stops(value: Option<&IpcValue>, name: &str) -> Result<Vec<GradientStop>, String> {
    let Some(IpcValue::Array(stops)) =
        value.filter(|v| matches!(v, IpcValue::Array(a) if a.len() >= 2))
    else {
        return Err(format!(
            "op \"{name}\": a gradient needs \"stops\": at least two {{pos, color}}."
        ));
    };
    stops
        .iter()
        .map(|stop| {
            let pos = finite_num(field(stop, "pos"), name, "stops[].pos")?;
            ensure_op!(
                (0.0..=1.0).contains(&pos),
                "op \"{name}\": \"stops[].pos\" must be a fraction 0..1."
            );
            Ok(GradientStop {
                pos: JsNum(pos),
                color: color(field(stop, "color"), name, "stops[].color")?,
            })
        })
        .collect()
}

fn fill_patch(op: &IpcValue) -> Result<ElementFill, String> {
    match field(op, "fill") {
        Some(value @ IpcValue::String(s)) => {
            if s != "none" {
                color(Some(value), "setFill", "fill")?;
            }
            Ok(ElementFill::Color(s.clone()))
        }
        Some(value @ IpcValue::Object(_)) => {
            let angle = opt_field(value, "angle")
                .map(|v| finite_num(Some(v), "setFill", "angle").map(JsNum))
                .transpose()?;
            let path = str_field(value, "path").and_then(|s| {
                map_str!(s, "circle" => GradientPath::Circle, "rect" => GradientPath::Rect, "shape" => GradientPath::Shape)
            });
            let fill_to = opt_field(value, "fillTo")
                .map(|v| {
                    Ok::<_, String>(Insets {
                        l: JsNum(finite_num(field(v, "l"), "setFill", "fillTo.l")?),
                        t: JsNum(finite_num(field(v, "t"), "setFill", "fillTo.t")?),
                        r: JsNum(finite_num(field(v, "r"), "setFill", "fillTo.r")?),
                        b: JsNum(finite_num(field(v, "b"), "setFill", "fillTo.b")?),
                    })
                })
                .transpose()?;
            Ok(ElementFill::Gradient(GradientFillPatch {
                stops: stops(field(value, "stops"), "setFill")?,
                angle,
                radial: bool_field(value, "radial"),
                path,
                fill_to,
            }))
        }
        _ => Err("op \"setFill\" needs \"fill\": \"none\", a \"#RRGGBB\" color, or a gradient patch object.".into()),
    }
}

fn stroke_patch(op: &IpcValue) -> Result<Option<StrokePatch>, String> {
    let err =
        "op \"setStroke\" needs \"stroke\": a stroke patch object, or null to remove the outline.";
    let value = field(op, "stroke").ok_or_else(|| err.to_owned())?;
    if matches!(value, IpcValue::Null) {
        return Ok(None);
    }
    ensure_op!(matches!(value, IpcValue::Object(_)), "{err}");
    let width = finite_num(field(value, "widthEmu"), "setStroke", "stroke.widthEmu")?;
    ensure_op!(
        width > 0.0,
        "op \"setStroke\": \"stroke.widthEmu\" must be > 0 (12700 EMU = 1pt)."
    );
    let gradient = opt_field(value, "gradient")
        .map(|g| {
            Ok::<_, String>(StrokeGradient {
                stops: stops(field(g, "stops"), "setStroke")?,
                angle: JsNum(finite_num(
                    field(g, "angle"),
                    "setStroke",
                    "gradient.angle",
                )?),
            })
        })
        .transpose()?;
    Ok(Some(StrokePatch {
        color: color(field(value, "color"), "setStroke", "stroke.color")?,
        width_emu: JsNum(width),
        dash: str_owned(value, "dash"),
        cap: str_owned(value, "cap"),
        compound: str_owned(value, "compound"),
        join: str_owned(value, "join"),
        gradient,
    }))
}

fn insets(v: Insets) -> IpcValue {
    ipc_obj! { "l" => num_v(v.l.0), "t" => num_v(v.t.0), "r" => num_v(v.r.0), "b" => num_v(v.b.0) }
}

fn fill_value(fill: &Fill) -> IpcValue {
    let mut f = Vec::new();
    match fill {
        Fill::None => f.push(("type", text("none"))),
        Fill::Solid { color } => f.extend([("type", text("solid")), ("color", text(color))]),
        Fill::Gradient(g) => {
            f.extend([
                ("type", text("gradient")),
                (
                    "stops",
                    IpcValue::Array(
                        g.stops
                            .iter()
                            .map(
                                |s| ipc_obj! { "pos" => num_v(s.pos.0), "color" => text(&s.color) },
                            )
                            .collect(),
                    ),
                ),
            ]);
            push_opt!(f,
                "angle" => g.angle.map(|v| num_v(v.0)),
                "scaled" => g.scaled.map(IpcValue::Bool),
                "path" => g.path.map(|v| text(match v { GradientPath::Circle => "circle", GradientPath::Rect => "rect", GradientPath::Shape => "shape" })),
                "fillTo" => g.fill_to.map(insets),
                "tileRect" => g.tile_rect.map(insets),
            );
        }
        Fill::Image(i) => {
            f.extend([("type", text("image")), ("mediaRef", text(&i.media_ref))]);
            push_opt!(f,
                "mode" => i.mode.map(|v| text(match v { ImageMode::Stretch => "stretch", ImageMode::Tile => "tile" })),
                "alpha" => i.alpha.map(|v| num_v(v.0)),
                "fillRect" => i.fill_rect.map(insets),
                "duotone" => i.duotone.as_ref().map(|(a, b)| IpcValue::Array(vec![text(a), text(b)])),
                "clrChange" => i.clr_change.as_ref().map(|v| ipc_obj! { "from" => text(&v.from), "to" => text(&v.to) }),
                "lum" => i.lum.map(|v| ipc_obj! { "bright" => num_v(v.bright.0), "contrast" => num_v(v.contrast.0) }),
                "biLevel" => i.bi_level.map(|v| num_v(v.0)),
                "tile" => i.tile.as_ref().map(|v| ipc_obj! { "tx" => num_v(v.tx.0), "ty" => num_v(v.ty.0), "sx" => num_v(v.sx.0), "sy" => num_v(v.sy.0), "algn" => text(&v.algn) }),
            );
        }
        Fill::Pattern(p) => f.extend([
            ("type", text("pattern")),
            ("fg", text(&p.fg)),
            ("bg", text(&p.bg)),
            ("preset", text(&p.preset)),
        ]),
    }
    obj(f)
}

fn end_value(v: &ArrowEnd) -> IpcValue {
    let mut f = vec![("type", text(&v.r#type))];
    let size = |s| {
        text(match s {
            ArrowEndSize::Sm => "sm",
            ArrowEndSize::Med => "med",
            ArrowEndSize::Lg => "lg",
        })
    };
    push_opt!(f, "w" => v.w.map(size), "len" => v.len.map(size));
    obj(f)
}

fn stroke_value(v: &Stroke) -> IpcValue {
    let mut f = vec![("fill", fill_value(&v.fill)), ("width", num_v(v.width.0))];
    push_opt!(f,
        "dash" => v.dash.as_deref().map(text),
        "cap" => v.cap.map(|c| text(match c { LineCap::Flat => "flat", LineCap::Round => "round", LineCap::Square => "square" })),
        "join" => v.join.map(|j| text(match j { LineJoin::Round => "round", LineJoin::Bevel => "bevel", LineJoin::Miter => "miter" })),
        "compound" => v.compound.map(|c| text(match c { LineCompound::Sng => "sng", LineCompound::Dbl => "dbl", LineCompound::ThickThin => "thickThin", LineCompound::ThinThick => "thinThick", LineCompound::Tri => "tri" })),
        "headEnd" => v.head_end.as_ref().map(end_value),
        "tailEnd" => v.tail_end.as_ref().map(end_value),
    );
    obj(f)
}

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    match op_name(op) {
        "deleteElement" => {
            resolve_element(ctx, op, true)?;
        }
        name @ ("setFill" | "setStroke") => {
            if name == "setFill" {
                fill_patch(op)?;
            } else {
                stroke_patch(op)?;
            }
            if nonempty_str(op, "group").is_some() {
                resolve_group_child(ctx, op)?;
            } else {
                let (target, index) = resolve_element(ctx, op, true)?;
                let el = ctx.element(&target, index);
                ensure_op!(
                    matches!(el, SlideElement::Text(_))
                        || (name == "setStroke" && matches!(el, SlideElement::Picture(_))),
                    "op \"{name}\": element does not support this edit."
                );
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    matches!(op_name(op), "deleteElement" | "setFill" | "setStroke")
        .then(|| validate_inner(op, ctx))
}

fn apply_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<TxnRecord, String> {
    let name = op_name(op);
    let mut result = record(op);
    if name == "deleteElement" {
        let (target, index, id) = resolve_element_id(ctx, op, true)?;
        let ty = ctx
            .element(&target, index)
            .element_type()
            .map(|ty| text(element_type_name(Some(ty))))
            .unwrap_or(IpcValue::Undefined);
        result.before = ipc_obj! { "type" => ty };
        match target {
            SlideTarget::Slide(index) => ensure_op!(
                pptx_engine::insert::delete_element(ctx.opened, index, &id)?,
                "op \"deleteElement\": element \"{id}\" could not be removed."
            ),
            SlideTarget::Part(_) => {
                let slide = ctx.slide_mut(&target);
                let removed = slide
                    .elements
                    .as_mut()
                    .expect("resolved element")
                    .remove(index);
                let xml = pptx_engine::with_element!(&removed, e => e.anchor.as_ref().map(|a| a.original_xml.clone())).unwrap_or_default();
                slide.structure_dirty.set(true);
                let ids: Vec<_> = pptx_engine::animation::c_nv_pr_ids_in_xml(&xml)
                    .into_iter()
                    .map(|n| n.0)
                    .collect();
                pptx_engine::animation::prune_timing_for_spids(slide, &ids)?;
                let path = slide.path.as_deref().unwrap_or_default().to_owned();
                let current = pptx_engine::deck::try_patch_slide_xml(slide)?;
                pptx_engine::resource_cleanup::cleanup_superseded_part_resources(
                    ctx.opened, &path, &xml, &current,
                )?;
            }
        }
        return Ok(result);
    }
    if nonempty_str(op, "group").is_some() {
        let (target, group, child) = resolve_group_child(ctx, op)?;
        if name == "setStroke" {
            ensure_op!(
                edit_group_child_stroke(
                    ctx.slide_mut(&target),
                    &group,
                    &child,
                    stroke_patch(op)?.as_ref()
                )?,
                "op \"setStroke\": no child \"{child}\" in group \"{group}\", or it does not support strokes."
            );
            result.after = field_clone(op, "stroke");
        } else {
            let patch = fill_patch(op)?;
            ensure_op!(
                set_element_fill(
                    ctx.opened,
                    target.index(),
                    &child,
                    &patch,
                    &FillOpts {
                        group_id: Some(group)
                    }
                )?,
                "op \"setFill\": no supported child \"{child}\"."
            );
            result.after = field_clone(op, "fill");
        }
        return Ok(result);
    }
    let (target, index, id) = resolve_element_id(ctx, op, true)?;
    if name == "setFill" {
        if let SlideElement::Text(el) = ctx.element(&target, index) {
            result.before = el
                .fill
                .as_ref()
                .map(fill_value)
                .unwrap_or(IpcValue::Undefined);
        }
        let patch = fill_patch(op)?;
        match target {
            SlideTarget::Slide(i) => ensure_op!(
                set_element_fill(ctx.opened, i, &id, &patch, &FillOpts::default())?,
                "op \"setFill\": element \"{id}\" does not support fill."
            ),
            SlideTarget::Part(_) => {
                let slide = ctx.slide_mut(&target);
                let path = slide.path.as_deref().unwrap_or_default().to_owned();
                let (before, after) =
                    set_element_fill_on_slide(slide, &id, &patch, &FillOpts::default())?
                        .ok_or_else(|| {
                            format!("op \"setFill\": element \"{id}\" does not support fill.")
                        })?;
                pptx_engine::resource_cleanup::cleanup_superseded_part_resources(
                    ctx.opened, &path, &before, &after,
                )?;
            }
        }
        result.after = field_clone(op, "fill");
    } else {
        let patch = stroke_patch(op)?;
        let (stroke, dirty) = match ctx.element_mut(&target, index) {
            SlideElement::Text(el) => (&mut el.stroke, &mut el.dirty_stroke),
            SlideElement::Picture(el) => (&mut el.stroke, &mut el.dirty_stroke),
            _ => {
                return Err(format!(
                    "op \"setStroke\": element \"{id}\" does not support strokes."
                ));
            }
        };
        result.before = stroke
            .as_ref()
            .map(stroke_value)
            .unwrap_or(IpcValue::Undefined);
        stroke.assign(patch.as_ref().map(stroke_patch_to_model));
        dirty.set(true);
        result.after = field_clone(op, "stroke");
    }
    Ok(result)
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    matches!(op_name(op), "deleteElement" | "setFill" | "setStroke").then(|| apply_inner(op, ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pptx_engine::types::GradientFill;

    #[test]
    fn before_fill_retains_nonfinite_numbers() {
        let fill = Fill::Gradient(GradientFill {
            stops: vec![GradientStop {
                pos: JsNum(f64::NAN),
                color: "#000000".into(),
            }],
            angle: Some(JsNum(f64::INFINITY)),
            scaled: None,
            path: None,
            fill_to: None,
            tile_rect: None,
        });
        let value = fill_value(&fill);
        assert!(matches!(field(&value, "angle"), Some(IpcValue::Number(n)) if n.is_infinite()));
        let Some(IpcValue::Array(stops)) = field(&value, "stops") else {
            panic!("gradient stops");
        };
        assert!(matches!(field(&stops[0], "pos"), Some(IpcValue::Number(n)) if n.is_nan()));
    }
}
