//! Slide coordinates and non-uniform group transforms.
use crate::wire::{Host, arg};
use serde_json::{Value, json};
pub fn px(emu: f64, scale: f64) -> f64 {
    if emu.is_finite() && scale.is_finite() {
        emu / 9525.0 * scale
    } else {
        0.0
    }
}
pub fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn positive(v: &Value, otherwise: f64) -> f64 {
    v.as_f64().filter(|x| *x > 0.).unwrap_or(otherwise)
}

pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    let a = arg(args, 0);
    let b = arg(args, 1);
    let scale = if b.is_null() { 1.0 } else { n(b) };
    Some(Ok(match name {
        "emuToPx" => json!(px(n(a), scale)),
        "ptToPx" => json!(n(a) * 96. / 72. * scale),
        "rotToDeg" => json!(n(a) / 60000.),
        "rotToRad" => json!(n(a) / 60000. * std::f64::consts::PI / 180.),
        "makeViewport" => {
            let base = positive(&a["cx"], 9144000.) / 9525.;
            let width = positive(b, base);
            let s = width / base;
            json!({"widthPx":width,"heightPx":positive(&a["cy"],6858000.)/9525.*s,"scale":s})
        }
        "placeTransform" | "rectToPx" => {
            let r = if name == "rectToPx" { a } else { &a["offset"] };
            let [x, y, w, h] = ["x", "y", "cx", "cy"].map(|k| px(n(&r[k]), n(&b["scale"])));
            if name == "rectToPx" {
                json!({"x":x,"y":y,"w":w,"h":h})
            } else {
                let p = arg(args, 2);
                let [sx, sy] = ["scaleX", "scaleY"].map(|k| p[k].as_f64().unwrap_or(1.));
                let rot = n(&a["rot"]) / 60000.;
                let quarter = sx != sy && (((rot % 180.) + 180.) % 180. - 90.).abs() < 0.5;
                let width = w * if quarter { sy } else { sx };
                let height = h * if quarter { sx } else { sy };
                let left = (x + w / 2.) * sx + n(&p["x"]) - width / 2.;
                let top = (y + h / 2.) * sy + n(&p["y"]) - height / 2.;
                json!({"x":left,"y":top,"w":width,"h":height,"centerX":left+width/2.,"centerY":top+height/2.,"rotationDeg":rot,"flipH":a["flipH"],"flipV":a["flipV"]})
            }
        }
        _ => return None,
    }))
}
