//! DrawingML paint and effects in canvas coordinates.
use crate::{
    coords::{n, px},
    wire::{Host, arg, host_media},
};
use jscompat::{math_cos, math_sin, value_truthy};
use serde_json::{Value, json};

fn copy_fields(out: &mut Value, src: &Value, keys: &[&str]) {
    for &key in keys {
        if !src[key].is_null() {
            out[key] = src[key].clone()
        }
    }
}
fn gradient(fill: &Value) -> Value {
    let stops: Vec<_> = fill["stops"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| json!({"color":s["color"],"pos":s["pos"]}))
        .collect();
    let mut result = json!({"angleDeg":n(&fill["angle"])/60000.,"stops":stops});
    if fill["scaled"] == true {
        result["scaled"] = json!(true)
    }
    result
}
fn paint(
    fill: &Value,
    s: f64,
    media: Option<impl Fn(&str) -> Option<String>>,
    frame: &Value,
) -> Value {
    match fill["type"].as_str().unwrap_or_default() {
        "solid" => json!({"kind":"solid","color":fill["color"]}),
        "pattern" => {
            json!({"kind":"pattern","preset":fill["preset"],"fg":fill["fg"],"bg":fill["bg"],"cellPx":8.*s})
        }
        "gradient" => {
            let mut out = gradient(fill);
            out["kind"] = json!("gradient");
            if value_truthy(fill.get("path")) {
                out["radial"] = json!(true);
                copy_fields(&mut out, fill, &["path", "tileRect"]);
                if let Some(rect) = fill.get("fillTo").filter(|r| !r.is_null()) {
                    let mid = |a: &str, b: &str| (n(&rect[a]) + (1. - n(&rect[b]))) / 2.;
                    out["center"] = json!({"x":mid("l","r"),"y":mid("t","b")});
                }
            }
            out
        }
        "image" => {
            let mut out = json!({"kind":"image","mode":fill["mode"].as_str().unwrap_or("stretch")});
            copy_fields(
                &mut out,
                fill,
                &[
                    "alpha",
                    "fillRect",
                    "duotone",
                    "lum",
                    "clrChange",
                    "biLevel",
                ],
            );
            let url = media.and_then(|f| f(fill["mediaRef"].as_str().unwrap_or_default()));
            if let Some(t) = fill.get("tile").filter(|t| !t.is_null()) {
                let (x, y) = url
                    .as_deref()
                    .and_then(crate::image_dpi::data_dpi)
                    .unwrap_or((144., 144.));
                let mut tile = json!({"scaleX":s*(96./x)*n(&t["sx"]),"scaleY":s*(96./y)*n(&t["sy"]),"txPx":px(n(&t["tx"]),s),"tyPx":px(n(&t["ty"]),s),"algn":t["algn"]});
                if !frame.is_null() {
                    tile["frame"] = frame.clone()
                }
                out["tile"] = tile;
            }
            if let Some(url) = url {
                out["dataUrl"] = Value::String(url)
            }
            out
        }
        _ => json!({"kind":"none"}),
    }
}
fn dash(preset: &str) -> &'static [u8] {
    match preset {
        "dot" => &[1, 3],
        "sysDot" => &[1, 1],
        "dash" => &[4, 3],
        "sysDash" => &[3, 1],
        "lgDash" => &[8, 3],
        "dashDot" => &[4, 3, 1, 3],
        "sysDashDot" => &[3, 1, 1, 1],
        "lgDashDot" => &[8, 3, 1, 3],
        "lgDashDotDot" => &[8, 3, 1, 3, 1, 3],
        "dashDotDot" => &[4, 3, 1, 3, 1, 3],
        "sysDashDotDot" => &[3, 1, 1, 1, 1, 1],
        _ => &[],
    }
}
fn stroke(v: &Value, s: f64) -> Value {
    let f = &v["fill"];
    let width = v["width"].as_f64().unwrap_or(12700.);
    let w = px(width, s).max(0.5);
    let mut out = json!({"widthPx":w,"widthPt":width/12700.});
    let color = match f["type"].as_str().unwrap_or_default() {
        "none" | "image" => return Value::Null,
        "solid" => f["color"].clone(),
        "pattern" => f["fg"].clone(),
        "gradient" if f["stops"].get(0).is_some() => {
            out["gradient"] = gradient(f);
            f["stops"][0]["color"].clone()
        }
        _ => json!("#000000"),
    };
    out["color"] = color;
    copy_fields(&mut out, v, &["join", "compound"]);
    if let Some(cap) = v["cap"].as_str() {
        out["cap"] = json!(if cap == "flat" { "butt" } else { cap })
    }
    if let Some(d) = v["dash"]
        .as_str()
        .filter(|d| !d.is_empty() && *d != "solid")
    {
        out["dashPreset"] = json!(d);
        let pattern = dash(d);
        if !pattern.is_empty() {
            out["dash"] = json!(pattern.iter().map(|&x| x as f64 * w).collect::<Vec<_>>())
        }
    }
    out
}

pub fn wire(name: &str, args: &[Value], host: &dyn Host) -> Option<Result<Value, String>> {
    let v = arg(args, 0);
    let s = n(&arg(args, 1)["scale"]);
    let dist = px(n(&v["dist"]), s);
    let blur = px(n(&v["blurRad"]), s);
    Some(Ok(match name {
        "resolveFill" => paint(v, s, host_media(host, args.get(2)), arg(args, 3)),
        "resolveGlow" | "resolveStroke" | "resolveShadow" | "resolveReflection" if v.is_null() => {
            Value::Null
        }
        "resolveStroke" => stroke(v, s),
        "resolveGlow" => json!({"color":v["color"],"blurPx":px(n(&v["radius"]),s)}),
        "resolveReflection" => {
            json!({"blurPx":blur,"startAlpha":v["startA"],"endPos":v["endPos"],"distPx":dist})
        }
        "resolveShadow" => {
            let rad = n(&v["dirDeg"]) * std::f64::consts::PI / 180.;
            let mut out = json!({"color":v["color"],"blurPx":blur,"offsetX":math_cos(rad)*dist,"offsetY":math_sin(rad)*dist,"distPx":dist,"dirDeg":v["dirDeg"]});
            for (key, dest) in [
                ("inner", "inner"),
                ("algn", "algn"),
                ("sx", "scaleX"),
                ("sy", "scaleY"),
                ("kxDeg", "skewXDeg"),
                ("kyDeg", "skewYDeg"),
            ] {
                if value_truthy(v.get(key)) || (matches!(key, "sx" | "sy") && !v[key].is_null()) {
                    out[dest] = v[key].clone()
                }
            }
            out
        }
        _ => return None,
    }))
}
