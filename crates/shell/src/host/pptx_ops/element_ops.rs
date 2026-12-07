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
    ensure_op, field, field_clone, has_group, ipc_obj, is_finite_field, is_hex_digits, is_true,
    js_string, locate, map_str, nonempty_str, nonnull_field, num_field, num_v, op_in, op_name,
    parse_emu_rect, parse_link_value, parse_text_anchor, present, record, rect_ipc,
    resolve_element, resolve_element_id, resolve_group, resolve_group_child,
    resolve_group_child_id, resolve_media_ext, resolve_slide, resolve_slide_index, slide_elements,
    str_field, str_owned, text,
};

fn is_element_op(name: &str) -> bool {
    op_in(
        name,
        "setLink setImageFill setEffects setTextBodyProps setShapeAdjust setShapeCustomGeometry \
         groupElements ungroupElement flipElements setConnectorEndpoints setTransform \
         setPictureSrcRect setRedaction setPictureOpacity reorderElement setShapeGeometry \
         setTextAnchor setElementHidden renameElement",
    )
}

fn direction(op: &IpcValue) -> Option<ReorderDirection> {
    map_str!(str_field(op, "dir")?, "front" => ReorderDirection::Front, "back" => ReorderDirection::Back, "forward" => ReorderDirection::Forward, "backward" => ReorderDirection::Backward)
}

fn crop(op: &IpcValue) -> Result<Option<Insets>, String> {
    let rect = match field(op, "srcRect") {
        Some(IpcValue::Null) => return Ok(None),
        Some(v @ IpcValue::Object(_)) => v,
        _ => {
            return Err("op \"setPictureSrcRect\" needs \"srcRect\": fractions {l, t, r, b}, or null to remove the crop.".into());
        }
    };
    let mut v = [0.0; 4];
    for (i, side) in ["l", "t", "r", "b"].iter().enumerate() {
        match field(rect, side) {
            None | Some(IpcValue::Undefined) => {}
            Some(IpcValue::Number(n)) if n.is_finite() => {
                ensure_op!(
                    *n >= 0.0 && *n < 1.0,
                    "op \"setPictureSrcRect\": \"srcRect.{side}\" must be a fraction 0..1."
                );
                v[i] = *n;
            }
            _ => {
                return Err(format!(
                    "op \"setPictureSrcRect\": \"srcRect.{side}\" must be a finite number."
                ));
            }
        }
    }
    ensure_op!(
        v[0] + v[2] < 1.0 && v[1] + v[3] < 1.0,
        "op \"setPictureSrcRect\": opposing crops must leave a visible strip (< 1 combined)."
    );
    Ok(Some(Insets {
        l: jscompat::JsNum(v[0]),
        t: jscompat::JsNum(v[1]),
        r: jscompat::JsNum(v[2]),
        b: jscompat::JsNum(v[3]),
    }))
}

fn with_rotation(rect: EmuRect, key: &str, rotation: f64) -> IpcValue {
    let IpcValue::Object(mut fields) = rect_ipc(rect) else {
        unreachable!()
    };
    fields.push((key.into(), num_v(rotation)));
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
    ensure_op!(!fields.is_empty(), "{}", err());
    let mut out = jscompat::JsObject::new();
    for (key, value) in fields {
        let IpcValue::Number(n) = value else {
            return Err(err());
        };
        ensure_op!(n.is_finite(), "{}", err());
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
    ensure_op!(
        !matches!(cmds.first(), Some(IpcValue::Null)),
        "TypeError: Cannot read properties of null (reading 'op')"
    );
    let mut normalized = Vec::with_capacity(cmds.len());
    for (i, cmd) in cmds.iter().enumerate() {
        let name = str_field(cmd, "op").ok_or_else(invalid)?;
        let count =
            map_str!(name, "M" | "L" => 2, "C" => 6, "Q" => 4, "Z" => 0).ok_or_else(invalid)?;
        ensure_op!(i > 0 || name == "M", "{}", invalid());
        let pts = array_field(cmd, "pts")
            .filter(|pts| pts.len() == count)
            .ok_or_else(invalid)?;
        let numbers = pts
            .iter()
            .map(|pt| match pt {
                IpcValue::Number(n) if n.is_finite() => Ok(*n),
                _ => Err(invalid()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        normalized.push(serde_json::json!({"op": name, "pts": numbers}));
    }
    Ok(serde_json::json!({"w": w, "h": h, "cmds": normalized}))
}

fn effects(op: &IpcValue) -> Result<EffectsPatch, String> {
    let err = "op \"setEffects\" needs \"effects\" with at least one of shadow/glow/reflection/softEdge (null clears).";
    let p = field(op, "effects").ok_or_else(|| err.to_owned())?;
    ensure_op!(
        ["shadow", "glow", "reflection", "softEdge"]
            .iter()
            .any(|k| present(field(p, k))),
        "{err}"
    );
    let color = |v: &IpcValue| {
        str_field(v, "color")
            .filter(|c| is_hex_digits(c, true))
            .map(str::to_owned)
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
                algn: str_owned(v, "algn"),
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
    ensure_op!(
        ["vert", "autofit", "insets", "wrap"]
            .iter()
            .any(|k| nonnull_field(p, k).is_some()),
        "{err}"
    );
    let vert = match str_field(p, "vert") {
        None | Some("") => None,
        Some(s) => Some(
            map_str!(s, "horz" => VertPatch::Horz, "eaVert" => VertPatch::EaVert, "vert" => VertPatch::Vert, "vert270" => VertPatch::Vert270, "wordArtVert" => VertPatch::WordArtVert)
                .ok_or("op \"setTextBodyProps\": \"vert\" must be horz/eaVert/vert/vert270/wordArtVert.")?,
        ),
    };
    let autofit = match str_field(p, "autofit") {
        None | Some("") => None,
        Some(s) => Some(
            map_str!(s, "none" => Autofit::None, "shrink" => Autofit::Shrink, "resize" => Autofit::Resize)
                .ok_or("op \"setTextBodyProps\": \"autofit\" must be none/shrink/resize.")?,
        ),
    };
    let insets = nonnull_field(p, "insets").map(|v| InsetsPatch {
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
    if let Some(value) = nonnull_field(source, "bytes") {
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
    is_element_op(name).then(|| {
        match name {
            "setLink" => {
                link(op)?;
            }
            "setImageFill" => {
                image_source(op)?;
            }
            "setShapeAdjust" => {
                adjust(op)?;
            }
            "setShapeCustomGeometry" => {
                custom_path(op)?;
            }
            "groupElements" | "flipElements" => {
                resolve_slide(ctx, op, false)?;
                let len = array_field(op, "els").map_or(0, <[IpcValue]>::len);
                if name == "groupElements" {
                    ensure_op!(
                        len >= 2,
                        "op \"groupElements\" needs \"els\": at least two element ids."
                    );
                } else {
                    ensure_op!(
                        len > 0,
                        "op \"flipElements\" needs \"els\": a non-empty element id array."
                    );
                    ensure_op!(
                        matches!(str_field(op, "axis"), Some("h" | "v")),
                        "op \"flipElements\" needs \"axis\": \"h\" or \"v\"."
                    );
                }
                return Ok(());
            }
            "setTransform" => {
                let key = if has_group(op) && present(field(op, "absBox")) {
                    "absBox"
                } else {
                    "box"
                };
                parse_emu_rect(op, key, true)?;
            }
            "setShapeGeometry" => ensure_op!(
                nonempty_str(op, "prst").is_some(),
                "op \"setShapeGeometry\" needs \"prst\": an OOXML preset geometry name."
            ),
            "setElementHidden" => ensure_op!(
                bool_field(op, "hidden").is_some(),
                "op \"setElementHidden\" needs \"hidden\": true to hide, false to show."
            ),
            "renameElement" => ensure_op!(
                str_field(op, "name")
                    .is_some_and(|v| !v.trim().is_empty() && v.encode_utf16().count() <= 255),
                "op \"renameElement\" needs \"name\": a non-empty string up to 255 characters."
            ),
            _ => {}
        }
        if matches!(
            name,
            "setTransform"
                | "setShapeGeometry"
                | "setShapeAdjust"
                | "setShapeCustomGeometry"
                | "setImageFill"
        ) && has_group(op)
        {
            let target = resolve_slide(ctx, op, false)?;
            resolve_group(op, &target, ctx.slide(&target))?;
            return Ok(());
        }
        let (target, index) = resolve_element(ctx, op, name == "setTransform")?;
        let el = ctx.element(&target, index);
        let kind = el.element_type();
        ensure_op!(
            name != "setShapeCustomGeometry" || matches!(kind, Some(ElementType::Text | ElementType::Shape)),
            "op \"setShapeCustomGeometry\" targets a {} element — it only works on text/shape elements.",
            element_type_name(kind)
        );
        ensure_op!(
            name != "ungroupElement" || kind == Some(ElementType::Group),
            "op \"ungroupElement\" targets a {} element — it only works on group elements.",
            element_type_name(kind)
        );
        match name {
            "setConnectorEndpoints" => {
                let xml = pptx_engine::with_element!(el, e => e.anchor.as_ref().map_or("", |a| &*a.original_xml));
                ensure_op!(
                    pptx_engine::generate::is_connector_xml(xml),
                    "op \"setConnectorEndpoints\": element \"{}\" is not a connector.",
                    el.id()
                );
                point(op, "p1")?;
                point(op, "p2")?;
            }
            "setPictureSrcRect" => {
                crop(op)?;
                if present(field(op, "box")) {
                    parse_emu_rect(op, "box", true)?;
                }
            }
            "setEffects" => {
                effects(op)?;
            }
            "setTextBodyProps" => {
                text_props(op)?;
            }
            "setRedaction" => ensure_op!(
                matches!(
                    field(op, "label"),
                    None | Some(IpcValue::Undefined | IpcValue::Null | IpcValue::String(_))
                ),
                "op \"setRedaction\" needs \"label\": a non-empty string, or null to stop withholding."
            ),
            "setPictureOpacity" => ensure_op!(
                is_finite_field(op, "opacity"),
                "op \"setPictureOpacity\": \"opacity\" must be a finite number."
            ),
            "reorderElement" => ensure_op!(
                direction(op).is_some(),
                "op \"reorderElement\" needs \"dir\": front/back/forward/backward."
            ),
            "setTextAnchor" => ensure_op!(
                parse_text_anchor(op).is_some(),
                "op \"setTextAnchor\" needs \"anchor\": top/middle/bottom."
            ),
            _ => {}
        }
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    let name = op_name(op);
    is_element_op(name).then(|| {
        let mut result = record(op);
        match name {
            "setImageFill" => {
                let (target, group_id, id) = locate(ctx, op, false)?;
                let opts = ImageFillOpts { group_id, tile: Some(is_true(op, "tile")) };
                let used = set_element_image_fill(ctx.opened, target.index(), &id, &image_source(op)?, &opts)?
                    .ok_or_else(|| format!("op \"setImageFill\": element \"{id}\" does not support a picture fill."))?;
                result.after = ipc_obj! { "mediaPath" => text(used) };
                return Ok(result);
            }
            "setLink" => {
                let (target, _, id) = resolve_element_id(ctx, op, false)?;
                ensure_op!(
                    pptx_engine::hyperlink::set_element_link(ctx.opened, target.index(), &id, link(op)?.as_ref())?,
                    "op \"setLink\": element \"{id}\" does not accept links."
                );
                result.after = field_clone(op, "link");
                return Ok(result);
            }
            "setShapeAdjust" | "setShapeCustomGeometry" | "setShapeGeometry" if has_group(op) => {
                let (target, group_id, id) = resolve_group_child(ctx, op)?;
                result.after = match name {
                    "setShapeAdjust" => {
                        let mut typed = jscompat::JsObject::new();
                        for (k, v) in adjust(op)?.entries() { typed.set(k, jscompat::JsNum(*v)); }
                        ensure_op!(
                            set_group_child_shape_adjust_values(ctx.slide_mut(&target), &group_id, &id, &typed)?,
                            "op \"setShapeAdjust\": no child \"{id}\" in group \"{group_id}\", or it has no preset geometry."
                        );
                        field_clone(op, "adjust")
                    }
                    "setShapeCustomGeometry" => {
                        ensure_op!(
                            set_group_child_shape_custom_geometry(ctx.slide_mut(&target), &group_id, &id, &custom_path(op)?)?,
                            "op \"setShapeCustomGeometry\": no shape child \"{id}\" in group \"{group_id}\"."
                        );
                        field_clone(op, "path")
                    }
                    _ => {
                        let prst = str_field(op, "prst").ok_or("invalid geometry")?;
                        ensure_op!(
                            set_group_child_shape_preset_geometry(ctx.slide_mut(&target), &group_id, &id, prst)?,
                            "op \"setShapeGeometry\": no child \"{id}\" in group \"{group_id}\", or it has no preset geometry."
                        );
                        text(prst)
                    }
                };
                return Ok(result);
            }
            "groupElements" => {
                let index = resolve_slide_index(ctx, op)?;
                let id = group_elements(ctx.opened, index, &ids(op))?
                    .ok_or("op \"groupElements\": the elements could not be grouped (check the ids exist and are groupable).")?;
                result.created = Some(vec![text(id)]);
                return Ok(result);
            }
            "ungroupElement" => {
                let (target, _, id) = resolve_element_id(ctx, op, false)?;
                ensure_op!(
                    ungroup_element(ctx.opened, target.index(), &id)?,
                    "op \"ungroupElement\": group \"{id}\" could not be dissolved."
                );
                result.before = ipc_obj! { "group" => text(id) };
                return Ok(result);
            }
            "flipElements" => {
                let target = resolve_slide(ctx, op, false)?;
                let slide_idx = target.index();
                let requested = ids(op);
                let group_id = has_group(op)
                    .then(|| resolve_group(op, &target, ctx.slide(&target)))
                    .transpose()?;
                let mut positions = Vec::new();
                for raw in &requested {
                    let slide = ctx.slide(&target);
                    if let Some(gid) = &group_id {
                        let child = resolve_group_child_id(slide, gid, raw)?;
                        if let Some((g, c)) = find_group_child(slide, gid, &child) {
                            positions.push((g, Some(c)));
                        }
                    } else {
                        for (i, el) in slide_elements(slide).iter().enumerate() {
                            if matches_element_ref(el, raw)? {
                                positions.push((i, None));
                                break;
                            }
                        }
                    }
                }
                let not_flippable = || format!("op \"flipElements\": none of [{}] are flippable on slide {slide_idx}.", requested.join(", "));
                ensure_op!(!positions.is_empty(), "{}", not_flippable());
                let horizontal = str_field(op, "axis") == Some("h");
                let slide = ctx.slide_mut(&target);
                let mut moved = Vec::new();
                for (i, child) in positions {
                    let el = &mut slide.elements.as_mut().expect("resolved elements")[i];
                    let el = match child {
                        Some(c) => {
                            let SlideElement::Group(g) = el else { unreachable!() };
                            &mut g.children.as_mut().expect("resolved group")[c]
                        }
                        None => el,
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
                ensure_op!(!moved.is_empty(), "{}", not_flippable());
                update_connectors_for_moved(slide, &moved);
                result.after = ipc_obj! { "flipped" => num_v(moved.len() as f64) };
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
                    let ext = g.transform.as_ref().ok_or("group has no transform")?.offset;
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
                ensure_op!(
                    edit_group_child_transform(ctx.slide_mut(&target), &group_id, &id, bounds, rotation)?,
                    "op \"setTransform\": the child slice for \"{id}\" could not be located inside group \"{group_id}\"."
                );
                result.after = with_rotation(bounds, "rotDeg", rotation);
                return Ok(result);
            }
            _ => {}
        }
        let (target, index, id) = resolve_element_id(ctx, op, name == "setTransform")?;
        let old_name = (name == "renameElement")
            .then(|| pptx_engine::with_element!(ctx.element(&target, index), e => (*e.name).clone()))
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
                let el = ctx.element_mut(&target, index);
                let before = pptx_engine::with_element!(&*el, e => *e.transform)
                    .ok_or("connector has no transform")?;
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
                set_element_connection(ctx.slide_mut(&target), &id, &patch);
                ipc_obj! { "p1" => field_clone(op, "p1"), "p2" => field_clone(op, "p2") }
            }
            "setTransform" => {
                let bounds = parse_emu_rect(op, "box", true)?;
                let rotation = num_field(op, "rotDeg").unwrap_or(0.0);
                let before_transform = pptx_engine::with_element!(ctx.element(&target, index), e => *e.transform)
                    .ok_or("element has no transform")?;
                result.before = with_rotation(before_transform.offset, "rot", before_transform.rot.0);
                let is_table = ctx.element(&target, index).element_type() == Some(ElementType::Table)
                    && is_true(op, "resizeTableGrid");
                let slide = ctx.slide_mut(&target);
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
                ensure_op!(
                    edit_picture_src_rect(ctx.slide_mut(&target), &id, src),
                    "op \"setPictureSrcRect\": element \"{id}\" is not a croppable picture."
                );
                if let Some(bounds) = box_value {
                    pptx_engine::with_element!(ctx.element_mut(&target, index), e => {
                        if let Some(t) = e.transform.as_mut() { t.offset = bounds; }
                        e.dirty_transform.set(true);
                    });
                    update_connectors_for_moved(ctx.slide_mut(&target), std::slice::from_ref(&id));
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
                let n = num_field(op, "opacity").ok_or("invalid opacity")?;
                ensure_op!(set_picture_opacity(ctx.slide_mut(&target), &id, n), "op \"setPictureOpacity\": element \"{id}\" is not a picture.");
                num_v(n)
            }
            "reorderElement" => {
                let dir = direction(op).ok_or("invalid direction")?;
                ensure_op!(reorder_element(ctx.slide_mut(&target), &id, dir), "op \"reorderElement\": element \"{id}\" is already at that extreme.");
                field_clone(op, "dir")
            }
            "setShapeGeometry" => {
                let prst = str_field(op, "prst").ok_or("invalid geometry")?;
                ensure_op!(set_shape_preset_geometry(ctx.slide_mut(&target), &id, prst), "op \"setShapeGeometry\": element \"{id}\" has no preset geometry.");
                text(prst)
            }
            "setTextAnchor" => {
                let value = parse_text_anchor(op).ok_or("invalid anchor")?;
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
                let value = str_field(op, "name").ok_or("invalid name")?;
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
    use super::super::registry::test_util::{
        add_box, created_id, fixture, rect_v, run, slide0, target,
    };
    use super::*;

    #[test]
    fn crop_rejects_nonfinite_and_overlapping_edges() {
        let make = |l, r| ipc_obj! { "srcRect" => ipc_obj! { "l" => num_v(l), "r" => num_v(r) } };
        assert!(crop(&make(f64::NAN, 0.0)).unwrap_err().contains("finite"));
        assert!(crop(&make(0.5, 0.5)).unwrap_err().contains("visible strip"));
        assert_eq!(crop(&make(0.25, 0.5)).unwrap().unwrap().l.0, 0.25);
    }

    #[test]
    fn geometry_rejects_nonfinite_and_negative_dimensions() {
        let make =
            |x, cx| ipc_obj! { "op" => text("setTransform"), "box" => rect_v(x, 0.0, cx, 5.0) };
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
        let (mut opened, id) = fixture("Test");
        let transform = ipc_obj! {
            "op" => text("setTransform"), "target" => target(&id),
            "box" => rect_v(20.0, 30.0, 500000.0, 600000.0), "rotDeg" => num_v(10.0),
        };
        let effect = ipc_obj! {
            "op" => text("setEffects"), "target" => target(&id),
            "effects" => ipc_obj! { "glow" => ipc_obj! { "color" => text("#FF0000"), "radius" => num_v(1000.0) } },
        };
        let result = run(&mut opened, vec![transform, effect]);
        assert!(result.applied, "{:?}", result.failures);
        let records = result.records.unwrap();
        assert_eq!(field(&records[0].after, "x"), Some(&num_v(20.0)));
        assert_eq!(field(&records[0].after, "rotDeg"), Some(&num_v(10.0)));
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
        let (mut opened, id) = fixture("Test");
        let result = run(
            &mut opened,
            vec![
                ipc_obj! { "op" => text("setEffects"), "target" => target(&id), "effects" => ipc_obj! { "glow" => ipc_obj! { "color" => text("#BAD"), "radius" => num_v(1.0) } } },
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
        let (mut opened, first) = fixture("Test");
        let second = created_id(run(
            &mut opened,
            vec![add_box(3000000.0, 1000000.0, "Second")],
        ));
        let group_id = created_id(run(
            &mut opened,
            vec![
                ipc_obj! { "op" => text("groupElements"), "target" => slide0(), "els" => IpcValue::Array(vec![text(&first), text(&second)]) },
            ],
        ));
        fn find_group<'a>(
            deck: &'a pptx_engine::deck::OpenedPptx,
            group_id: &str,
        ) -> &'a pptx_engine::types::GroupElement {
            let SlideElement::Group(group) = slide_elements(&deck.deck.slides[0])
                .iter()
                .find(|e| e.id() == group_id)
                .unwrap()
            else {
                panic!("expected group");
            };
            group
        }
        let child_id = find_group(&opened, &group_id).children.as_ref().unwrap()[0]
            .id()
            .to_owned();
        let changed = run(
            &mut opened,
            vec![ipc_obj! {
                "op" => text("setTransform"), "target" => target(&child_id), "group" => text(&group_id),
                "box" => rect_v(123.0, 456.0, 10000.0, 20000.0), "rotDeg" => num_v(5.0),
            }],
        );
        assert!(changed.applied, "{:?}", changed.failures);
        assert_eq!(
            field(&changed.records.unwrap()[0].after, "x"),
            Some(&num_v(123.0))
        );
        let transform = pptx_engine::with_element!(&find_group(&opened, &group_id).children.as_ref().unwrap()[0], e => *e.transform).unwrap();
        assert_eq!(transform.offset.x.0, 123.0);
        assert_eq!(transform.rot.0, 300000.0);
    }
}
