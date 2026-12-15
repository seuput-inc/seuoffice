//! Measured PowerPoint table cell bevel profile, with light directions
//! clockwise from the top. The flood rig is skewed 60 degrees to the left.
use crate::wire::{Host, arg};
use jscompat::{math_cos, math_round};
use serde_json::{Value, json};

fn rgb(hex: &str) -> [f64; 3] {
    [0, 2, 4].map(|i| {
        hex.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map_or(f64::NAN, f64::from)
    })
}
fn scale(rgb: [f64; 3], factor: f64, alpha: &str) -> String {
    let mut result = String::from("#");
    for component in rgb {
        if component.is_nan() {
            result.push_str("NAN");
        } else {
            result.push_str(&format!("{:02X}", math_round(component * factor) as u8));
        }
    }
    result.push_str(alpha);
    result
}
fn amplitude(lit: f64) -> f64 {
    let mut previous = (-1., -0.62);
    for (x, y) in [
        (-0.87, -0.6),
        (-0.5, -0.11),
        (0., 0.),
        (0.5, 0.35),
        (0.87, 1.6),
        (1., 1.7),
    ] {
        let (x0, y0) = previous;
        if lit <= x {
            return y0 + (lit - x0) / (x - x0) * (y - y0);
        }
        previous = (x, y);
    }
    1.7
}
fn build_cell_bevel(face: &str, alpha: &str, width: &Value, preset: &str, dir: &str) -> Value {
    let azimuth = ["t", "tr", "r", "br", "b", "bl", "l", "tl"]
        .iter()
        .position(|d| *d == dir)
        .unwrap_or_default() as f64
        * 45.
        - 60.;
    let flat = matches!(preset, "angle" | "hardEdge" | "slope");
    let mut edges = serde_json::Map::new();
    for (normal, edge) in [(0., "t"), (90., "r"), (180., "b"), (270., "l")] {
        let lit = math_cos((normal - azimuth) * std::f64::consts::PI / 180.);
        let peak = scale(
            rgb(face.trim_start_matches('#')),
            1. + amplitude(lit),
            alpha,
        );
        let mut stops = vec![
            json!({"pos":0,"color":peak}),
            json!({"pos":if flat{0.95}else{0.45},"color":peak}),
        ];
        if !flat {
            stops.push(json!({"pos":0.95,"color":face}));
        }
        stops.push(json!({"pos":1,"color":face}));
        edges.insert(edge.into(), Value::Array(stops));
    }
    json!({"widthPx":width,"edges":edges})
}
pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    if !matches!(name, "bevelFaceColor" | "buildCellBevel") {
        return None;
    }
    let string = |i| arg(args, i).as_str().unwrap_or_default();
    let fill = string(0).replacen('#', "", 1);
    let alpha = if fill.len() == 8 {
        fill.get(6..).unwrap_or_default().to_ascii_uppercase()
    } else {
        String::new()
    };
    let face = scale(rgb(&fill), 0.85, &alpha);
    Some(Ok(if name == "bevelFaceColor" {
        Value::String(face)
    } else {
        build_cell_bevel(&face, &alpha, arg(args, 1), string(2), string(3))
    }))
}
