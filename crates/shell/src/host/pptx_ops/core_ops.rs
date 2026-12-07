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
    OpContext, SlideTarget, bool_field, element_type_name, ensure_op, field, field_clone,
    finite_num, ipc_obj, is_hex_digits, nonempty_str, obj, op_name, present, record,
    resolve_element, resolve_element_id, resolve_group_child, slide_elements, str_field, string,
    text,
};

fn color(value: Option<&IpcValue>, name: &str, field_name: &str) -> Result<String, String> {
    let err = || {
        format!(
            "op \"{name}\": \"{field_name}\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\")."
        )
    };
    let value = value.and_then(string).ok_or_else(err)?;
    is_hex_digits(value.trim(), true)
        .then(|| value.to_owned())
        .ok_or_else(err)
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
            let angle = field(value, "angle")
                .filter(|v| present(Some(v)))
                .map(|v| finite_num(Some(v), "setFill", "angle").map(JsNum))
                .transpose()?;
            let path = match str_field(value, "path") {
                Some("circle") => Some(GradientPath::Circle),
                Some("rect") => Some(GradientPath::Rect),
                Some("shape") => Some(GradientPath::Shape),
                _ => None,
            };
            let fill_to = field(value, "fillTo")
                .filter(|v| present(Some(v)))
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
    let gradient = field(value, "gradient")
        .filter(|v| present(Some(v)))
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
    let opt = |name| str_field(value, name).map(str::to_owned);
    Ok(Some(StrokePatch {
        color: color(field(value, "color"), "setStroke", "stroke.color")?,
        width_emu: JsNum(width),
        dash: opt("dash"),
        cap: opt("cap"),
        compound: opt("compound"),
        join: opt("join"),
        gradient,
    }))
}

fn insets(v: Insets) -> IpcValue {
    ipc_obj! {
        "l" => IpcValue::Number(v.l.0),
        "t" => IpcValue::Number(v.t.0),
        "r" => IpcValue::Number(v.r.0),
        "b" => IpcValue::Number(v.b.0),
    }
}

fn fill_value(fill: &Fill) -> IpcValue {
    let mut fields = Vec::new();
    match fill {
        Fill::None => fields.push(("type", text("none"))),
        Fill::Solid { color } => fields.extend([("type", text("solid")), ("color", text(color))]),
        Fill::Gradient(g) => {
            fields.push(("type", text("gradient")));
            fields.push((
                "stops",
                IpcValue::Array(
                    g.stops
                        .iter()
                        .map(|s| ipc_obj! { "pos" => IpcValue::Number(s.pos.0), "color" => text(&s.color) })
                        .collect(),
                ),
            ));
            if let Some(v) = g.angle {
                fields.push(("angle", IpcValue::Number(v.0)));
            }
            if let Some(v) = g.scaled {
                fields.push(("scaled", IpcValue::Bool(v)));
            }
            if let Some(v) = g.path {
                fields.push((
                    "path",
                    text(match v {
                        GradientPath::Circle => "circle",
                        GradientPath::Rect => "rect",
                        GradientPath::Shape => "shape",
                    }),
                ));
            }
            if let Some(v) = g.fill_to {
                fields.push(("fillTo", insets(v)));
            }
            if let Some(v) = g.tile_rect {
                fields.push(("tileRect", insets(v)));
            }
        }
        Fill::Image(i) => {
            fields.extend([("type", text("image")), ("mediaRef", text(&i.media_ref))]);
            if let Some(v) = i.mode {
                fields.push((
                    "mode",
                    text(match v {
                        ImageMode::Stretch => "stretch",
                        ImageMode::Tile => "tile",
                    }),
                ));
            }
            if let Some(v) = i.alpha {
                fields.push(("alpha", IpcValue::Number(v.0)));
            }
            if let Some(v) = i.fill_rect {
                fields.push(("fillRect", insets(v)));
            }
            if let Some((a, b)) = &i.duotone {
                fields.push(("duotone", IpcValue::Array(vec![text(a), text(b)])));
            }
            if let Some(v) = &i.clr_change {
                fields.push((
                    "clrChange",
                    ipc_obj! { "from" => text(&v.from), "to" => text(&v.to) },
                ));
            }
            if let Some(v) = i.lum {
                fields.push(("lum", ipc_obj! { "bright" => IpcValue::Number(v.bright.0), "contrast" => IpcValue::Number(v.contrast.0) }));
            }
            if let Some(v) = i.bi_level {
                fields.push(("biLevel", IpcValue::Number(v.0)));
            }
            if let Some(v) = &i.tile {
                fields.push((
                    "tile",
                    ipc_obj! {
                        "tx" => IpcValue::Number(v.tx.0), "ty" => IpcValue::Number(v.ty.0),
                        "sx" => IpcValue::Number(v.sx.0), "sy" => IpcValue::Number(v.sy.0),
                        "algn" => text(&v.algn),
                    },
                ));
            }
        }
        Fill::Pattern(p) => fields.extend([
            ("type", text("pattern")),
            ("fg", text(&p.fg)),
            ("bg", text(&p.bg)),
            ("preset", text(&p.preset)),
        ]),
    }
    obj(fields)
}

fn end_value(v: &ArrowEnd) -> IpcValue {
    let mut fields = vec![("type", text(&v.r#type))];
    let size = |v| {
        text(match v {
            ArrowEndSize::Sm => "sm",
            ArrowEndSize::Med => "med",
            ArrowEndSize::Lg => "lg",
        })
    };
    if let Some(w) = v.w {
        fields.push(("w", size(w)));
    }
    if let Some(len) = v.len {
        fields.push(("len", size(len)));
    }
    obj(fields)
}

fn stroke_value(v: &Stroke) -> IpcValue {
    let mut fields = vec![
        ("fill", fill_value(&v.fill)),
        ("width", IpcValue::Number(v.width.0)),
    ];
    if let Some(dash) = &v.dash {
        fields.push(("dash", text(dash)));
    }
    if let Some(cap) = v.cap {
        fields.push((
            "cap",
            text(match cap {
                LineCap::Flat => "flat",
                LineCap::Round => "round",
                LineCap::Square => "square",
            }),
        ));
    }
    if let Some(join) = v.join {
        fields.push((
            "join",
            text(match join {
                LineJoin::Round => "round",
                LineJoin::Bevel => "bevel",
                LineJoin::Miter => "miter",
            }),
        ));
    }
    if let Some(compound) = v.compound {
        fields.push((
            "compound",
            text(match compound {
                LineCompound::Sng => "sng",
                LineCompound::Dbl => "dbl",
                LineCompound::ThickThin => "thickThin",
                LineCompound::ThinThick => "thinThick",
                LineCompound::Tri => "tri",
            }),
        ));
    }
    if let Some(end) = &v.head_end {
        fields.push(("headEnd", end_value(end)));
    }
    if let Some(end) = &v.tail_end {
        fields.push(("tailEnd", end_value(end)));
    }
    obj(fields)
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
                let el = &slide_elements(ctx.slide(&target))[index];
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
        let ty = slide_elements(ctx.slide(&target))[index]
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
            let patch = stroke_patch(op)?;
            ensure_op!(
                edit_group_child_stroke(ctx.slide_mut(&target), &group, &child, patch.as_ref())?,
                "op \"setStroke\": no child \"{child}\" in group \"{group}\", or it does not support strokes."
            );
            result.after = field_clone(op, "stroke");
        } else {
            let patch = fill_patch(op)?;
            let SlideTarget::Slide(index) = target else {
                unreachable!()
            };
            ensure_op!(
                set_element_fill(
                    ctx.opened,
                    index,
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
        if let SlideElement::Text(el) = &slide_elements(ctx.slide(&target))[index] {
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
                let Some((before, after)) =
                    set_element_fill_on_slide(slide, &id, &patch, &FillOpts::default())?
                else {
                    return Err(format!(
                        "op \"setFill\": element \"{id}\" does not support fill."
                    ));
                };
                pptx_engine::resource_cleanup::cleanup_superseded_part_resources(
                    ctx.opened, &path, &before, &after,
                )?;
            }
        }
        result.after = field_clone(op, "fill");
    } else {
        let patch = stroke_patch(op)?;
        let element = &mut ctx
            .slide_mut(&target)
            .elements
            .as_mut()
            .expect("resolved element")[index];
        let (stroke, dirty) = match element {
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
