//! Geometry and appearance payloads. The caller owns the live slide objects.
use jscompat::{math_round as round, trim, value_to_string, value_truthy};
use serde_json::{Value, json};

type Output = Result<Value, String>;
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
pub(super) fn rect(op: &Value, key: &str) -> Output {
    let name = value_to_string(op.get("op"));
    let rect = &op[key];
    let fields = ["x", "y", "cx", "cy"];
    if fields.iter().any(|&k| {
        !rect[k].is_number() && !matches!(rect[k].as_str(), Some("Infinity" | "-Infinity" | "NaN"))
    }) {
        return Err(format!(
            r#"op "{name}" needs "{key}": an EMU rect {{x, y, cx, cy}}."#
        ));
    }
    let mut out = json!({});
    for field in fields {
        let value = rect[field]
            .as_f64()
            .ok_or_else(|| format!(r#"op "{name}": "{key}.{field}" must be a finite number."#))?;
        out[field] = json!(if key == "offset" { value } else { round(value) });
    }
    if num(&rect["cx"]) < 0. || num(&rect["cy"]) < 0. {
        return Err(format!(r#"op "{name}": "{key}.cx/cy" must be >= 0 (EMU)."#));
    }
    Ok(out)
}

fn transform(op: &Value, group: &Value) -> Output {
    let absolute = value_truthy(op.get("group")) && op.get("absBox").is_some();
    let mut out = rect(op, if absolute { "absBox" } else { "box" })?;
    if absolute && group.is_object() {
        let ch = &group["childOffset"];
        let g = &group["offset"];
        for (pos, dim) in [("x", "cx"), ("y", "cy")] {
            let origin = ch[pos].as_f64().unwrap_or(num(&g[pos]));
            let scale = if num(&ch[dim]) != 0. {
                num(&g[dim]) / num(&ch[dim])
            } else {
                1.
            };
            if scale == 0. {
                return Err("group has a zero extent".into());
            }
            out[pos] = json!(round((num(&out[pos]) - num(&g[pos])) / scale) + origin);
            out[dim] = json!(round(num(&out[dim]) / scale));
        }
    }
    let rot = num(&op["rotDeg"]);
    Ok(json!({"box":out,"rot":round(rot*60000.),"rotDeg":rot}))
}
fn crop(op: &Value) -> Output {
    let mut out = json!({});
    if op.get("srcRect") != Some(&Value::Null) {
        let r = &op["srcRect"];
        if !r.is_object() && !r.is_array() {
            return Err(r#"op "setPictureSrcRect" needs "srcRect": fractions {l, t, r, b}, or null to remove the crop."#.into());
        }
        for k in ["l", "t", "r", "b"] {
            let v = match r.get(k) {
                None => 0.,
                Some(v) => v.as_f64().ok_or_else(|| {
                    format!(r#"op "setPictureSrcRect": "srcRect.{k}" must be a finite number."#)
                })?,
            };
            if !(0.0..1.).contains(&v) {
                return Err(format!(
                    r#"op "setPictureSrcRect": "srcRect.{k}" must be a fraction 0..1."#
                ));
            }
            out[k] = json!(v);
        }
        if num(&out["l"]) + num(&out["r"]) >= 1. || num(&out["t"]) + num(&out["b"]) >= 1. {
            return Err(r#"op "setPictureSrcRect": opposing crops must leave a visible strip (< 1 combined)."#.into());
        }
    } else {
        out = Value::Null
    }
    let b = op.get("box").map(|_| rect(op, "box")).transpose()?;
    Ok(json!({"rect":out,"box":b}))
}
fn connector(op: &Value) -> Output {
    for k in ["p1", "p2"] {
        if !op[k]["x"].is_number() || !op[k]["y"].is_number() {
            return Err(format!(
                r#"op "setConnectorEndpoints" needs "{k}": an EMU point {{x, y}}."#
            ));
        }
    }
    let [x, y] = ["x", "y"].map(|k| num(&op["p1"][k]));
    let [u, v] = ["x", "y"].map(|k| num(&op["p2"][k]));
    Ok(
        json!({"offset":{"x":x.min(u),"y":y.min(v),"cx":(u-x).abs(),"cy":(v-y).abs()},"rot":0,"flipH":x>u,"flipV":y>v}),
    )
}
pub fn plan(op: &Value, group: &Value) -> Output {
    let count = super::items(op.get("els")).len();
    let props = &op["props"];
    let err = match op["op"].as_str().unwrap_or_default() {
        "setTransform" => return transform(op, group),
        "setConnectorEndpoints" => return connector(op),
        "setPictureSrcRect" => return crop(op),
        "flipElements" if count == 0 => {
            r#"op "flipElements" needs "els": a non-empty element id array."#
        }
        "flipElements" if !matches!(op["axis"].as_str(), Some("h" | "v")) => {
            r#"op "flipElements" needs "axis": "h" or "v"."#
        }
        "groupElements" if count < 2 => {
            r#"op "groupElements" needs "els": at least two element ids."#
        }
        "setRedaction" if !op["label"].is_null() && !op["label"].is_string() => {
            r#"op "setRedaction" needs "label": a non-empty string, or null to stop withholding."#
        }
        "setPictureOpacity" if !op["opacity"].is_number() => {
            r#"op "setPictureOpacity": "opacity" must be a finite number."#
        }
        "reorderElement"
            if !matches!(
                value_to_string(op.get("dir")).as_str(),
                "front" | "back" | "forward" | "backward"
            ) =>
        {
            r#"op "reorderElement" needs "dir": front/back/forward/backward."#
        }
        "setShapeGeometry" if op["prst"].as_str().is_none_or(str::is_empty) => {
            r#"op "setShapeGeometry" needs "prst": an OOXML preset geometry name."#
        }
        "setShapeAdjust"
            if op["adjust"]
                .as_object()
                .is_none_or(|m| m.is_empty() || !m.values().all(Value::is_number)) =>
        {
            r#"op "setShapeAdjust" needs "adjust": a non-empty { gdName: number } map of avLst values."#
        }
        "setShapeCustomGeometry"
            if !pptx_engine::custgeom::valid_cust_geom_path(op.get("path"))? =>
        {
            r#"op "setShapeCustomGeometry" needs "path": { w, h, cmds:[{op:"M"|"L"|"C"|"Q"|"Z", pts:number[]}] } starting with "M" (pts: M/L 2, Q 4, C 6, Z 0)."#
        }
        "setTextAnchor"
            if !matches!(
                value_to_string(op.get("anchor")).as_str(),
                "top" | "middle" | "bottom"
            ) =>
        {
            r#"op "setTextAnchor" needs "anchor": top/middle/bottom."#
        }
        "setTextBodyProps"
            if props.get("wrap").is_none()
                && !["vert", "autofit", "insets"]
                    .iter()
                    .any(|k| value_truthy(props.get(k))) =>
        {
            r#"op "setTextBodyProps" needs "props" with at least one of vert/autofit/insets/wrap."#
        }
        "setTextBodyProps"
            if value_truthy(props.get("vert"))
                && !matches!(
                    props["vert"].as_str(),
                    Some("horz" | "eaVert" | "vert" | "vert270" | "wordArtVert")
                ) =>
        {
            r#"op "setTextBodyProps": "vert" must be horz/eaVert/vert/vert270/wordArtVert."#
        }
        "setTextBodyProps"
            if value_truthy(props.get("autofit"))
                && !matches!(
                    props["autofit"].as_str(),
                    Some("none" | "shrink" | "resize")
                ) =>
        {
            r#"op "setTextBodyProps": "autofit" must be none/shrink/resize."#
        }
        "setEffects"
            if !["shadow", "glow", "reflection", "softEdge"]
                .iter()
                .any(|k| op["effects"].get(k).is_some()) =>
        {
            r#"op "setEffects" needs "effects" with at least one of shadow/glow/reflection/softEdge (null clears)."#
        }
        "setElementHidden" if !op["hidden"].is_boolean() => {
            r#"op "setElementHidden" needs "hidden": true to hide, false to show."#
        }
        "renameElement"
            if op["name"]
                .as_str()
                .is_none_or(|s| trim(s).is_empty() || s.encode_utf16().count() > 255) =>
        {
            r#"op "renameElement" needs "name": a non-empty string up to 255 characters."#
        }
        _ => return Ok(Value::Null),
    };
    Err(err.into())
}
