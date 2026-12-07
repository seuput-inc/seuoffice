use pptx_engine::deck::{
    ConnectionPatch, EffectsPatch, GlowPatch, ImageFillOpts, ImageFillSource, InsetsPatch,
    ReflectionPatch, ReorderDirection, ShadowPatch, TextBodyPropsPatch, VertPatch,
    edit_group_child_transform, edit_picture_src_rect, find_group_child, group_elements,
    materialize_slide, reorder_element, resize_table, set_element_connection, set_element_effects,
    set_element_hidden, set_element_image_fill, set_element_name, set_element_redaction,
    set_element_text_anchor, set_element_text_body_props, set_group_child_shape_adjust_values,
    set_group_child_shape_custom_geometry, set_group_child_shape_preset_geometry,
    set_picture_opacity, set_shape_adjust_values, set_shape_custom_geometry,
    set_shape_preset_geometry, ungroup_element, update_connectors_for_moved,
};
use pptx_engine::identity::{element_cnvpr_id, matches_element_ref};
use pptx_engine::types::{
    Autofit, ConnectionEnd, ElementType, EmuRect, Insets, Slide, SlideElement,
};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, SlideTarget, array_field, bool_field, decode_media_bytes, element_type_name,
    ensure_op, field, field_clone, has_group, ipc_obj, is_hex_digits, is_true, js_string,
    nonempty_str, nonnull, num_field, op_name, parse_emu_rect, parse_link_value, parse_text_anchor,
    present, record, rect_ipc, resolve_element, resolve_element_id, resolve_group,
    resolve_group_child, resolve_group_child_id, resolve_media_ext, resolve_slide,
    resolve_slide_index, slide_elements, str_field, text,
};

const NAMES: &[&str] = &[
    "setLink",
    "setImageFill",
    "setEffects",
    "setTextBodyProps",
    "setShapeAdjust",
    "setShapeCustomGeometry",
    "groupElements",
    "ungroupElement",
    "flipElements",
    "setConnectorEndpoints",
    "setTransform",
    "setPictureSrcRect",
    "setRedaction",
    "setPictureOpacity",
    "reorderElement",
    "setShapeGeometry",
    "setTextAnchor",
    "setElementHidden",
    "renameElement",
];

fn direction(op: &IpcValue) -> Option<ReorderDirection> {
    match str_field(op, "dir")? {
        "front" => Some(ReorderDirection::Front),
        "back" => Some(ReorderDirection::Back),
        "forward" => Some(ReorderDirection::Forward),
        "backward" => Some(ReorderDirection::Backward),
        _ => None,
    }
}

fn crop(op: &IpcValue) -> Result<Option<Insets>, String> {
    let rect = match field(op, "srcRect") {
        Some(IpcValue::Null) => return Ok(None),
        Some(v @ IpcValue::Object(_)) => v,
        _ => return Err("op \"setPictureSrcRect\" needs \"srcRect\": fractions {l, t, r, b}, or null to remove the crop.".into()),
    };
    let mut values = [0.0; 4];
    for (i, side) in ["l", "t", "r", "b"].iter().enumerate() {
        match field(rect, side) {
            None | Some(IpcValue::Undefined) => {}
            Some(IpcValue::Number(v)) if v.is_finite() => {
                if *v < 0.0 || *v >= 1.0 {
                    return Err(format!(
                        "op \"setPictureSrcRect\": \"srcRect.{side}\" must be a fraction 0..1."
                    ));
                }
                values[i] = *v;
            }
            _ => {
                return Err(format!(
                    "op \"setPictureSrcRect\": \"srcRect.{side}\" must be a finite number."
                ));
            }
        }
    }
    if values[0] + values[2] >= 1.0 || values[1] + values[3] >= 1.0 {
        return Err(
            "op \"setPictureSrcRect\": opposing crops must leave a visible strip (< 1 combined)."
                .into(),
        );
    }
    Ok(Some(Insets {
        l: jscompat::JsNum(values[0]),
        t: jscompat::JsNum(values[1]),
        r: jscompat::JsNum(values[2]),
        b: jscompat::JsNum(values[3]),
    }))
}

fn with_rotation(rect: EmuRect, key: &str, rotation: f64) -> IpcValue {
    let IpcValue::Object(mut fields) = rect_ipc(rect) else {
        unreachable!()
    };
    fields.push((key.into(), IpcValue::Number(rotation)));
    IpcValue::Object(fields)
}

fn point(op: &IpcValue, key: &str) -> Result<(f64, f64), String> {
    let p = field(op, key);
    match (
        p.and_then(|v| num_field(v, "x")),
        p.and_then(|v| num_field(v, "y")),
    ) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
        _ => Err(format!(
            "op \"setConnectorEndpoints\" needs \"{key}\": an EMU point {{x, y}}."
        )),
    }
}

fn connection_end(
    slide: &Slide,
    op: &IpcValue,
    side: &str,
) -> Result<Option<Option<ConnectionEnd>>, String> {
    let value = match field(op, side) {
        None | Some(IpcValue::Undefined) => return Ok(None),
        Some(IpcValue::Null) => return Ok(Some(None)),
        Some(v) => v,
    };
    let id = str_field(value, "targetId").unwrap_or("");
    let mut spid = None;
    for el in slide_elements(slide) {
        if matches_element_ref(el, id)? {
            spid = element_cnvpr_id(el)?
                .and_then(|s| s.strip_prefix("e_").and_then(|s| s.parse::<f64>().ok()));
            break;
        }
    }
    let spid = spid.ok_or_else(|| {
        format!("op \"setConnectorEndpoints\": {side}.targetId \"{id}\" does not resolve on this slide (null detaches explicitly).")
    })?;
    Ok(Some(Some(ConnectionEnd {
        id: jscompat::JsNum(spid),
        idx: jscompat::JsNum(num_field(value, "idx").unwrap_or(f64::NAN)),
    })))
}

fn ids(op: &IpcValue) -> Vec<String> {
    array_field(op, "els").map_or_else(Vec::new, |v| v.iter().map(js_string).collect())
}

fn adjust(op: &IpcValue) -> Result<jscompat::JsObject<f64>, String> {
    let err = || {
        "op \"setShapeAdjust\" needs \"adjust\": a non-empty { gdName: number } map of avLst values.".to_owned()
    };
    let Some(IpcValue::Object(fields)) = field(op, "adjust") else {
        return Err(err());
    };
    if fields.is_empty() {
        return Err(err());
    }
    let mut out = jscompat::JsObject::new();
    for (key, value) in fields {
        let IpcValue::Number(n) = value else {
            return Err(err());
        };
        if !n.is_finite() {
            return Err(err());
        }
        out.set(key.clone(), *n);
    }
    Ok(out)
}

fn custom_path(op: &IpcValue) -> Result<serde_json::Value, String> {
    let invalid = || {
        "op \"setShapeCustomGeometry\" needs \"path\": { w, h, cmds:[{op:\"M\"|\"L\"|\"C\"|\"Q\"|\"Z\", pts:number[]}] } starting with \"M\" (pts: M/L 2, Q 4, C 6, Z 0).".to_owned()
    };
    let p = field(op, "path").ok_or_else(invalid)?;
    let pos = |key| num_field(p, key).filter(|n| n.is_finite() && *n > 0.0);
    let (w, h) = (pos("w").ok_or_else(invalid)?, pos("h").ok_or_else(invalid)?);
    let cmds = array_field(p, "cmds")
        .filter(|c| !c.is_empty())
        .ok_or_else(invalid)?;
    if matches!(cmds.first(), Some(IpcValue::Null)) {
        return Err("TypeError: Cannot read properties of null (reading 'op')".into());
    }
    let mut normalized = Vec::with_capacity(cmds.len());
    for (i, cmd) in cmds.iter().enumerate() {
        let name = str_field(cmd, "op").ok_or_else(invalid)?;
        let count = match name {
            "M" | "L" => 2,
            "C" => 6,
            "Q" => 4,
            "Z" => 0,
            _ => return Err(invalid()),
        };
        if i == 0 && name != "M" {
            return Err(invalid());
        }
        let pts = array_field(cmd, "pts")
            .filter(|pts| pts.len() == count)
            .ok_or_else(invalid)?;
        let mut numbers = Vec::with_capacity(count);
        for pt in pts {
            match pt {
                IpcValue::Number(n) if n.is_finite() => numbers.push(*n),
                _ => return Err(invalid()),
            }
        }
        normalized.push(serde_json::json!({"op": name, "pts": numbers}));
    }
    Ok(serde_json::json!({"w": w, "h": h, "cmds": normalized}))
}

fn effects(op: &IpcValue) -> Result<EffectsPatch, String> {
    let err = "op \"setEffects\" needs \"effects\" with at least one of shadow/glow/reflection/softEdge (null clears).";
    let p = field(op, "effects").ok_or_else(|| err.to_owned())?;
    if ["shadow", "glow", "reflection", "softEdge"]
        .iter()
        .all(|k| !present(field(p, k)))
    {
        return Err(err.into());
    }
    let color = |v: &IpcValue| -> Result<String, String> {
        let c = str_field(v, "color")
            .ok_or_else(|| "op \"setEffects\": \"color\" must be a hex color.".to_owned())?;
        is_hex_digits(c, true)
            .then(|| c.to_owned())
            .ok_or_else(|| "op \"setEffects\": \"color\" must be a hex color.".to_owned())
    };
    let req = |v: &IpcValue, k: &str| {
        num_field(v, k).ok_or_else(|| format!("op \"setEffects\": \"{k}\" must be a number."))
    };
    fn opt_patch<T>(
        p: &IpcValue,
        key: &str,
        parse: impl FnOnce(&IpcValue) -> Result<T, String>,
    ) -> Result<Option<Option<T>>, String> {
        match field(p, key) {
            None | Some(IpcValue::Undefined) => Ok(None),
            Some(IpcValue::Null) => Ok(Some(None)),
            Some(v) => Ok(Some(Some(parse(v)?))),
        }
    }
    Ok(EffectsPatch {
        shadow: opt_patch(p, "shadow", |v| {
            Ok(ShadowPatch {
                color: color(v)?,
                blur_rad: req(v, "blurRad")?,
                dist: req(v, "dist")?,
                dir_deg: req(v, "dirDeg")?,
                inner: bool_field(v, "inner"),
                sx: num_field(v, "sx"),
                sy: num_field(v, "sy"),
                kx_deg: num_field(v, "kxDeg"),
                ky_deg: num_field(v, "kyDeg"),
                algn: str_field(v, "algn").map(str::to_owned),
            })
        })?,
        glow: opt_patch(p, "glow", |v| {
            Ok(GlowPatch {
                color: color(v)?,
                radius: req(v, "radius")?,
            })
        })?,
        reflection: opt_patch(p, "reflection", |v| {
            Ok(ReflectionPatch {
                blur_rad: req(v, "blurRad")?,
                start_a: req(v, "startA")?,
                end_pos: req(v, "endPos")?,
                dist: req(v, "dist")?,
            })
        })?,
        soft_edge: opt_patch(p, "softEdge", |v| match v {
            IpcValue::Number(n) => Ok(*n),
            _ => Err("op \"setEffects\": \"softEdge\" must be a number.".into()),
        })?,
    })
}

fn text_props(op: &IpcValue) -> Result<TextBodyPropsPatch, String> {
    let err =
        "op \"setTextBodyProps\" needs \"props\" with at least one of vert/autofit/insets/wrap.";
    let p = field(op, "props").ok_or_else(|| err.to_owned())?;
    if ["vert", "autofit", "insets", "wrap"]
        .iter()
        .all(|k| !nonnull(field(p, k)))
    {
        return Err(err.into());
    }
    let vert =
        match str_field(p, "vert") {
            None | Some("") => None,
            Some("horz") => Some(VertPatch::Horz),
            Some("eaVert") => Some(VertPatch::EaVert),
            Some("vert") => Some(VertPatch::Vert),
            Some("vert270") => Some(VertPatch::Vert270),
            Some("wordArtVert") => Some(VertPatch::WordArtVert),
            _ => return Err(
                "op \"setTextBodyProps\": \"vert\" must be horz/eaVert/vert/vert270/wordArtVert."
                    .into(),
            ),
        };
    let autofit = match str_field(p, "autofit") {
        None | Some("") => None,
        Some("none") => Some(Autofit::None),
        Some("shrink") => Some(Autofit::Shrink),
        Some("resize") => Some(Autofit::Resize),
        _ => return Err("op \"setTextBodyProps\": \"autofit\" must be none/shrink/resize.".into()),
    };
    let insets = field(p, "insets")
        .filter(|v| nonnull(Some(v)))
        .map(|v| InsetsPatch {
            l: num_field(v, "l"),
            t: num_field(v, "t"),
            r: num_field(v, "r"),
            b: num_field(v, "b"),
        });
    Ok(TextBodyPropsPatch {
        vert,
        autofit,
        insets,
        wrap: bool_field(p, "wrap"),
    })
}

fn image_source(op: &IpcValue) -> Result<ImageFillSource, String> {
    let err = || {
        "op \"setImageFill\" needs \"source\": {bytes, ext} or {mediaPath} of an already-landed image.".to_owned()
    };
    let source = field(op, "source").ok_or_else(err)?;
    if let Some(value) = field(source, "bytes").filter(|v| nonnull(Some(v))) {
        let bytes = decode_media_bytes(Some(value), "setImageFill", "source.bytes")?;
        let ext = resolve_media_ext(Some(value), field(source, "ext"), true).ok_or_else(|| {
            "op \"setImageFill\" needs \"source.ext\": the image extension.".to_owned()
        })?;
        return Ok(ImageFillSource::Bytes { bytes, ext });
    }
    let media_path = nonempty_str(source, "mediaPath")
        .ok_or_else(err)?
        .to_owned();
    Ok(ImageFillSource::MediaPath { media_path })
}

fn link(op: &IpcValue) -> Result<Option<pptx_engine::hyperlink::LinkTarget>, String> {
    let v = field(op, "link").ok_or_else(|| {
        "op \"setLink\" \"link\" must be {kind:\"url\",url}, {kind:\"slide\",slideIndex}, {kind:\"action\",action} or null.".to_owned()
    })?;
    parse_link_value(v, "setLink", "link")
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    let name = op_name(op);
    NAMES.contains(&name).then(|| {
        match name {
            "setLink" => { link(op)?; }
            "setImageFill" => { image_source(op)?; }
            "setShapeAdjust" => { adjust(op)?; }
            "setShapeCustomGeometry" => { custom_path(op)?; }
            "groupElements" | "flipElements" => {
                resolve_slide(ctx, op, false)?;
                let len = array_field(op, "els").map_or(0, <[IpcValue]>::len);
                if name == "groupElements" && len < 2 {
                    return Err("op \"groupElements\" needs \"els\": at least two element ids.".into());
                }
                if name == "flipElements" {
                    if len == 0 {
                        return Err("op \"flipElements\" needs \"els\": a non-empty element id array.".into());
                    }
                    if !matches!(str_field(op, "axis"), Some("h" | "v")) {
                        return Err("op \"flipElements\" needs \"axis\": \"h\" or \"v\".".into());
                    }
                }
                return Ok(());
            }
            "setTransform" => {
                let key = if has_group(op) && present(field(op, "absBox")) { "absBox" } else { "box" };
                parse_emu_rect(op, key, true)?;
            }
            "setShapeGeometry" if nonempty_str(op, "prst").is_none() => {
                return Err("op \"setShapeGeometry\" needs \"prst\": an OOXML preset geometry name.".into());
            }
            "setElementHidden" if bool_field(op, "hidden").is_none() => {
                return Err("op \"setElementHidden\" needs \"hidden\": true to hide, false to show.".into());
            }
            "renameElement" if !str_field(op, "name").is_some_and(|v| !v.trim().is_empty() && v.encode_utf16().count() <= 255) => {
                return Err("op \"renameElement\" needs \"name\": a non-empty string up to 255 characters.".into());
            }
            _ => {}
        }
        if matches!(
            name,
            "setTransform" | "setShapeGeometry" | "setShapeAdjust" | "setShapeCustomGeometry" | "setImageFill"
        ) && has_group(op)
        {
            let target = resolve_slide(ctx, op, false)?;
            resolve_group(op, &target, ctx.slide(&target))?;
            return Ok(());
        }
        let (target, index) = resolve_element(ctx, op, name == "setTransform")?;
        let el = &slide_elements(ctx.slide(&target))[index];
        let kind = el.element_type();
        if name == "setShapeCustomGeometry" && !matches!(kind, Some(ElementType::Text | ElementType::Shape)) {
            return Err(format!(
                "op \"setShapeCustomGeometry\" targets a {} element — it only works on text/shape elements.",
                element_type_name(kind)
            ));
        }
        if name == "ungroupElement" && kind != Some(ElementType::Group) {
            return Err(format!(
                "op \"ungroupElement\" targets a {} element — it only works on group elements.",
                element_type_name(kind)
            ));
        }
        match name {
            "setConnectorEndpoints" => {
                let xml = pptx_engine::with_element!(el, e => e.anchor.as_ref().map_or("", |a| &*a.original_xml));
                if !pptx_engine::generate::is_connector_xml(xml) {
                    return Err(format!("op \"setConnectorEndpoints\": element \"{}\" is not a connector.", el.id()));
                }
                point(op, "p1")?;
                point(op, "p2")?;
            }
            "setPictureSrcRect" => {
                crop(op)?;
                if present(field(op, "box")) { parse_emu_rect(op, "box", true)?; }
            }
            "setEffects" => { effects(op)?; }
            "setTextBodyProps" => { text_props(op)?; }
            "setRedaction" if !matches!(field(op, "label"), None | Some(IpcValue::Undefined | IpcValue::Null | IpcValue::String(_))) => {
                return Err("op \"setRedaction\" needs \"label\": a non-empty string, or null to stop withholding.".into());
            }
            "setPictureOpacity" if !num_field(op, "opacity").is_some_and(f64::is_finite) => {
                return Err("op \"setPictureOpacity\": \"opacity\" must be a finite number.".into());
            }
            "reorderElement" if direction(op).is_none() => {
                return Err("op \"reorderElement\" needs \"dir\": front/back/forward/backward.".into());
            }
            "setTextAnchor" if parse_text_anchor(op).is_none() => {
                return Err("op \"setTextAnchor\" needs \"anchor\": top/middle/bottom.".into());
            }
            _ => {}
        }
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    let name = op_name(op);
    NAMES.contains(&name).then(|| {
        let mut result = record(op);
        match name {
            "setImageFill" => {
                let (target, group_id, id) = if has_group(op) {
                    let (t, g, c) = resolve_group_child(ctx, op)?;
                    (t, Some(g), c)
                } else {
                    let (t, _, id) = resolve_element_id(ctx, op, false)?;
                    (t, None, id)
                };
                let SlideTarget::Slide(index) = target else { unreachable!() };
                let opts = ImageFillOpts { group_id, tile: Some(is_true(op, "tile")) };
                let used = set_element_image_fill(ctx.opened, index, &id, &image_source(op)?, &opts)?
                    .ok_or_else(|| format!("op \"setImageFill\": element \"{id}\" does not support a picture fill."))?;
                result.after = ipc_obj! { "mediaPath" => text(used) };
                return Ok(result);
            }
            "setLink" => {
                let (target, _, id) = resolve_element_id(ctx, op, false)?;
                let SlideTarget::Slide(index) = target else { unreachable!() };
                ensure_op!(
                    pptx_engine::hyperlink::set_element_link(ctx.opened, index, &id, link(op)?.as_ref())?,
                    "op \"setLink\": element \"{id}\" does not accept links."
                );
                result.after = field_clone(op, "link");
                return Ok(result);
            }
            "setShapeAdjust" | "setShapeCustomGeometry" | "setShapeGeometry" if has_group(op) => {
                let (target, group_id, id) = resolve_group_child(ctx, op)?;
                match name {
                    "setShapeAdjust" => {
                        let values = adjust(op)?;
                        let mut typed = jscompat::JsObject::new();
                        for (key, value) in values.entries() { typed.set(key, jscompat::JsNum(*value)); }
                        ensure_op!(
                            set_group_child_shape_adjust_values(ctx.slide_mut(&target), &group_id, &id, &typed)?,
                            "op \"setShapeAdjust\": no child \"{id}\" in group \"{group_id}\", or it has no preset geometry."
                        );
                        result.after = field_clone(op, "adjust");
                    }
                    "setShapeCustomGeometry" => {
                        ensure_op!(
                            set_group_child_shape_custom_geometry(ctx.slide_mut(&target), &group_id, &id, &custom_path(op)?)?,
                            "op \"setShapeCustomGeometry\": no shape child \"{id}\" in group \"{group_id}\"."
                        );
                        result.after = field_clone(op, "path");
                    }
                    _ => {
                        let prst = str_field(op, "prst").ok_or_else(|| "invalid geometry".to_owned())?;
                        ensure_op!(
                            set_group_child_shape_preset_geometry(ctx.slide_mut(&target), &group_id, &id, prst)?,
                            "op \"setShapeGeometry\": no child \"{id}\" in group \"{group_id}\", or it has no preset geometry."
                        );
                        result.after = text(prst);
                    }
                }
                return Ok(result);
            }
            "groupElements" => {
                let index = resolve_slide_index(ctx, op)?;
                let id = group_elements(ctx.opened, index, &ids(op))?
                    .ok_or_else(|| "op \"groupElements\": the elements could not be grouped (check the ids exist and are groupable).".to_owned())?;
                result.created = Some(vec![text(id)]);
                return Ok(result);
            }
            "ungroupElement" => {
                let (target, _, id) = resolve_element_id(ctx, op, false)?;
                let SlideTarget::Slide(slide) = target else { unreachable!() };
                ensure_op!(
                    ungroup_element(ctx.opened, slide, &id)?,
                    "op \"ungroupElement\": group \"{id}\" could not be dissolved."
                );
                result.before = ipc_obj! { "group" => text(id) };
                return Ok(result);
            }
            "flipElements" => {
                let target = resolve_slide(ctx, op, false)?;
                let SlideTarget::Slide(slide_idx) = target else { unreachable!() };
                let requested = ids(op);
                let group_id = if has_group(op) { Some(resolve_group(op, &target, ctx.slide(&target))?) } else { None };
                let mut positions = Vec::new();
                for raw in &requested {
                    if let Some(group_id) = &group_id {
                        let child = resolve_group_child_id(ctx.slide(&target), group_id, raw)?;
                        if let Some((g, c)) = find_group_child(ctx.slide(&target), group_id, &child) {
                            positions.push((g, Some(c)));
                        }
                    } else {
                        for (i, el) in slide_elements(ctx.slide(&target)).iter().enumerate() {
                            if matches_element_ref(el, raw)? {
                                positions.push((i, None));
                                break;
                            }
                        }
                    }
                }
                let not_flippable = || format!("op \"flipElements\": none of [{}] are flippable on slide {slide_idx}.", requested.join(", "));
                if positions.is_empty() { return Err(not_flippable()); }
                let horizontal = str_field(op, "axis") == Some("h");
                let slide = ctx.slide_mut(&target);
                let mut moved = Vec::new();
                for (i, child) in positions {
                    let el = &mut slide.elements.as_mut().expect("resolved elements")[i];
                    let el = if let Some(c) = child {
                        let SlideElement::Group(g) = el else { unreachable!() };
                        &mut g.children.as_mut().expect("resolved group")[c]
                    } else {
                        el
                    };
                    if pptx_engine::with_element!(&*el, e => e.transform.as_ref().is_some()) {
                        moved.push(el.id().to_owned());
                        pptx_engine::with_element!(el, e => {
                            if let Some(t) = e.transform.as_mut() {
                                if horizontal { t.flip_h = !t.flip_h; } else { t.flip_v = !t.flip_v; }
                            }
                            e.dirty_transform.set(true);
                        });
                    }
                }
                if moved.is_empty() { return Err(not_flippable()); }
                update_connectors_for_moved(slide, &moved);
                result.after = ipc_obj! { "flipped" => IpcValue::Number(moved.len() as f64) };
                return Ok(result);
            }
            "setTransform" if has_group(op) => {
                let (target, group_id, id) = resolve_group_child(ctx, op)?;
                let rotation = num_field(op, "rotDeg").unwrap_or(0.0);
                let bounds = if present(field(op, "absBox")) {
                    let abs = parse_emu_rect(op, "absBox", true)?;
                    let slide = ctx.slide(&target);
                    let (gi, _) = find_group_child(slide, &group_id, &id)
                        .ok_or_else(|| format!("op \"setTransform\": no child \"{id}\" in group \"{group_id}\"."))?;
                    let SlideElement::Group(g) = &slide_elements(slide)[gi] else { unreachable!() };
                    let ext = g.transform.as_ref().ok_or_else(|| "group has no transform".to_owned())?.offset;
                    let child = g.child_offset.as_ref();
                    let (cx, cy) = (child.map_or(ext.x.0, |r| r.x.0), child.map_or(ext.y.0, |r| r.y.0));
                    let sx = child.filter(|r| r.cx.0 != 0.0).map_or(1.0, |r| ext.cx.0 / r.cx.0);
                    let sy = child.filter(|r| r.cy.0 != 0.0).map_or(1.0, |r| ext.cy.0 / r.cy.0);
                    EmuRect {
                        x: jscompat::JsNum(jscompat::math_round((abs.x.0 - ext.x.0) / sx) + cx),
                        y: jscompat::JsNum(jscompat::math_round((abs.y.0 - ext.y.0) / sy) + cy),
                        cx: jscompat::JsNum(jscompat::math_round(abs.cx.0 / sx)),
                        cy: jscompat::JsNum(jscompat::math_round(abs.cy.0 / sy)),
                    }
                } else {
                    parse_emu_rect(op, "box", true)?
                };
                if !edit_group_child_transform(ctx.slide_mut(&target), &group_id, &id, bounds, rotation)? {
                    return Err(format!("op \"setTransform\": the child slice for \"{id}\" could not be located inside group \"{group_id}\"."));
                }
                result.after = with_rotation(bounds, "rotDeg", rotation);
                return Ok(result);
            }
            _ => {}
        }
        let (target, index, id) = resolve_element_id(ctx, op, name == "setTransform")?;
        let old_name = (name == "renameElement")
            .then(|| pptx_engine::with_element!(&slide_elements(ctx.slide(&target))[index], e => (*e.name).clone()))
            .flatten();
        let after = match name {
            "setEffects" => {
                ensure_op!(set_element_effects(ctx.slide_mut(&target), &id, &effects(op)?)?, "op \"setEffects\": element \"{id}\" does not support effects.");
                field_clone(op, "effects")
            }
            "setTextBodyProps" => {
                ensure_op!(set_element_text_body_props(ctx.slide_mut(&target), &id, &text_props(op)?), "op \"setTextBodyProps\": element \"{id}\" has no text body.");
                field_clone(op, "props")
            }
            "setShapeAdjust" => {
                ensure_op!(set_shape_adjust_values(ctx.slide_mut(&target), &id, &adjust(op)?), "op \"setShapeAdjust\": element \"{id}\" has no preset geometry.");
                field_clone(op, "adjust")
            }
            "setShapeCustomGeometry" => {
                ensure_op!(set_shape_custom_geometry(ctx.slide_mut(&target), &id, Some(&custom_path(op)?))?, "op \"setShapeCustomGeometry\": element \"{id}\" has no geometry.");
                field_clone(op, "path")
            }
            "setConnectorEndpoints" => {
                let ((x1, y1), (x2, y2)) = (point(op, "p1")?, point(op, "p2")?);
                let patch = ConnectionPatch {
                    start: connection_end(ctx.slide(&target), op, "start")?,
                    end: connection_end(ctx.slide(&target), op, "end")?,
                };
                let slide = ctx.slide_mut(&target);
                let el = &mut slide.elements.as_mut().expect("resolved element")[index];
                let before = pptx_engine::with_element!(&*el, e => *e.transform)
                    .ok_or_else(|| "connector has no transform".to_owned())?;
                result.before = rect_ipc(before.offset);
                pptx_engine::with_element!(el, e => {
                    if let Some(t) = e.transform.as_mut() {
                        t.offset = EmuRect {
                            x: jscompat::JsNum(x1.min(x2)), y: jscompat::JsNum(y1.min(y2)),
                            cx: jscompat::JsNum((x2 - x1).abs()), cy: jscompat::JsNum((y2 - y1).abs()),
                        };
                        t.rot = jscompat::JsNum(0.0);
                        t.flip_h = x1 > x2;
                        t.flip_v = y1 > y2;
                    }
                    e.dirty_transform.set(true);
                });
                set_element_connection(slide, &id, &patch);
                ipc_obj! { "p1" => field_clone(op, "p1"), "p2" => field_clone(op, "p2") }
            }
            "setTransform" => {
                let bounds = parse_emu_rect(op, "box", true)?;
                let rotation = num_field(op, "rotDeg").unwrap_or(0.0);
                let slide = ctx.slide_mut(&target);
                let before_transform = pptx_engine::with_element!(&slide_elements(slide)[index], e => *e.transform)
                    .ok_or_else(|| "element has no transform".to_owned())?;
                result.before = with_rotation(before_transform.offset, "rot", before_transform.rot.0);
                let is_table = slide_elements(slide)[index].element_type() == Some(ElementType::Table)
                    && is_true(op, "resizeTableGrid");
                if is_table { resize_table(slide, &id, bounds.cx.0, bounds.cy.0); }
                let el = &mut slide.elements.as_mut().expect("resolved element")[index];
                pptx_engine::with_element!(el, e => {
                    if let Some(t) = e.transform.as_mut() {
                        let (cx, cy) = if is_table { (t.offset.cx, t.offset.cy) } else { (bounds.cx, bounds.cy) };
                        t.offset = EmuRect { cx, cy, ..bounds };
                        t.rot = jscompat::JsNum(jscompat::math_round(rotation * 60000.0));
                    }
                    e.dirty_transform.set(true);
                });
                update_connectors_for_moved(slide, std::slice::from_ref(&id));
                with_rotation(bounds, "rotDeg", rotation)
            }
            "setPictureSrcRect" => {
                let src = crop(op)?;
                let box_value = present(field(op, "box")).then(|| parse_emu_rect(op, "box", true)).transpose()?;
                if !edit_picture_src_rect(ctx.slide_mut(&target), &id, src) {
                    return Err(format!("op \"setPictureSrcRect\": element \"{id}\" is not a croppable picture."));
                }
                if let Some(bounds) = box_value {
                    let slide = ctx.slide_mut(&target);
                    let el = &mut slide.elements.as_mut().expect("resolved element")[index];
                    pptx_engine::with_element!(el, e => {
                        if let Some(t) = e.transform.as_mut() { t.offset = bounds; }
                        e.dirty_transform.set(true);
                    });
                    update_connectors_for_moved(slide, std::slice::from_ref(&id));
                }
                field_clone(op, "srcRect")
            }
            "setRedaction" => {
                let label = str_field(op, "label");
                ensure_op!(
                    set_element_redaction(ctx.slide_mut(&target), &id, label)?,
                    "op \"setRedaction\": element \"{id}\" is not a picture, or it already has that state. Text is withheld through the text-editing surface, which marks runs rather than the element."
                );
                label.map_or(IpcValue::Null, text)
            }
            "setPictureOpacity" => {
                let n = num_field(op, "opacity").ok_or_else(|| "invalid opacity".to_owned())?;
                ensure_op!(set_picture_opacity(ctx.slide_mut(&target), &id, n), "op \"setPictureOpacity\": element \"{id}\" is not a picture.");
                IpcValue::Number(n)
            }
            "reorderElement" => {
                let dir = direction(op).ok_or_else(|| "invalid direction".to_owned())?;
                ensure_op!(reorder_element(ctx.slide_mut(&target), &id, dir), "op \"reorderElement\": element \"{id}\" is already at that extreme.");
                field_clone(op, "dir")
            }
            "setShapeGeometry" => {
                let prst = str_field(op, "prst").ok_or_else(|| "invalid geometry".to_owned())?;
                ensure_op!(set_shape_preset_geometry(ctx.slide_mut(&target), &id, prst), "op \"setShapeGeometry\": element \"{id}\" has no preset geometry.");
                text(prst)
            }
            "setTextAnchor" => {
                let value = parse_text_anchor(op).ok_or_else(|| "invalid anchor".to_owned())?;
                ensure_op!(set_element_text_anchor(ctx.slide_mut(&target), &id, value), "op \"setTextAnchor\": element \"{id}\" has no text body.");
                field_clone(op, "anchor")
            }
            "setElementHidden" => {
                let hidden = is_true(op, "hidden");
                ensure_op!(set_element_hidden(ctx.slide_mut(&target), &id, hidden)?, "op \"setElementHidden\": element \"{id}\" has no shape properties.");
                if let SlideTarget::Slide(i) = target { materialize_slide(ctx.opened, i)?; }
                ipc_obj! { "hidden" => IpcValue::Bool(hidden) }
            }
            "renameElement" => {
                let value = str_field(op, "name").ok_or_else(|| "invalid name".to_owned())?;
                ensure_op!(set_element_name(ctx.slide_mut(&target), &id, value)?, "op \"renameElement\": element \"{id}\" has no shape properties.");
                result.before = ipc_obj! { "name" => old_name.map_or(IpcValue::Undefined, IpcValue::String) };
                ipc_obj! { "name" => text(value) }
            }
            _ => unreachable!(),
        };
        result.after = after;
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shell_ipc_d1::slides::engine::{TxnRequest, TxnResult};
    use std::collections::HashMap;

    fn target(id: &str) -> IpcValue {
        ipc_obj! { "slide" => IpcValue::Number(0.0), "el" => text(id) }
    }
    fn run(opened: &mut pptx_engine::deck::OpenedPptx, ops: Vec<IpcValue>) -> TxnResult {
        super::super::run_txn(opened, &mut HashMap::new(), &TxnRequest::atomic(ops))
    }
    fn add_box(x: f64, cx: f64, label: &str) -> IpcValue {
        ipc_obj! {
            "op" => text("addElement"),
            "target" => ipc_obj! { "slide" => IpcValue::Number(0.0) },
            "kind" => text("textbox"),
            "offset" => ipc_obj! { "x" => IpcValue::Number(x), "y" => IpcValue::Number(0.0), "cx" => IpcValue::Number(cx), "cy" => IpcValue::Number(1000000.0) },
            "paragraphs" => IpcValue::Array(vec![ipc_obj! { "runs" => IpcValue::Array(vec![ipc_obj! { "text" => text(label) }]) }]),
        }
    }
    fn created_id(result: TxnResult) -> String {
        assert!(result.applied, "{:?}", result.failures);
        let IpcValue::String(id) = result.records.unwrap()[0].created.as_ref().unwrap()[0].clone()
        else {
            panic!("expected element id");
        };
        id
    }
    fn fixture() -> (pptx_engine::deck::OpenedPptx, String) {
        let bytes = pptx_engine::blank::create_blank_pptx(0.0).unwrap();
        let mut opened = pptx_engine::deck::open_pptx(&bytes).unwrap();
        let id = created_id(run(&mut opened, vec![add_box(0.0, 2000000.0, "Test")]));
        (opened, id)
    }

    #[test]
    fn crop_rejects_nonfinite_and_overlapping_edges() {
        let make = |l, r| ipc_obj! { "srcRect" => ipc_obj! { "l" => IpcValue::Number(l), "r" => IpcValue::Number(r) } };
        assert!(crop(&make(f64::NAN, 0.0)).unwrap_err().contains("finite"));
        assert!(crop(&make(0.5, 0.5)).unwrap_err().contains("visible strip"));
        assert_eq!(crop(&make(0.25, 0.5)).unwrap().unwrap().l.0, 0.25);
    }

    #[test]
    fn geometry_rejects_nonfinite_and_negative_dimensions() {
        let make = |x, cx| {
            ipc_obj! {
                "op" => text("setTransform"),
                "box" => ipc_obj! { "x" => IpcValue::Number(x), "y" => IpcValue::Number(0.0), "cx" => IpcValue::Number(cx), "cy" => IpcValue::Number(5.0) },
            }
        };
        assert!(
            parse_emu_rect(&make(f64::INFINITY, 1.0), "box", true)
                .unwrap_err()
                .contains("finite")
        );
        assert!(
            parse_emu_rect(&make(0.0, -1.0), "box", true)
                .unwrap_err()
                .contains(">= 0")
        );
        assert_eq!(
            parse_emu_rect(&make(-1.5, 2.5), "box", true).unwrap().x.0,
            -1.0
        );
    }

    #[test]
    fn edits_transform_and_effect_and_records_result() {
        let (mut opened, id) = fixture();
        let transform = ipc_obj! {
            "op" => text("setTransform"), "target" => target(&id),
            "box" => ipc_obj! { "x" => IpcValue::Number(20.0), "y" => IpcValue::Number(30.0), "cx" => IpcValue::Number(500000.0), "cy" => IpcValue::Number(600000.0) },
            "rotDeg" => IpcValue::Number(10.0),
        };
        let effect = ipc_obj! {
            "op" => text("setEffects"), "target" => target(&id),
            "effects" => ipc_obj! { "glow" => ipc_obj! { "color" => text("#FF0000"), "radius" => IpcValue::Number(1000.0) } },
        };
        let result = run(&mut opened, vec![transform, effect]);
        assert!(result.applied, "{:?}", result.failures);
        let records = result.records.unwrap();
        assert_eq!(field(&records[0].after, "x"), Some(&IpcValue::Number(20.0)));
        assert_eq!(
            field(&records[0].after, "rotDeg"),
            Some(&IpcValue::Number(10.0))
        );
        let el = slide_elements(&opened.deck.slides[0])
            .iter()
            .find(|e| e.id() == id)
            .unwrap();
        let transform = pptx_engine::with_element!(el, e => *e.transform).unwrap();
        assert_eq!(transform.offset.x.0, 20.0);
        assert_eq!(transform.rot.0, 600000.0);
        let xml = pptx_engine::with_element!(el, e => e.anchor.as_ref().unwrap().original_xml.to_string());
        assert!(xml.contains("<a:glow"));
    }

    #[test]
    fn missing_element_group_and_bad_color_are_rejected() {
        let (mut opened, id) = fixture();
        let result = run(
            &mut opened,
            vec![
                ipc_obj! { "op" => text("setEffects"), "target" => target(&id), "effects" => ipc_obj! { "glow" => ipc_obj! { "color" => text("#BAD"), "radius" => IpcValue::Number(1.0) } } },
                ipc_obj! { "op" => text("renameElement"), "target" => target("no-such-element"), "name" => text("x") },
                ipc_obj! { "op" => text("setShapeGeometry"), "target" => target(&id), "group" => text("missing-group"), "prst" => text("rect") },
            ],
        );
        assert!(!result.applied);
        let failures = result.failures.unwrap();
        assert_eq!(failures.len(), 3);
        assert!(failures[0].error.contains("color"));
        assert!(failures[1].error.contains("no element"));
        assert!(failures[2].error.contains("no group"));
    }

    #[test]
    fn group_child_transform_is_applied_and_recorded() {
        let (mut opened, first) = fixture();
        let second = created_id(run(
            &mut opened,
            vec![add_box(3000000.0, 1000000.0, "Second")],
        ));
        let group_id = created_id(run(
            &mut opened,
            vec![ipc_obj! {
                "op" => text("groupElements"),
                "target" => ipc_obj! { "slide" => IpcValue::Number(0.0) },
                "els" => IpcValue::Array(vec![text(&first), text(&second)]),
            }],
        ));
        let SlideElement::Group(group) = slide_elements(&opened.deck.slides[0])
            .iter()
            .find(|e| e.id() == group_id)
            .unwrap()
        else {
            panic!("expected group");
        };
        let child_id = group.children.as_ref().unwrap()[0].id().to_owned();
        let changed = run(
            &mut opened,
            vec![ipc_obj! {
                "op" => text("setTransform"), "target" => target(&child_id), "group" => text(&group_id),
                "box" => ipc_obj! { "x" => IpcValue::Number(123.0), "y" => IpcValue::Number(456.0), "cx" => IpcValue::Number(10000.0), "cy" => IpcValue::Number(20000.0) },
                "rotDeg" => IpcValue::Number(5.0),
            }],
        );
        assert!(changed.applied, "{:?}", changed.failures);
        assert_eq!(
            field(&changed.records.unwrap()[0].after, "x"),
            Some(&IpcValue::Number(123.0))
        );
        let SlideElement::Group(group) = slide_elements(&opened.deck.slides[0])
            .iter()
            .find(|e| e.id() == group_id)
            .unwrap()
        else {
            panic!("expected group");
        };
        let transform =
            pptx_engine::with_element!(&group.children.as_ref().unwrap()[0], e => *e.transform)
                .unwrap();
        assert_eq!(transform.offset.x.0, 123.0);
        assert_eq!(transform.rot.0, 300000.0);
    }
}
