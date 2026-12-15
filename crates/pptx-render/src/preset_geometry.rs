//! Local pixel geometry using the ECMA-376 presetShapeDefinitions guides.
//! Adjustments use 100000 units per side or 60000 units per degree.
use crate::angles::Circle;
use crate::wire::{Host, answer, arg};
use jscompat::{
    math_atan2 as atan2, math_hypot, math_max as max, math_min as min, math_round, math_tan as tan,
    number_to_string,
};
use libm::{cos, sin};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_1_SQRT_2, PI};
const D2R: f64 = PI / 180.;
fn setting(adjust: &Value, name: &str, default: f64) -> f64 {
    adjust.get(name).and_then(Value::as_f64).unwrap_or(default)
}
fn adj_raw(adjust: &Value, name: &str, default: f64) -> f64 {
    (setting(adjust, name, default) / 100000.).clamp(-2., 2.)
}

fn is_connector(preset: &str) -> bool {
    matches!(preset, "line" | "straightConnector")
        || ["straightConnector", "bentConnector", "curvedConnector"]
            .iter()
            .any(|s| {
                preset
                    .strip_prefix(s)
                    .is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']))
            })
}
fn connector_points(
    preset: &str,
    w: f64,
    h: f64,
    flip_h: bool,
    flip_v: bool,
    adjust: &Value,
) -> Vec<f64> {
    let adj = |name: &str, d: f64| (setting(adjust, name, d * 100000.) / 100000.).clamp(-2., 3.);
    let mut pts = if preset.starts_with("bentConnector") || preset.starts_with("curvedConnector") {
        let n = preset
            .chars()
            .last()
            .and_then(|c| c.to_digit(10))
            .unwrap_or(2);
        let x = w * adj("adj1", if n > 4 { 0.333 } else { 0.5 });
        let y = h * adj("adj2", 0.5);
        match n {
            0..=2 => vec![0., 0., w, 0., w, h],
            3 => vec![0., 0., x, 0., x, h, w, h],
            4 => vec![0., 0., x, 0., x, y, w, y, w, h],
            _ => {
                let x2 = w * adj("adj3", 0.667);
                vec![0., 0., x, 0., x, y, x2, y, x2, h, w, h]
            }
        }
    } else {
        vec![0., 0., w, h]
    };
    for [x, y] in pts.as_chunks_mut::<2>().0 {
        if flip_h {
            *x = w - *x;
        }
        if flip_v {
            *y = h - *y;
        }
    }
    pts
}

fn connector_bezier(points: &[Value]) -> Result<Value, String> {
    if points.len() > 131072 {
        return Err("connector too large".into());
    }
    if points.len() < 6 {
        return Ok(json!([]));
    }
    let mut result = Vec::new();
    let coord = |i| points.get(i).and_then(Value::as_f64).unwrap_or(f64::NAN);
    for i in (2..points.len()).step_by(2) {
        let prev = i.saturating_sub(4);
        let next = if i + 2 < points.len() { i + 2 } else { i };
        let (x, y) = (coord(i), coord(i + 1));
        let (x0, y0) = (coord(i - 2), coord(i - 1));
        result.extend([
            x0 + (x - coord(prev)) / 6.,
            y0 + (y - coord(prev + 1)) / 6.,
            x - (coord(next) - x0) / 6.,
            y - (coord(next + 1) - y0) / 6.,
            x,
            y,
        ]);
    }
    answer(result)
}
pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    let preset = arg(args, 0).as_str().unwrap_or_default();
    let (w, h) = (
        arg(args, 1).as_f64().unwrap_or_default(),
        arg(args, 2).as_f64().unwrap_or_default(),
    );
    let adjust = arg(args, 3);
    Some(match name {
        "isConnectorPreset" => answer(is_connector(preset)),
        "isPillPreset" => answer(matches!(
            preset,
            "flowChartTerminator" | "flowChartAlternateProcess"
        )),
        "connectorPoints" => answer(connector_points(
            preset,
            w,
            h,
            arg(args, 3) == true,
            arg(args, 4) == true,
            arg(args, 5),
        )),
        "connectorBezier" => connector_bezier(arg(args, 0).as_array().map_or(&[], Vec::as_slice)),
        "presetPolygon" | "presetPath" if w <= 0. || h <= 0. => Ok(Value::Null),
        "presetPolygon" => answer(polygon(preset, w, h, adjust, Circle::new(arg(args, 4)))),
        "presetPath" => Ok(path(preset, w, h, adjust)),
        _ => return None,
    })
}
fn star_points(circle: Circle, n: usize, w: f64, h: f64, inner_frac: f64) -> Vec<f64> {
    let (cx, cy) = (w / 2., h / 2.);
    let mut pts = vec![];
    for i in 0..n * 2 {
        let ang = -PI / 2. + i as f64 * PI / n as f64;
        let fr = if i % 2 == 0 {
            1.
        } else {
            min(inner_frac * 2., 1.)
        };
        let [cosine, sine] = circle.point(ang);
        pts.extend([cx + cosine * cx * fr, cy + sine * cy * fr]);
    }
    pts
}
fn gear_points(circle: Circle, teeth: usize, w: f64, h: f64, r: f64) -> Vec<f64> {
    let (cx, cy) = (w / 2., h / 2.);
    let pitch = 360. / teeth as f64;
    let tip = pitch * 0.16;
    let root = pitch * 0.38;
    let mut pts = vec![];
    for i in 0..teeth {
        let c = -90. + i as f64 * pitch;
        for (off, radius) in [(-root, r), (-tip, 1.), (tip, 1.), (root, r)] {
            let a = (c + off) * PI / 180.;
            let [cosine, sine] = circle.point(a);
            pts.extend([cx + cosine * cx * radius, cy + sine * cy * radius]);
        }
    }
    pts
}
fn seal_points(coords: &[u16], w: f64, h: f64) -> Vec<f64> {
    coords
        .iter()
        .enumerate()
        .map(|(i, v)| f64::from(*v) / 21600. * if i % 2 == 0 { w } else { h })
        .collect()
}
fn wedge_callout_polygon(w: f64, h: f64, tip_x: f64, tip_y: f64) -> Vec<f64> {
    let g = min(w, h) * 0.1;
    let nx = (tip_x - w / 2.) / w;
    let ny = (tip_y - h / 2.) / h;
    if ny.abs() >= nx.abs() {
        let bx = tip_x.clamp(2. * g, w - 2. * g);
        if ny >= 0. {
            vec![
                0.,
                0.,
                w,
                0.,
                w,
                h,
                bx + g,
                h,
                tip_x,
                tip_y,
                bx - g,
                h,
                0.,
                h,
            ]
        } else {
            vec![
                0.,
                0.,
                bx - g,
                0.,
                tip_x,
                tip_y,
                bx + g,
                0.,
                w,
                0.,
                w,
                h,
                0.,
                h,
            ]
        }
    } else {
        let by = tip_y.clamp(2. * g, h - 2. * g);
        if nx >= 0. {
            vec![
                0.,
                0.,
                w,
                0.,
                w,
                by - g,
                tip_x,
                tip_y,
                w,
                by + g,
                w,
                h,
                0.,
                h,
            ]
        } else {
            vec![
                0.,
                0.,
                w,
                0.,
                w,
                h,
                0.,
                h,
                0.,
                by + g,
                tip_x,
                tip_y,
                0.,
                by - g,
            ]
        }
    }
}
const IRREGULAR_SEAL_1: &[u16] = &[
    10800, 5800, 14522, 0, 14155, 5325, 18380, 4457, 16702, 7315, 21097, 8137, 17607, 10475, 21600,
    13290, 16837, 12942, 18145, 18095, 14020, 14457, 13247, 19737, 10532, 14935, 8485, 21600, 7715,
    15627, 4762, 17617, 5667, 13937, 135, 14587, 3722, 11775, 0, 8837, 4627, 7992, 2777, 4912,
    7772, 6142, 8485, 1017,
];
const IRREGULAR_SEAL_2: &[u16] = &[
    11462, 4342, 14790, 0, 14525, 5777, 18007, 3172, 16380, 6532, 21600, 6645, 16985, 9402, 18270,
    11290, 16380, 12310, 18877, 15632, 14640, 14350, 14942, 17370, 12180, 15935, 11612, 18842,
    9872, 17370, 8700, 19712, 7527, 18125, 4917, 21600, 4805, 18240, 1285, 17825, 3330, 15370, 0,
    12877, 3935, 11592, 1172, 8270, 5372, 7817, 4502, 3625, 8550, 6382, 9722, 1887,
];

fn polygon(preset: &str, w: f64, h: f64, adjust: &Value, circle: Circle) -> Option<Vec<f64>> {
    let ss = min(w, h);
    let frac_u = |name: &str, d: f64| max(setting(adjust, name, d) / 100000., 0.);
    let frac = |name: &str, d: f64| min(frac_u(name, d), 1.);
    Some(match preset {
        "triangle" => {
            let apex = w * frac("adj", 50000.0);
            vec![apex, 0.0, w, h, 0.0, h]
        }
        "rtTriangle" => {
            vec![0.0, 0.0, w, h, 0.0, h]
        }
        "diamond" | "flowChartDecision" => {
            vec![w / 2.0, 0.0, w, h / 2.0, w / 2.0, h, 0.0, h / 2.0]
        }
        "parallelogram" => {
            let inset = ss * frac("adj", 25000.0);
            vec![inset, 0.0, w, 0.0, w - inset, h, 0.0, h]
        }
        "trapezoid" => {
            let inset = ss * frac("adj", 25000.0);
            vec![inset, 0.0, w - inset, 0.0, w, h, 0.0, h]
        }
        "pentagon" => {
            vec![
                w / 2.0,
                0.0,
                w,
                h * 0.382,
                w * 0.809,
                h,
                w * 0.191,
                h,
                0.0,
                h * 0.382,
            ]
        }
        "hexagon" => {
            let inset = ss * frac("adj", 25000.0);
            vec![
                inset,
                0.0,
                w - inset,
                0.0,
                w,
                h / 2.0,
                w - inset,
                h,
                inset,
                h,
                0.0,
                h / 2.0,
            ]
        }
        "octagon" => {
            let c = ss * frac("adj", 29289.0);
            vec![
                c,
                0.0,
                w - c,
                0.0,
                w,
                c,
                w,
                h - c,
                w - c,
                h,
                c,
                h,
                0.0,
                h - c,
                0.0,
                c,
            ]
        }
        "mathPlus" => {
            let t = ss * frac("adj1", 23520.0);
            let dx = (w * 73490.0) / 200000.0;
            let dy = (h * 73490.0) / 200000.0;
            let hc = w / 2.0;
            let vc = h / 2.0;
            let x1 = hc - dx;
            let x2 = hc - t;
            let x3 = hc + t;
            let x4 = hc + dx;
            let y1 = vc - dy;
            let y2 = vc - t;
            let y3 = vc + t;
            let y4 = vc + dy;
            vec![
                x1, y2, x2, y2, x2, y1, x3, y1, x3, y2, x4, y2, x4, y3, x3, y3, x3, y4, x2, y4, x2,
                y3, x1, y3,
            ]
        }
        "mathNotEqual" => {
            let a1 = min(frac("adj1", 23520.0), 0.5);
            let cr_ang = min(
                max(setting(adjust, "adj2", 6600000.0), 4200000.0),
                6600000.0,
            );
            let a3 = min(frac("adj3", 11760.0), 1.0 - 2.0 * a1);
            let dy1 = h * a1;
            let dy2 = (h * a3) / 2.0;
            let dx1 = (w * 73490.0) / 200000.0;
            let hc = w / 2.0;
            let vc = h / 2.0;
            let hd2 = h / 2.0;
            let x1 = hc - dx1;
            let x8 = hc + dx1;
            let y2 = vc - dy2;
            let y3 = vc + dy2;
            let y1 = y2 - dy1;
            let y4 = y3 + dy1;
            let cadj2 = (cr_ang - 5400000.0) / 60000.0;
            let xadj2 = hd2 * tan(cadj2 * D2R);
            let len = math_hypot(&[xadj2, hd2]);
            let bhw = (len * dy1) / hd2;
            let x7 = hc + xadj2 - bhw / 2.0;
            let x6 = x7 - (xadj2 * y1) / hd2;
            let x5 = x7 - (xadj2 * y2) / hd2;
            let x4 = x7 - (xadj2 * y3) / hd2;
            let x3 = x7 - (xadj2 * y4) / hd2;
            let rx6 = x6 + bhw;
            let rx5 = x5 + bhw;
            let rx4 = x4 + bhw;
            let rx3 = x3 + bhw;
            let rx7 = x7 + bhw;
            let dx7 = (dy1 * hd2) / len;
            let dy3 = (dy1 * xadj2) / len;
            let rx = if cadj2 > 0.0 { x7 + dx7 } else { rx7 };
            let lx = if cadj2 > 0.0 { x7 } else { rx7 - dx7 };
            let ry = if cadj2 > 0.0 { dy3 } else { 0.0 };
            let ly = if cadj2 > 0.0 { 0.0 } else { -dy3 };
            let dlx = w - rx;
            let drx = w - lx;
            let dly = h - ry;
            let dry = h - ly;
            vec![
                x1, y1, x6, y1, lx, ly, rx, ry, rx6, y1, x8, y1, x8, y2, rx5, y2, rx4, y3, x8, y3,
                x8, y4, rx3, y4, drx, dry, dlx, dly, x3, y4, x1, y4, x1, y3, x4, y3, x5, y2, x1,
                y2,
            ]
        }
        "plus" => {
            let a = ss * frac("adj", 25000.0);
            let x1 = a;
            let x2 = w - a;
            let y1 = a;
            let y2 = h - a;
            vec![
                x1, 0.0, x2, 0.0, x2, y1, w, y1, w, y2, x2, y2, x2, h, x1, h, x1, y2, 0.0, y2, 0.0,
                y1, x1, y1,
            ]
        }
        "rightArrow" => {
            let thick = h * frac("adj1", 50000.0);
            let head = min(w, ss * frac("adj2", 50000.0));
            let y1 = (h - thick) / 2.0;
            let y2 = (h + thick) / 2.0;
            let xh = w - head;
            vec![0.0, y1, xh, y1, xh, 0.0, w, h / 2.0, xh, h, xh, y2, 0.0, y2]
        }
        "notchedRightArrow" => {
            let thick = h * frac("adj1", 50000.0);
            let head = min(w, ss * frac("adj2", 50000.0));
            let y1 = (h - thick) / 2.0;
            let y2 = (h + thick) / 2.0;
            let xh = w - head;
            let notch = (head * thick) / h;
            vec![
                0.0,
                y1,
                xh,
                y1,
                xh,
                0.0,
                w,
                h / 2.0,
                xh,
                h,
                xh,
                y2,
                0.0,
                y2,
                notch,
                h / 2.0,
            ]
        }
        "leftArrow" => {
            let thick = h * frac("adj1", 50000.0);
            let head = min(w, ss * frac("adj2", 50000.0));
            let y1 = (h - thick) / 2.0;
            let y2 = (h + thick) / 2.0;
            vec![
                w,
                y1,
                head,
                y1,
                head,
                0.0,
                0.0,
                h / 2.0,
                head,
                h,
                head,
                y2,
                w,
                y2,
            ]
        }
        "upArrow" => {
            let thick = w * frac("adj1", 50000.0);
            let head = min(h, ss * frac("adj2", 50000.0));
            let x1 = (w - thick) / 2.0;
            let x2 = (w + thick) / 2.0;
            vec![
                x1,
                h,
                x1,
                head,
                0.0,
                head,
                w / 2.0,
                0.0,
                w,
                head,
                x2,
                head,
                x2,
                h,
            ]
        }
        "downArrow" => {
            let thick = w * frac("adj1", 50000.0);
            let head = min(h, ss * frac("adj2", 50000.0));
            let x1 = (w - thick) / 2.0;
            let x2 = (w + thick) / 2.0;
            let yh = h - head;
            vec![x1, 0.0, x1, yh, 0.0, yh, w / 2.0, h, w, yh, x2, yh, x2, 0.0]
        }
        "upArrowCallout" | "downArrowCallout" => {
            let a2 = min(frac_u("adj2", 25000.0), (0.5 * w) / ss);
            let a1 = min(frac_u("adj1", 25000.0), a2 * 2.0);
            let a3 = min(frac_u("adj3", 25000.0), h / ss);
            let a4 = min(frac_u("adj4", 64977.0), 1.0 - (a3 * ss) / h);
            let head_half = ss * a2;
            let shaft_half = (ss * a1) / 2.0;
            let x1 = w / 2.0 - head_half;
            let x2 = w / 2.0 - shaft_half;
            let x3 = w / 2.0 + shaft_half;
            let x4 = w / 2.0 + head_half;
            if preset == "upArrowCallout" {
                let y1 = ss * a3;
                let y2 = h - h * a4;
                return Some(vec![
                    0.0,
                    y2,
                    x2,
                    y2,
                    x2,
                    y1,
                    x1,
                    y1,
                    w / 2.0,
                    0.0,
                    x4,
                    y1,
                    x3,
                    y1,
                    x3,
                    y2,
                    w,
                    y2,
                    w,
                    h,
                    0.0,
                    h,
                ]);
            }
            let y1 = h - ss * a3;
            let y2 = h * a4;
            vec![
                0.0,
                y2,
                x2,
                y2,
                x2,
                y1,
                x1,
                y1,
                w / 2.0,
                h,
                x4,
                y1,
                x3,
                y1,
                x3,
                y2,
                w,
                y2,
                w,
                0.0,
                0.0,
                0.0,
            ]
        }
        "leftArrowCallout" | "rightArrowCallout" => {
            let a2 = min(frac_u("adj2", 25000.0), (0.5 * h) / ss);
            let a1 = min(frac_u("adj1", 25000.0), a2 * 2.0);
            let a3 = min(frac_u("adj3", 25000.0), w / ss);
            let a4 = min(frac_u("adj4", 64977.0), 1.0 - (a3 * ss) / w);
            let head_half = ss * a2;
            let shaft_half = (ss * a1) / 2.0;
            let y1 = h / 2.0 - head_half;
            let y2 = h / 2.0 - shaft_half;
            let y3 = h / 2.0 + shaft_half;
            let y4 = h / 2.0 + head_half;
            if preset == "leftArrowCallout" {
                let x1 = ss * a3;
                let x2 = w - w * a4;
                return Some(vec![
                    x2,
                    0.0,
                    x2,
                    y2,
                    x1,
                    y2,
                    x1,
                    y1,
                    0.0,
                    h / 2.0,
                    x1,
                    y4,
                    x1,
                    y3,
                    x2,
                    y3,
                    x2,
                    h,
                    w,
                    h,
                    w,
                    0.0,
                ]);
            }
            let x1 = w - ss * a3;
            let x2 = w * a4;
            vec![
                x2,
                0.0,
                x2,
                y2,
                x1,
                y2,
                x1,
                y1,
                w,
                h / 2.0,
                x1,
                y4,
                x1,
                y3,
                x2,
                y3,
                x2,
                h,
                0.0,
                h,
                0.0,
                0.0,
            ]
        }
        "leftRightArrow" => {
            let thick = h * frac("adj1", 50000.0);
            let head = min(w / 2.0, ss * frac("adj2", 50000.0));
            let y1 = (h - thick) / 2.0;
            let y2 = (h + thick) / 2.0;
            vec![
                0.0,
                h / 2.0,
                head,
                0.0,
                head,
                y1,
                w - head,
                y1,
                w - head,
                0.0,
                w,
                h / 2.0,
                w - head,
                h,
                w - head,
                y2,
                head,
                y2,
                head,
                h,
            ]
        }
        "upDownArrow" => {
            let thick = w * frac("adj1", 50000.0);
            let head = min(h / 2.0, ss * frac("adj2", 50000.0));
            let x1 = (w - thick) / 2.0;
            let x2 = (w + thick) / 2.0;
            vec![
                w / 2.0,
                0.0,
                w,
                head,
                x2,
                head,
                x2,
                h - head,
                w,
                h - head,
                w / 2.0,
                h,
                0.0,
                h - head,
                x1,
                h - head,
                x1,
                head,
                0.0,
                head,
            ]
        }
        "chevron" => {
            let d = ss * frac("adj", 50000.0);
            vec![
                0.0,
                0.0,
                w - d,
                0.0,
                w,
                h / 2.0,
                w - d,
                h,
                0.0,
                h,
                d,
                h / 2.0,
            ]
        }
        "homePlate" => {
            let d = ss * frac("adj", 50000.0);
            vec![0.0, 0.0, w - d, 0.0, w, h / 2.0, w - d, h, 0.0, h]
        }
        "snip1Rect" => {
            let a = ss * frac("adj", 16667.0);
            vec![0.0, 0.0, w - a, 0.0, w, a, w, h, 0.0, h]
        }
        "snip2SameRect" => {
            let a1 = ss * frac("adj1", 16667.0);
            let a2 = ss * frac("adj2", 0.0);
            vec![
                a1,
                0.0,
                w - a1,
                0.0,
                w,
                a1,
                w,
                h - a2,
                w - a2,
                h,
                a2,
                h,
                0.0,
                h - a2,
                0.0,
                a1,
            ]
        }
        "snip2DiagRect" => {
            let a1 = ss * frac("adj1", 0.0);
            let a2 = ss * frac("adj2", 16667.0);
            vec![
                a1,
                0.0,
                w - a2,
                0.0,
                w,
                a2,
                w,
                h - a1,
                w - a1,
                h,
                a2,
                h,
                0.0,
                h - a2,
                0.0,
                a1,
            ]
        }
        "halfFrame" => {
            let y1 = ss * frac("adj1", 33333.0);
            let x1 = ss * frac("adj2", 33333.0);
            let x2 = max(w - (y1 * w) / h, x1);
            let y2 = max(h - (x1 * h) / w, y1);
            vec![0.0, 0.0, w, 0.0, x2, y1, x1, y1, x1, y2, 0.0, h]
        }
        "corner" => {
            let y1 = ss * frac("adj1", 50000.0);
            let x1 = ss * frac("adj2", 50000.0);
            vec![0.0, 0.0, x1, 0.0, x1, h - y1, w, h - y1, w, h, 0.0, h]
        }
        "diagStripe" => {
            let a = frac("adj", 50000.0);
            vec![0.0, h * a, w * a, 0.0, w, 0.0, 0.0, h]
        }
        "lightningBolt" => seal_points(
            &[
                8472, 0, 12860, 6672, 11050, 6672, 16577, 12007, 14767, 12007, 21600, 21600, 10800,
                14387, 12377, 14387, 5333, 6667, 7778, 6667,
            ],
            w,
            h,
        ),
        "flowChartPreparation" => {
            vec![
                w * 0.2,
                0.0,
                w * 0.8,
                0.0,
                w,
                h / 2.0,
                w * 0.8,
                h,
                w * 0.2,
                h,
                0.0,
                h / 2.0,
            ]
        }
        "flowChartManualInput" => {
            vec![0.0, h / 5.0, w, 0.0, w, h, 0.0, h]
        }
        "flowChartManualOperation" => {
            vec![0.0, 0.0, w, 0.0, w * 0.8, h, w * 0.2, h]
        }
        "flowChartOffpageConnector" => {
            vec![0.0, 0.0, w, 0.0, w, h * 0.8, w / 2.0, h, 0.0, h * 0.8]
        }
        "flowChartExtract" => {
            vec![w / 2.0, 0.0, w, h, 0.0, h]
        }
        "flowChartMerge" => {
            vec![0.0, 0.0, w, 0.0, w / 2.0, h]
        }
        "flowChartCollate" => {
            vec![
                0.0,
                0.0,
                w,
                0.0,
                w / 2.0,
                h / 2.0,
                w,
                h,
                0.0,
                h,
                w / 2.0,
                h / 2.0,
            ]
        }
        "gear6" => {
            let depth = min(frac("adj1", 15000.0) * 2.0, 0.6);
            gear_points(circle, 6, w, h, 1.0 - depth)
        }
        "gear9" => {
            let depth = min(frac("adj1", 10000.0) * 2.0, 0.6);
            gear_points(circle, 9, w, h, 1.0 - depth)
        }
        "quadArrow" => {
            let sw2 = (ss * frac("adj1", 22500.0)) / 2.0;
            let hw = ss * frac("adj2", 22500.0);
            let hl = ss * frac("adj3", 22500.0);
            let cx = w / 2.0;
            let cy = h / 2.0;
            vec![
                cx,
                0.0,
                cx + hw,
                hl,
                cx + sw2,
                hl,
                cx + sw2,
                cy - sw2,
                w - hl,
                cy - sw2,
                w - hl,
                cy - hw,
                w,
                cy,
                w - hl,
                cy + hw,
                w - hl,
                cy + sw2,
                cx + sw2,
                cy + sw2,
                cx + sw2,
                h - hl,
                cx + hw,
                h - hl,
                cx,
                h,
                cx - hw,
                h - hl,
                cx - sw2,
                h - hl,
                cx - sw2,
                cy + sw2,
                hl,
                cy + sw2,
                hl,
                cy + hw,
                0.0,
                cy,
                hl,
                cy - hw,
                hl,
                cy - sw2,
                cx - sw2,
                cy - sw2,
                cx - sw2,
                hl,
                cx - hw,
                hl,
            ]
        }
        "bentArrow" => {
            let t = ss * frac("adj1", 25000.0);
            let hw = ss * frac("adj2", 25000.0);
            let hl = ss * frac("adj3", 25000.0);
            let yc = max(hw, t / 2.0);
            vec![
                0.0,
                h,
                0.0,
                yc - t / 2.0,
                w - hl,
                yc - t / 2.0,
                w - hl,
                yc - hw,
                w,
                yc,
                w - hl,
                yc + hw,
                w - hl,
                yc + t / 2.0,
                t,
                yc + t / 2.0,
                t,
                h,
            ]
        }
        "wedgeRectCallout" => {
            let tip_x = w / 2.0 + w * adj_raw(adjust, "adj1", -20833.0);
            let tip_y = h / 2.0 + h * adj_raw(adjust, "adj2", 62500.0);
            wedge_callout_polygon(w, h, tip_x, tip_y)
        }
        "irregularSeal1" => seal_points(IRREGULAR_SEAL_1, w, h),
        "irregularSeal2" => seal_points(IRREGULAR_SEAL_2, w, h),
        "star4" => star_points(circle, 4, w, h, frac("adj", 12500.0)),
        "star5" => star_points(circle, 5, w, h, frac("adj", 19098.0)),
        "star6" => star_points(circle, 6, w, h, frac("adj", 28868.0)),
        "star7" => star_points(circle, 7, w, h, frac("adj", 34601.0)),
        "star8" => star_points(circle, 8, w, h, frac("adj", 37500.0)),
        "star10" => star_points(circle, 10, w, h, frac("adj", 42533.0)),
        "star12" => star_points(circle, 12, w, h, frac("adj", 37500.0)),
        "star16" => star_points(circle, 16, w, h, frac("adj", 37500.0)),
        "star24" => star_points(circle, 24, w, h, frac("adj", 37500.0)),
        "star32" => star_points(circle, 32, w, h, frac("adj", 37500.0)),
        _ => return None,
    })
}

#[derive(Default)]
struct Path(String);
impl Path {
    fn command(&mut self, cmd: char, values: &[f64]) -> &mut Self {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        self.0.push(cmd);
        for v in values {
            self.0.push(' ');
            self.0
                .push_str(&number_to_string(math_round(v * 100.) / 100.));
        }
        self
    }
    fn m(&mut self, x: f64, y: f64) -> &mut Self {
        self.command('M', &[x, y])
    }
    fn l(&mut self, x: f64, y: f64) -> &mut Self {
        self.command('L', &[x, y])
    }
    fn q(&mut self, x1: f64, y1: f64, x: f64, y: f64) -> &mut Self {
        self.command('Q', &[x1, y1, x, y])
    }
    fn c(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) -> &mut Self {
        self.command('C', &[x1, y1, x2, y2, x, y])
    }
    fn z(&mut self) -> &mut Self {
        self.command('Z', &[])
    }
    fn d(&mut self) -> String {
        std::mem::take(&mut self.0)
    }
    // Split the parametric ellipse into cubics of at most a quarter turn.
    // A malformed adjustment must never expand into unbounded commands.
    #[allow(clippy::too_many_arguments)]
    fn arc(
        &mut self,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        start: f64,
        sweep: f64,
        motion: char,
    ) -> &mut Self {
        let st = start * D2R;
        let sw = sweep * D2R;
        if matches!(motion, 'M' | 'L') {
            self.command(motion, &[cx + rx * cos(st), cy + ry * sin(st)]);
        }
        if sw == 0. {
            return self;
        }
        let segs = ((sw.abs() / (PI / 2.)).ceil() as usize).clamp(1, 64);
        let da = sw / segs as f64;
        let k = (4. / 3.) * tan(da / 4.);
        for i in 0..segs {
            let a1 = st + i as f64 * da;
            let a2 = a1 + da;
            let x1 = cx + rx * cos(a1);
            let y1 = cy + ry * sin(a1);
            let x2 = cx + rx * cos(a2);
            let y2 = cy + ry * sin(a2);
            self.c(
                x1 - k * rx * sin(a1),
                y1 + k * ry * cos(a1),
                x2 + k * rx * sin(a2),
                y2 - k * ry * cos(a2),
                x2,
                y2,
            );
        }
        self
    }
    fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, ccw: bool) {
        self.arc(cx, cy, rx, ry, 0., if ccw { -360. } else { 360. }, 'M')
            .z();
    }
}
fn mixed_corner_rect(
    w: f64,
    h: f64,
    [tl, tr, br, bl]: [f64; 4],
    [ktl, ktr, kbr, kbl]: [&str; 4],
) -> String {
    let mut b = Path::default();
    b.m(tl, 0.).l(w - tr, 0.);
    if ktr == "round" {
        b.arc(w - tr, tr, tr, tr, 270., 90., ' ');
    } else if ktr == "snip" {
        b.l(w, tr);
    }
    b.l(w, h - br);
    if kbr == "round" {
        b.arc(w - br, h - br, br, br, 0., 90., ' ');
    } else if kbr == "snip" {
        b.l(w - br, h);
    }
    b.l(bl, h);
    if kbl == "round" {
        b.arc(bl, h - bl, bl, bl, 90., 90., ' ');
    } else if kbl == "snip" {
        b.l(0., h - bl);
    }
    b.l(0., tl);
    if ktl == "round" {
        b.arc(tl, tl, tl, tl, 180., 90., ' ');
    } else if ktl == "snip" {
        b.l(tl, 0.);
    }
    b.z().d()
}
fn cloud_blob(w: f64, h: f64) -> Path {
    let mut b = Path::default();
    b.m(0.2 * w, 0.85 * h);
    b.c(0.06 * w, 0.86 * h, 0.0 * w, 0.72 * h, 0.02 * w, 0.59 * h);
    b.c(0.03 * w, 0.47 * h, 0.11 * w, 0.39 * h, 0.2 * w, 0.42 * h);
    b.c(0.19 * w, 0.26 * h, 0.29 * w, 0.14 * h, 0.4 * w, 0.2 * h);
    b.c(0.45 * w, 0.07 * h, 0.6 * w, 0.04 * h, 0.67 * w, 0.14 * h);
    b.c(0.76 * w, 0.04 * h, 0.91 * w, 0.1 * h, 0.92 * w, 0.26 * h);
    b.c(0.99 * w, 0.31 * h, 1.0 * w, 0.46 * h, 0.97 * w, 0.56 * h);
    b.c(1.0 * w, 0.69 * h, 0.94 * w, 0.81 * h, 0.85 * w, 0.82 * h);
    b.c(0.83 * w, 0.94 * h, 0.72 * w, 0.98 * h, 0.65 * w, 0.91 * h);
    b.c(0.58 * w, 1.0 * h, 0.45 * w, 1.0 * h, 0.39 * w, 0.91 * h);
    b.c(0.33 * w, 0.98 * h, 0.23 * w, 0.95 * h, 0.2 * w, 0.85 * h);

    b.z();
    b
}
fn append_wedge_tail(b: &mut Path, w: f64, h: f64, tip_x: f64, tip_y: f64) {
    let g = min(w, h) * 0.1;
    let nx = (tip_x - w / 2.) / w;
    let ny = (tip_y - h / 2.) / h;
    if ny.abs() >= nx.abs() {
        let bx = tip_x.clamp(2. * g, w - 2. * g);
        let ey = if ny >= 0. { h } else { 0. };
        b.m(bx - g, ey).l(tip_x, tip_y).l(bx + g, ey).z();
    } else {
        let by = tip_y.clamp(2. * g, h - 2. * g);
        let ex = if nx >= 0. { w } else { 0. };
        b.m(ex, by - g).l(tip_x, tip_y).l(ex, by + g).z();
    }
}
fn path(preset: &str, w: f64, h: f64, adjust: &Value) -> Value {
    let (cx, cy, ss) = (w / 2., h / 2., min(w, h));
    let frac = |name: &str, d: f64| (setting(adjust, name, d) / 100000.).clamp(0., 1.);
    let ang = |name: &str, d: f64| setting(adjust, name, d) / 60000.;
    let sweep_cw = |a1: f64, a2: f64, d: f64| {
        let sw = (((a2 - a1) % 360.) + 360.) % 360.;
        if sw == 0. { d } else { sw }
    };
    match preset {
        "arc" => {
            let a1 = ang("adj1", 16200000.0);
            let a2 = ang("adj2", 0.0);
            let sw = sweep_cw(a1, a2, 90.0);
            let mut fill = Path::default();
            fill.m(cx, cy);
            fill.arc(cx, cy, cx, cy, a1, sw, 'L').z();
            let mut stroke = Path::default();
            stroke.arc(cx, cy, cx, cy, a1, sw, 'M');
            json!({ "fillPath": fill.d(), "strokePath": stroke.d() })
        }
        "chord" => {
            let a1 = ang("adj1", 2700000.0);
            let a2 = ang("adj2", 16200000.0);
            json!({ "path": Path::default().arc(cx, cy, cx, cy, a1, sweep_cw(a1, a2,180.0), 'M').z().d(), })
        }
        "pie" => {
            let a1 = ang("adj1", 0.0);
            let a2 = ang("adj2", 16200000.0);
            json!({ "path": Path::default().m(cx, cy).arc(cx, cy, cx, cy, a1, sweep_cw(a1, a2,270.0), 'L').z().d(), })
        }
        "blockArc" => {
            let a1 = ang("adj1", 10800000.0);
            let a2 = ang("adj2", 0.0);
            let sw = sweep_cw(a1, a2, 180.0);
            let t = ss * frac("adj3", 25000.0);
            let rx_i = max(cx - t, 0.0);
            let ry_i = max(cy - t, 0.0);
            let mut b = Path::default();
            b.arc(cx, cy, cx, cy, a1, sw, 'M');
            b.arc(cx, cy, rx_i, ry_i, a1 + sw, -sw, 'L').z();
            json!({ "path": b.d() })
        }
        "circularArrow" | "leftCircularArrow" => {
            let left = preset == "leftCircularArrow";
            let t = ss * frac("adj1", 12500.0);
            let head_span = min(ang("adj2", 1142319.0), 90.0);
            let end = ang("adj3", if left { 1142319.0 } else { 20457681.0 });
            let start = ang("adj4", 10800000.0);
            let head_r = max(ss * frac("adj5", 12500.0), t * 0.75);
            let rx_o = max(cx - head_r, 0.0);
            let ry_o = max(cy - head_r, 0.0);
            let rx_i = max(rx_o - t, 0.0);
            let ry_i = max(ry_o - t, 0.0);
            let rx_m = (rx_o + rx_i) / 2.0;
            let ry_m = (ry_o + ry_i) / 2.0;
            let total = if left {
                -sweep_cw(end, start, 250.0)
            } else {
                sweep_cw(start, end, 250.0)
            };
            let head_ang = if left { -head_span } else { head_span };
            let sweep = total - head_ang;
            let body_end = start + sweep;
            let pt =
                |deg: f64, rx: f64, ry: f64| [cx + rx * cos(deg * D2R), cy + ry * sin(deg * D2R)];
            let mut b = Path::default();
            b.arc(cx, cy, rx_o, ry_o, start, sweep, 'M');
            let [hx1, hy1] = pt(body_end, rx_m + head_r, ry_m + head_r);
            let [tx, ty] = pt(body_end + head_ang, rx_m, ry_m);
            let [hx2, hy2] = pt(body_end, max(rx_m - head_r, 0.0), max(ry_m - head_r, 0.0));
            b.l(hx1, hy1).l(tx, ty).l(hx2, hy2);
            b.arc(cx, cy, rx_i, ry_i, body_end, -sweep, 'L').z();
            json!({ "path": b.d() })
        }
        "donut" => {
            let t = ss * frac("adj", 25000.0);
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            b.ellipse(cx, cy, max(cx - t, 0.0), max(cy - t, 0.0), true);
            json!({ "path": b.d() })
        }
        "frame" => {
            let t = ss * frac("adj1", 12500.0);
            let mut b = Path::default();
            b.m(0.0, 0.0).l(w, 0.0).l(w, h).l(0.0, h).z();
            b.m(t, t).l(t, h - t).l(w - t, h - t).l(w - t, t).z();
            json!({ "path": b.d() })
        }
        "round1Rect" => {
            let r = ss * frac("adj", 16667.0);
            json!({ "path": mixed_corner_rect(w, h, [0.0, r, 0.0, 0.0], ["none", "round", "none", "none"]) })
        }
        "round2SameRect" => {
            let r1 = ss * frac("adj1", 16667.0);
            let r2 = ss * frac("adj2", 0.0);
            json!({ "path": mixed_corner_rect(w, h, [r1, r1, r2, r2], ["round", "round", "round", "round"]) })
        }
        "round2DiagRect" => {
            let r1 = ss * frac("adj1", 16667.0);
            let r2 = ss * frac("adj2", 0.0);
            json!({ "path": mixed_corner_rect(w, h, [r1, r2, r1, r2], ["round", "round", "round", "round"]) })
        }
        "snipRoundRect" => {
            let r1 = ss * frac("adj1", 16667.0);
            let r2 = ss * frac("adj2", 16667.0);
            json!({ "path": mixed_corner_rect(w, h, [r1, r2, 0.0, 0.0], ["round", "snip", "none", "none"]) })
        }
        "mathEqual" => {
            let a1 = min(frac("adj1", 23520.0), 0.36745);
            let a2 = min(frac("adj2", 11760.0), 1.0 - 2.0 * a1);
            let dy1 = h * a1;
            let dy2 = (h * a2) / 2.0;
            let dx1 = (w * 73490.0) / 200000.0;
            let x1 = cx - dx1;
            let x2 = cx + dx1;
            let y2 = cy - dy2;
            let y3 = cy + dy2;
            let y1 = y2 - dy1;
            let y4 = y3 + dy1;
            let mut b = Path::default();
            b.m(x1, y1).l(x2, y1).l(x2, y2).l(x1, y2).z();
            b.m(x1, y3).l(x2, y3).l(x2, y4).l(x1, y4).z();
            json!({ "path": b.d() })
        }
        "funnel" => {
            let d = ss / 20.0;
            let hd4 = h / 4.0;
            let rw3 = cx / 4.0;
            let rh3 = hd4 / 4.0;
            let par = |deg: f64| atan2(cx * sin(deg * D2R), hd4 * cos(deg * D2R)) / D2R;
            let da = atan2(hd4 * sin(8.0 * D2R), cx * cos(8.0 * D2R)) / D2R;
            let t0 = par(180.0 - da);
            let t3 = par(da);
            let mut b = Path::default();
            b.arc(cx, hd4, cx, hd4, t0, t3 + 360.0 - t0, 'M');
            b.arc(cx, h - rh3, rw3, rh3, t3, par(180.0 - da) - t3, 'L')
                .z();
            b.arc(
                cx,
                hd4,
                max(cx - d, 0.0),
                max(hd4 - d, 0.0),
                180.0,
                -360.0,
                'M',
            )
            .z();
            json!({ "path": b.d() })
        }
        "heart" => {
            let mut b = Path::default();
            b.m(0.5 * w, 0.3 * h);
            b.c(0.5 * w, 0.12 * h, 0.36 * w, 0.01 * h, 0.22 * w, 0.01 * h);
            b.c(0.06 * w, 0.01 * h, 0.0, 0.15 * h, 0.0, 0.28 * h);
            b.c(0.0, 0.5 * h, 0.2 * w, 0.65 * h, 0.5 * w, h);
            b.c(0.8 * w, 0.65 * h, w, 0.5 * h, w, 0.28 * h);
            b.c(w, 0.15 * h, 0.94 * w, 0.01 * h, 0.78 * w, 0.01 * h);
            b.c(0.64 * w, 0.01 * h, 0.5 * w, 0.12 * h, 0.5 * w, 0.3 * h);
            json!({ "path": b.z().d() })
        }
        "moon" => {
            let g = frac("adj", 50000.0);
            let mut b = Path::default();
            b.arc(w, cy, w, cy, 270.0, -180.0, 'M');
            b.arc(w, cy, w * (1.0 - g), cy, 90.0, 180.0, ' ');
            json!({ "path": b.z().d() })
        }
        "sun" => {
            let g = frac("adj", 25000.0);
            let rx = w * g;
            let ry = h * g;
            let mut b = Path::default();
            for i in 0..8 {
                let k = i as f64;
                let a = k * 45.0 * D2R;
                let tip_x = cx + cx * cos(a);
                let tip_y = cy + cy * sin(a);
                let br = 1.35;
                let a1 = a - 12.0 * D2R;
                let a2 = a + 12.0 * D2R;
                b.m(cx + rx * br * cos(a1), cy + ry * br * sin(a1))
                    .l(tip_x, tip_y)
                    .l(cx + rx * br * cos(a2), cy + ry * br * sin(a2))
                    .z();
            }
            b.ellipse(cx, cy, rx, ry, false);
            json!({ "path": b.d() })
        }
        "cloud" => {
            json!({ "path": cloud_blob(w, h).d() })
        }
        "cloudCallout" => {
            let tip_x = cx + w * adj_raw(adjust, "adj1", -20833.0);
            let tip_y = cy + h * adj_raw(adjust, "adj2", 62500.0);
            let mut b = cloud_blob(w, h);
            for [t, r] in [[0.72, 0.075], [0.92, 0.045]] {
                b.ellipse(
                    cx + (tip_x - cx) * t,
                    cy + (tip_y - cy) * t,
                    ss * r,
                    ss * r,
                    false,
                );
            }
            json!({ "path": b.d() })
        }
        "teardrop" => {
            let a = min(max((setting(adjust, "adj", 100000.0)) / 100000.0, 0.0), 2.0);
            let tip_x = cx + cx * a;
            let tip_y = cy - cy * a;
            let mut b = Path::default();
            b.arc(cx, cy, cx, cy, 0.0, 270.0, 'M');
            b.q(cx + (tip_x - cx) / 2.0, tip_y, tip_x, tip_y)
                .q(w, (tip_y + cy) / 2.0, w, cy);
            json!({ "path": b.z().d() })
        }
        "plaque" => {
            let r = ss * frac("adj", 16667.0);
            let mut b = Path::default();
            b.m(r, 0.0).l(w - r, 0.0);
            b.arc(w, 0.0, r, r, 180.0, -90.0, ' ').l(w, h - r);
            b.arc(w, h, r, r, 270.0, -90.0, ' ').l(r, h);
            b.arc(0.0, h, r, r, 0.0, -90.0, ' ').l(0.0, r);
            b.arc(0.0, 0.0, r, r, 90.0, -90.0, ' ');
            json!({ "path": b.z().d() })
        }
        "cube" => {
            let d = ss * frac("adj", 25000.0);
            let path = Path::default()
                .m(0.0, d)
                .l(d, 0.0)
                .l(w, 0.0)
                .l(w, h - d)
                .l(w - d, h)
                .l(0.0, h)
                .z()
                .d();
            let inner = Path::default()
                .m(0.0, d)
                .l(w - d, d)
                .l(w, 0.0)
                .m(w - d, d)
                .l(w - d, h)
                .d();
            json!({ "path":path, "strokePath": inner })
        }
        "can" => {
            let ry = (h * frac("adj", 25000.0)) / 2.0;
            let mut b = Path::default();
            b.m(0.0, ry).l(0.0, h - ry);
            b.arc(cx, h - ry, cx, ry, 180.0, -180.0, ' ').l(w, ry);
            b.arc(cx, ry, cx, ry, 0.0, -180.0, ' ').z();
            let rim = Path::default().arc(cx, ry, cx, ry, 180.0, -180.0, 'M').d();
            json!({ "path": b.d(), "strokePath": rim })
        }
        "flowChartMagneticDisk" => {
            let ry = h / 6.0;
            let mut b = Path::default();
            b.m(0.0, ry).l(0.0, h - ry);
            b.arc(cx, h - ry, cx, ry, 180.0, -180.0, ' ').l(w, ry);
            b.arc(cx, ry, cx, ry, 0.0, -180.0, ' ').z();
            let rim = Path::default().arc(cx, ry, cx, ry, 180.0, -180.0, 'M').d();
            json!({ "path": b.d(), "strokePath": rim })
        }
        "flowChartMagneticDrum" => {
            let rx = w / 6.0;
            let mut b = Path::default();
            b.arc(w - rx, cy, rx, cy, 270.0, 180.0, 'M').l(rx, h);
            b.arc(rx, cy, rx, cy, 90.0, 180.0, ' ').z();
            let rim = Path::default()
                .arc(w - rx, cy, rx, cy, 270.0, -180.0, 'M')
                .d();
            json!({ "path": b.d(), "strokePath": rim })
        }
        "bevel" => {
            let t = ss * frac("adj", 12500.0);
            let path = Path::default()
                .m(0.0, 0.0)
                .l(w, 0.0)
                .l(w, h)
                .l(0.0, h)
                .z()
                .d();
            let mut inner = Path::default();
            inner
                .m(t, t)
                .l(w - t, t)
                .l(w - t, h - t)
                .l(t, h - t)
                .z()
                .m(0.0, 0.0)
                .l(t, t)
                .m(w, 0.0)
                .l(w - t, t)
                .m(w, h)
                .l(w - t, h - t)
                .m(0.0, h)
                .l(t, h - t);
            json!({ "path":path, "strokePath": inner.d() })
        }
        "foldedCorner" => {
            let f = ss * frac("adj", 16667.0);
            let path = Path::default()
                .m(0.0, 0.0)
                .l(w, 0.0)
                .l(w, h - f)
                .l(w - f, h)
                .l(0.0, h)
                .z()
                .d();
            let fold = Path::default()
                .m(w - f, h)
                .l(w - 0.8 * f, h - 0.8 * f)
                .l(w, h - f)
                .d();
            json!({ "path":path, "strokePath": fold })
        }
        "smileyFace" => {
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            let g = adj_raw(adjust, "adj", 4653.0);
            let mut face = Path::default();
            face.ellipse(0.35 * w, 0.37 * h, 0.05 * w, 0.05 * h, false);
            face.ellipse(0.65 * w, 0.37 * h, 0.05 * w, 0.05 * h, false);
            face.m(0.3 * w, 0.67 * h).q(
                cx,
                h * min(max(0.67 + 4.0 * g, 0.4), 0.95),
                0.7 * w,
                0.67 * h,
            );
            json!({ "path": b.d(), "strokePath": face.d() })
        }
        "noSmoking" => {
            let t = ss * frac("adj", 18750.0);
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            let rx_i = max(cx - t, 0.0);
            let ry_i = max(cy - t, 0.0);
            b.ellipse(cx, cy, rx_i, ry_i, true);
            let p1x = cx + rx_i * cos(225.0 * D2R);
            let p1y = cy + ry_i * sin(225.0 * D2R);
            let p2x = cx + rx_i * cos(45.0 * D2R);
            let p2y = cy + ry_i * sin(45.0 * D2R);
            let len = math_hypot(&[p2x - p1x, p2y - p1y]);
            let len = if len == 0. { 1. } else { len };
            let nx = (-(p2y - p1y) / len) * (t / 2.0);
            let ny = ((p2x - p1x) / len) * (t / 2.0);
            b.m(p1x + nx, p1y + ny)
                .l(p2x + nx, p2y + ny)
                .l(p2x - nx, p2y - ny)
                .l(p1x - nx, p1y - ny)
                .z();
            json!({ "path": b.d() })
        }
        "ribbon" => {
            let mut b = Path::default();
            b.m(0.0, 0.25 * h)
                .l(0.25 * w, 0.25 * h)
                .l(0.25 * w, h)
                .l(0.0, h)
                .l(0.0833 * w, 0.625 * h)
                .z();
            b.m(w, 0.25 * h)
                .l(0.75 * w, 0.25 * h)
                .l(0.75 * w, h)
                .l(w, h)
                .l(0.9167 * w, 0.625 * h)
                .z();
            b.m(0.125 * w, 0.0)
                .l(0.875 * w, 0.0)
                .l(0.875 * w, 0.75 * h)
                .l(0.125 * w, 0.75 * h)
                .z();
            json!({ "path": b.d() })
        }
        "ribbon2" => {
            let mut b = Path::default();
            b.m(0.0, 0.75 * h)
                .l(0.25 * w, 0.75 * h)
                .l(0.25 * w, 0.0)
                .l(0.0, 0.0)
                .l(0.0833 * w, 0.375 * h)
                .z();
            b.m(w, 0.75 * h)
                .l(0.75 * w, 0.75 * h)
                .l(0.75 * w, 0.0)
                .l(w, 0.0)
                .l(0.9167 * w, 0.375 * h)
                .z();
            b.m(0.125 * w, h)
                .l(0.875 * w, h)
                .l(0.875 * w, 0.25 * h)
                .l(0.125 * w, 0.25 * h)
                .z();
            json!({ "path": b.d() })
        }
        "wave" => {
            let a = h * min(frac("adj1", 12500.0), 0.25);
            let mut b = Path::default();
            b.m(0.0, a);
            b.c(w / 6.0, 0.0, w / 3.0, 0.0, w / 2.0, a).c(
                (2.0 * w) / 3.0,
                2.0 * a,
                (5.0 * w) / 6.0,
                2.0 * a,
                w,
                a,
            );
            b.l(w, h - a);
            b.c((5.0 * w) / 6.0, h, (2.0 * w) / 3.0, h, w / 2.0, h - a)
                .c(w / 3.0, h - 2.0 * a, w / 6.0, h - 2.0 * a, 0.0, h - a);
            json!({ "path": b.z().d() })
        }
        "doubleWave" => {
            let a = h * min(frac("adj1", 6250.0), 0.2);
            let mut b = Path::default();
            b.m(0.0, a);
            b.c(w / 12.0, 0.0, w / 6.0, 0.0, w / 4.0, a).c(
                w / 3.0,
                2.0 * a,
                (5.0 * w) / 12.0,
                2.0 * a,
                w / 2.0,
                a,
            );
            b.c(
                (7.0 * w) / 12.0,
                0.0,
                (2.0 * w) / 3.0,
                0.0,
                (3.0 * w) / 4.0,
                a,
            )
            .c((5.0 * w) / 6.0, 2.0 * a, (11.0 * w) / 12.0, 2.0 * a, w, a);
            b.l(w, h - a);
            b.c(
                (11.0 * w) / 12.0,
                h,
                (5.0 * w) / 6.0,
                h,
                (3.0 * w) / 4.0,
                h - a,
            )
            .c(
                (2.0 * w) / 3.0,
                h - 2.0 * a,
                (7.0 * w) / 12.0,
                h - 2.0 * a,
                w / 2.0,
                h - a,
            );
            b.c((5.0 * w) / 12.0, h, w / 3.0, h, w / 4.0, h - a).c(
                w / 6.0,
                h - 2.0 * a,
                w / 12.0,
                h - 2.0 * a,
                0.0,
                h - a,
            );
            json!({ "path": b.z().d() })
        }
        "uturnArrow" => {
            let t = ss * frac("adj1", 25000.0);
            let hw = 0.75 * t;
            let hl = t;
            let xrc = w - hw;
            let rx_o = (xrc + t / 2.0) / 2.0;
            let ry_o = min(h / 2.0, rx_o);
            let mut b = Path::default();
            b.m(0.0, h).l(0.0, ry_o);
            b.arc(rx_o, ry_o, rx_o, ry_o, 180.0, 180.0, ' ');
            let yh = h - hl;
            b.l(xrc + t / 2.0, yh)
                .l(xrc + hw, yh)
                .l(xrc, h)
                .l(xrc - hw, yh)
                .l(xrc - t / 2.0, yh)
                .l(xrc - t / 2.0, ry_o);
            b.arc(
                rx_o,
                ry_o,
                max(rx_o - t, 0.0),
                max(ry_o - t, ry_o * 0.2),
                0.0,
                -180.0,
                ' ',
            );
            b.l(t, h).z();
            json!({ "path": b.d() })
        }
        "curvedDownArrow" | "curvedUpArrow" => {
            let up = preset == "curvedUpArrow";
            let a1 = min(max(setting(adjust, "adj1", 25000.0), 0.0), 100000.0);
            let a2 = min(
                max(setting(adjust, "adj2", 50000.0), 0.0),
                (50000.0 * w) / ss,
            );
            let th = (ss * a1) / 100000.0;
            let aw = (ss * a2) / 100000.0;
            let w_r = w / 2.0 - (th + aw) / 4.0;
            if w_r <= 0.0 || h <= 0.0 {
                return Value::Null;
            }
            let idy = (f64::sqrt(max(4.0 * w_r * w_r - th * th, 0.0)) * h) / (2.0 * w_r);
            let a3 = min(
                max(setting(adjust, "adj3", 25000.0), 0.0),
                (100000.0 * idy) / ss,
            );
            let ah = (ss * a3) / 100000.0;
            let dx = (f64::sqrt(max(h * h - ah * ah, 0.0)) * w_r) / h;
            let x3 = w_r + th;
            let x5 = w_r + dx;
            let x7 = x3 + dx;
            let dh = (aw - th) / 2.0;
            let x6 = w - aw / 2.0;
            let y1 = h - ah;
            let polar = atan2(dx, ah);
            let param_deg = (atan2(w_r * sin(polar), h * cos(polar)) * 180.0) / PI;
            let mirror = |y: f64| if up { h - y } else { y };
            let angle = |deg: f64| if up { -deg } else { deg };
            let mut b = Path::default();
            b.m(x6, mirror(h)).l(x5 - dh, mirror(y1)).l(x5, mirror(y1));
            b.arc(
                w_r,
                mirror(h),
                w_r,
                h,
                angle(270.0 + param_deg),
                angle(-(90.0 + param_deg)),
                ' ',
            );
            b.l(th, mirror(h));
            b.arc(
                x3,
                mirror(h),
                w_r,
                h,
                angle(180.0),
                angle(90.0 + param_deg),
                ' ',
            );
            b.l(x7 + dh, mirror(y1)).z();
            json!({ "path": b.d() })
        }
        "curvedRightArrow" => {
            let t = ss * frac("adj1", 25000.0);
            let mut b = Path::default();
            b.m(0.0, 0.0);
            b.arc(0.0, cy, w, cy, 270.0, 90.0, ' ');
            let bi = max(w - 1.5 * t, 0.0);
            b.l((w + bi) / 2.0, min(h, cy + 1.2 * t))
                .l(bi, cy)
                .l(w - t, cy);
            b.arc(0.0, cy, max(w - t, 0.0), max(cy - t, 0.0), 0.0, -90.0, ' ');
            b.l(0.0, 0.0).z();
            json!({ "path": b.d() })
        }
        "stripedRightArrow" => {
            let thick = h * frac("adj1", 50000.0);
            let head = min(w, ss * frac("adj2", 50000.0));
            let y1 = (h - thick) / 2.0;
            let y2 = (h + thick) / 2.0;
            let xh = w - head;
            let bs = (ss * 5.0) / 32.0;
            let mut b = Path::default();
            b.m(bs, y1)
                .l(xh, y1)
                .l(xh, 0.0)
                .l(w, cy)
                .l(xh, h)
                .l(xh, y2)
                .l(bs, y2)
                .z();
            b.m(0.0, y1)
                .l(ss / 32.0, y1)
                .l(ss / 32.0, y2)
                .l(0.0, y2)
                .z();
            b.m(ss / 16.0, y1)
                .l(ss / 8.0, y1)
                .l(ss / 8.0, y2)
                .l(ss / 16.0, y2)
                .z();
            json!({ "path": b.d() })
        }
        "swooshArrow" => {
            let a1 = min(max(setting(adjust, "adj1", 25000.0), 1.0), 75000.0) / 100000.0;
            let max_adj2 = (70000.0 * w) / ss;
            let a2 = min(max(setting(adjust, "adj2", 16667.0), 0.0), max_adj2);
            let ad1 = h * a1;
            let ad2 = (ss * a2) / 100000.0;
            let ssd8 = ss / 8.0;
            let tan_alfa = tan(PI / 2.0 / 14.0);
            let x_b = w - ad2;
            let y_b = ssd8;
            let x_c = x_b - ssd8 * tan_alfa;
            let y_f = y_b + ad1;
            let x_f = x_b + ad1 * tan_alfa;
            let x_e = x_f + ssd8 * tan_alfa;
            let y_e = y_f + ssd8;
            let y_d = y_e / 2.0 + h / 20.0;
            let mut b = Path::default();
            b.m(0.0, h)
                .q(w / 6.0, h / 3.0, x_b, y_b)
                .l(x_c, 0.0)
                .l(w, y_d)
                .l(x_e, y_e)
                .l(x_f, y_f)
                .q(w / 4.0, y_f + h / 12.0, 0.0, h)
                .z();
            json!({ "path": b.d() })
        }
        "wedgeRoundRectCallout" => {
            let r = ss * frac("adj3", 16667.0);
            let tip_x = cx + w * adj_raw(adjust, "adj1", -20833.0);
            let tip_y = cy + h * adj_raw(adjust, "adj2", 62500.0);
            let mut b = Path::default();
            b.m(r, 0.0)
                .l(w - r, 0.0)
                .arc(w - r, r, r, r, 270.0, 90.0, ' ')
                .l(w, h - r);
            b.arc(w - r, h - r, r, r, 0.0, 90.0, ' ')
                .l(r, h)
                .arc(r, h - r, r, r, 90.0, 90.0, ' ')
                .l(0.0, r);
            b.arc(r, r, r, r, 180.0, 90.0, ' ').z();
            append_wedge_tail(&mut b, w, h, tip_x, tip_y);
            json!({ "path": b.d() })
        }
        "wedgeEllipseCallout" => {
            let tip_x = cx + w * adj_raw(adjust, "adj1", -20833.0);
            let tip_y = cy + h * adj_raw(adjust, "adj2", 62500.0);
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            let th = atan2(tip_y - cy, tip_x - cx);
            b.m(cx + cx * cos(th - 0.3), cy + cy * sin(th - 0.3))
                .l(tip_x, tip_y)
                .l(cx + cx * cos(th + 0.3), cy + cy * sin(th + 0.3))
                .z();
            json!({ "path": b.d() })
        }
        "flowChartPredefinedProcess" => {
            let path = Path::default()
                .m(0.0, 0.0)
                .l(w, 0.0)
                .l(w, h)
                .l(0.0, h)
                .z()
                .d();
            let lines = Path::default()
                .m(w / 8.0, 0.0)
                .l(w / 8.0, h)
                .m((7.0 * w) / 8.0, 0.0)
                .l((7.0 * w) / 8.0, h)
                .d();
            json!({ "path":path, "strokePath": lines })
        }
        "flowChartInternalStorage" => {
            let path = Path::default()
                .m(0.0, 0.0)
                .l(w, 0.0)
                .l(w, h)
                .l(0.0, h)
                .z()
                .d();
            let lines = Path::default()
                .m(w / 8.0, 0.0)
                .l(w / 8.0, h)
                .m(0.0, h / 8.0)
                .l(w, h / 8.0)
                .d();
            json!({ "path":path, "strokePath": lines })
        }
        "flowChartDocument" => {
            let mut b = Path::default();
            b.m(0.0, 0.0).l(w, 0.0).l(w, 0.83 * h);
            b.c(0.75 * w, 0.72 * h, 0.58 * w, 0.72 * h, 0.5 * w, 0.83 * h);
            b.c(0.42 * w, 0.94 * h, 0.25 * w, 0.94 * h, 0.0, 0.83 * h);
            json!({ "path": b.z().d() })
        }
        "flowChartMultidocument" => {
            let mut b = Path::default();
            b.m(0.0, 0.12 * h)
                .l(0.88 * w, 0.12 * h)
                .l(0.88 * w, 0.85 * h);
            b.c(0.66 * w, 0.74 * h, 0.51 * w, 0.74 * h, 0.44 * w, 0.85 * h);
            b.c(0.37 * w, 0.96 * h, 0.22 * w, 0.96 * h, 0.0, 0.85 * h);
            b.z();
            let mut backs = Path::default();
            backs
                .m(0.06 * w, 0.12 * h)
                .l(0.06 * w, 0.06 * h)
                .l(0.94 * w, 0.06 * h)
                .l(0.94 * w, 0.6 * h)
                .m(0.12 * w, 0.06 * h)
                .l(0.12 * w, 0.0)
                .l(w, 0.0)
                .l(w, 0.53 * h);
            json!({ "path": b.d(), "strokePath": backs.d() })
        }
        "flowChartConnector" => {
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            json!({ "path": b.d() })
        }
        "flowChartOr" => {
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            let lines = Path::default().m(cx, 0.0).l(cx, h).m(0.0, cy).l(w, cy).d();
            json!({ "path": b.d(), "strokePath": lines })
        }
        "flowChartSummingJunction" => {
            let mut b = Path::default();
            b.ellipse(cx, cy, cx, cy, false);
            let dx = cx * FRAC_1_SQRT_2;
            let dy = cy * FRAC_1_SQRT_2;
            let lines = Path::default()
                .m(cx - dx, cy - dy)
                .l(cx + dx, cy + dy)
                .m(cx + dx, cy - dy)
                .l(cx - dx, cy + dy)
                .d();
            json!({ "path": b.d(), "strokePath": lines })
        }
        "flowChartSort" => {
            let path = Path::default()
                .m(cx, 0.0)
                .l(w, cy)
                .l(cx, h)
                .l(0.0, cy)
                .z()
                .d();
            json!({ "path":path, "strokePath": Path::default().m(0.0, cy).l(w, cy).d() })
        }
        "flowChartDelay" => {
            let mut b = Path::default();
            b.m(0.0, 0.0).l(cx, 0.0);
            b.arc(cx, cy, cx, cy, 270.0, 180.0, ' ').l(0.0, h).z();
            json!({ "path": b.d() })
        }
        "flowChartDisplay" => {
            let mut b = Path::default();
            b.m(0.0, cy).l(w / 6.0, 0.0).l((5.0 * w) / 6.0, 0.0);
            b.arc((5.0 * w) / 6.0, cy, w / 6.0, cy, 270.0, 180.0, ' ')
                .l(w / 6.0, h)
                .z();
            json!({ "path": b.d() })
        }
        "flowChartPunchedTape" => {
            let a = 0.1 * h;
            let mut b = Path::default();
            b.m(0.0, a);
            b.c(w / 6.0, 0.0, w / 3.0, 0.0, w / 2.0, a).c(
                (2.0 * w) / 3.0,
                2.0 * a,
                (5.0 * w) / 6.0,
                2.0 * a,
                w,
                a,
            );
            b.l(w, h - a);
            b.c(
                (5.0 * w) / 6.0,
                h - 2.0 * a,
                (2.0 * w) / 3.0,
                h - 2.0 * a,
                w / 2.0,
                h - a,
            );
            b.c(w / 3.0, h, w / 6.0, h, 0.0, h - a);
            json!({ "path": b.z().d() })
        }
        "leftBracket" => {
            let r = min(h / 2.0, ss * frac("adj", 8333.0));
            let mut b = Path::default();
            b.arc(w, r, w, r, 270.0, -90.0, 'M').l(0.0, h - r).arc(
                w,
                h - r,
                w,
                r,
                180.0,
                -90.0,
                ' ',
            );
            json!({ "strokePath": b.d() })
        }
        "rightBracket" => {
            let r = min(h / 2.0, ss * frac("adj", 8333.0));
            let mut b = Path::default();
            b.arc(0.0, r, w, r, 270.0, 90.0, 'M')
                .l(w, h - r)
                .arc(0.0, h - r, w, r, 0.0, 90.0, ' ');
            json!({ "strokePath": b.d() })
        }
        "leftBrace" => {
            let r = min(h / 4.0, ss * frac("adj1", 8333.0));
            let mid = h * frac("adj2", 50000.0);
            let xm = w / 2.0;
            let mut b = Path::default();
            b.arc(w, r, xm, r, 270.0, -90.0, 'M').l(xm, mid - r);
            b.arc(0.0, mid - r, xm, r, 0.0, 90.0, ' ')
                .arc(0.0, mid + r, xm, r, 270.0, 90.0, ' ')
                .l(xm, h - r);
            b.arc(w, h - r, xm, r, 180.0, -90.0, ' ');
            json!({ "strokePath": b.d() })
        }
        "rightBrace" => {
            let r = min(h / 4.0, ss * frac("adj1", 8333.0));
            let mid = h * frac("adj2", 50000.0);
            let xm = w / 2.0;
            let mut b = Path::default();
            b.arc(0.0, r, xm, r, 270.0, 90.0, 'M').l(xm, mid - r);
            b.arc(w, mid - r, xm, r, 180.0, -90.0, ' ')
                .arc(w, mid + r, xm, r, 270.0, -90.0, ' ')
                .l(xm, h - r);
            b.arc(0.0, h - r, xm, r, 0.0, 90.0, ' ');
            json!({ "strokePath": b.d() })
        }
        _ => Value::Null,
    }
}
