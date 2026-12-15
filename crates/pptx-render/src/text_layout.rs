//! DrawingML paragraph layout. The host supplies font metrics, image data
//! and dictionary word boundaries for Southeast Asian text.
mod flow;
mod line;
mod tables;
mod token;
use crate::{
    coords::{n, px},
    metrics::{FontMetricsProvider, HeuristicMetrics, RunStyle, wide},
    render_tree::{array, copy, set, text},
    wire::{Host, HostMetrics, arg, is_callback},
};
use jscompat::{JsNum, math_round};
use serde_json::{Value, json};
use std::f64::consts::PI;
use token::*;
use unicode_segmentation::UnicodeSegmentation;
fn truth(v: &Value, k: &str) -> bool {
    jscompat::value_truthy(v.get(k))
}
fn nz(v: &mut Value, k: &str, x: f64) {
    if x != 0. {
        set(v, k, json!(x))
    }
}
fn flag(v: &mut Value, k: &str, b: bool) {
    if b {
        set(v, k, json!(true))
    }
}
fn align_by(key: &str, extra: f64) -> f64 {
    match key {
        "middle" | "center" => extra / 2.,
        "right" | "bottom" => extra,
        _ => 0.,
    }
}

struct Context<'a> {
    m: &'a dyn FontMetricsProvider,
    body: &'a Value,
    host: &'a dyn Host,
    default_ea: &'a str,
    scale: f64,
    fs: f64,
    red: f64,
    wrap: bool,
    trim: bool,
    has_words: bool,
    has_media: bool,
}
impl Context<'_> {
    fn pt(&self, pt: f64) -> f64 {
        pt * 96. / 72. * self.scale
    }
    fn effective(&self, pt: f64) -> f64 {
        if self.fs == 1. {
            pt
        } else {
            math_round(pt * self.fs).max(1.)
        }
    }
    fn line_height(&self, p: &Value, size: f64) -> f64 {
        if let Some(exact) = p["lineExact"].as_f64() {
            return self.pt(exact);
        }
        1.2 * size * (p["lineHeight"].as_f64().unwrap_or(100.) / 100.) * (1. - self.red)
    }
    fn gap(&self, p: &Value, single: f64, before: bool) -> f64 {
        let (pt, pct) = if before {
            ("spaceBefore", "spaceBeforePct")
        } else {
            ("spaceAfter", "spaceAfterPct")
        };
        self.pt(n(&p[pt])) + single * (n(&p[pct]) / 100.)
    }
}

fn shift(line: &mut Value, dx: f64, dy: f64) {
    if dx == 0. && dy == 0. {
        return;
    }
    line["top"] = json!(n(&line["top"]) + dy);
    if let Some(runs) = line.get_mut("runs").and_then(Value::as_array_mut) {
        for r in runs {
            r["x"] = json!(n(&r["x"]) + dx);
            r["baselineY"] = json!(n(&r["baselineY"]) + dy);
        }
    }
}
fn columns(flow: &mut flow::Flow, h: f64, num: f64, stride: f64) {
    let mut col = 0.;
    let mut origin = 0.;
    flow.height = 0.;
    flow.ink = 0.;
    for line in &mut flow.lines {
        let y = n(&line["top"]);
        let height = n(&line["height"]);
        let mut top = y - origin;
        if col < num - 1. && top > 0. && top + height > h {
            col += 1.;
            origin = y;
            top = 0.;
        }
        shift(line, col * stride, top - y);
        line["top"] = json!(top);
        flow.height = flow.height.max(top + height);
    }
}
fn rotate(flow: &mut flow::Flow, w: f64, h: f64, cw: bool) {
    flow.height = 0.;
    flow.ink = 0.;
    for line in &mut flow.lines {
        if let Some(runs) = line.get_mut("runs").and_then(Value::as_array_mut) {
            for r in runs {
                let (x, y, off) = (n(&r["x"]), n(&r["baselineY"]), 0.8 * n(&r["fontSizePx"]));
                flow.height = flow.height.max(x + n(&r["widthPx"]));
                r["x"] = json!(if cw { w - (y - off) } else { y - off });
                r["baselineY"] = json!(if cw { x + off } else { h - x + off });
                flag(r, if cw { "rotate90" } else { "rotate270" }, true);
            }
        }
    }
}
fn horizontal(
    ctx: &mut Context,
    w: f64,
    h: f64,
    anchor: &str,
    refit: bool,
) -> Result<flow::Flow, String> {
    let b = ctx.body;
    let num = n(&b["numCol"]).floor().max(1.);
    let gap = if num > 1. {
        px(n(&b["spcCol"]), ctx.scale)
    } else {
        0.
    };
    let width = ((w - (num - 1.) * gap) / num).max(1.);
    let mut flow = flow::horizontal(ctx, width)?;
    let target = h * num;
    if b["autofit"] == "shrink"
        && (refit || b["fontScale"].is_null())
        && flow.span() > target * 1.03
    {
        let stored = ctx.fs;
        let min_red = ctx.red;
        for (fs, red) in [
            (0.925, 0.),
            (0.85, 0.1),
            (0.775, 0.1),
            (0.7, 0.2),
            (0.625, 0.2),
            (0.55, 0.2),
            (0.475, 0.2),
            (0.4, 0.2),
            (0.325, 0.2),
            (0.25, 0.2),
        ] {
            if fs >= stored - 1e-6 {
                continue;
            }
            ctx.fs = fs;
            ctx.red = min_red.max(red);
            flow = flow::horizontal(ctx, width)?;
            if flow.span() <= target {
                break;
            }
        }
    }
    if num > 1. {
        columns(&mut flow, h, num, width + gap)
    }
    let dy = align_by(anchor, h - if num > 1. { flow.height } else { flow.ink });
    let mut dx = 0.;
    if num == 1. && truth(b, "anchorCtr") {
        let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
        for r in flow
            .lines
            .iter()
            .flat_map(|l| array(&l["runs"]))
            .filter(|r| truth(r, "text"))
        {
            let x = n(&r["x"]);
            min = min.min(x);
            max = max.max(x + n(&r["widthPx"]));
        }
        if max > min {
            dx = (w - (max - min)) / 2. - min
        }
    }
    for line in &mut flow.lines {
        shift(line, dx, dy)
    }
    Ok(flow)
}
fn check_limits(body: &Value) -> Result<(), String> {
    // Repeated style data (especially gradient stops and hyperlinks) expands
    // with the number of glyphs. Bound that expansion before breaking runs.
    let mut budget = 32_000_000usize;
    for p in array(&body["paragraphs"]) {
        budget = budget.saturating_sub(2048);
        for r in array(&p["runs"]) {
            let len = text(&r["text"]).len();
            let overhead = r.to_string().len().saturating_sub(len) + 640;
            budget = budget.saturating_sub(overhead.saturating_mul(len.max(1)));
        }
        if budget == 0 {
            return Err("slide text layout too large".into());
        }
    }
    Ok(())
}
pub fn layout(input: &Value, host: &dyn Host) -> Result<Value, String> {
    let b = &input["body"];
    check_limits(b)?;
    let metrics = HostMetrics::from_arg(host, input.get("metrics"));
    let scale = n(&input["vp"]["scale"]);
    let [l, t, r, bottom] = [("l", 91440.), ("t", 45720.), ("r", 91440.), ("b", 45720.)]
        .map(|(k, v)| px(b["insets"][k].as_f64().unwrap_or(v), scale));
    let w = (n(&input["boxWidthPx"]) - l - r).max(1.);
    let h = (n(&input["boxHeightPx"]) - t - bottom).max(1.);
    let vert = text(&b["vert"]);
    let rotated = matches!(vert, "vert" | "vert270");
    let vertical = !vert.is_empty() && !rotated;
    let autofit = b["autofit"].as_str().unwrap_or("none");
    let anchor = b["anchor"].as_str().unwrap_or("top");
    let mut ctx = Context {
        m: metrics
            .as_ref()
            .map_or(&HeuristicMetrics as &dyn FontMetricsProvider, |m| m),
        host,
        body: b,
        scale,
        default_ea: text(&input["defaultEaLang"]),
        fs: if autofit == "shrink" {
            b["fontScale"].as_f64().unwrap_or(1.)
        } else {
            1.
        },
        red: if autofit == "shrink" && !vertical {
            n(&b["lnSpcReduction"])
        } else {
            0.
        },
        wrap: b["wrap"] != false,
        trim: truth(input, "trimEdgeSpacing"),
        has_words: is_callback(input.get("segmentWords")),
        has_media: is_callback(input.get("media")),
    };
    let flow = if vertical {
        flow::vertical(&ctx, w, h, vert, anchor)?
    } else {
        let (uw, uh) = if rotated { (h, w) } else { (w, h) };
        let mut f = horizontal(&mut ctx, uw, uh, anchor, truth(input, "refitAutofit"))?;
        if rotated {
            rotate(&mut f, w, h, vert == "vert")
        }
        f
    };
    let mut out = json!({"insets":{"l":l,"t":t,"r":r,"b":bottom},"anchor":anchor,"fontScale":ctx.fs,"wrap":ctx.wrap,"autofit":autofit,"contentHeight":flow.height});
    set(&mut out, "lines", Value::Array(flow.lines));
    nz(&mut out, "inkBottom", flow.ink);
    nz(&mut out, "lnSpcReduction", ctx.red);
    copy(&mut out, b, &["vert"]);
    if !vertical {
        copy(&mut out, b, &["txWarp"]);
        let e = &b["extrusion3d"];
        if e.is_object() {
            let depth = px(n(&e["depthEmu"]), scale);
            let lat = n(&e["latDeg"]) * PI / 180.;
            let lon = n(&e["lonDeg"]) * PI / 180.;
            set(
                &mut out,
                "extrusion",
                json!({"color":e["color"],"dx":-depth*libm::sin(lon),"dy":depth*libm::sin(lat)*libm::cos(lon)}),
            )
        }
    }
    Ok(out)
}
pub fn wire(name: &str, args: &[Value], host: &dyn Host) -> Option<Result<Value, String>> {
    match name {
        "layoutText" => Some(layout(arg(args, 0), host)),
        "imageAspect" => Some(Ok(json!(crate::image_dpi::aspect(text(arg(args, 0)))))),
        _ => None,
    }
}
