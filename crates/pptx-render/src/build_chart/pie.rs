//! Pie, doughnut and elliptical pie faces, including exploded slices.
use super::{Chart, ChartFields, Drawing, num, three_d::shade};
use crate::wire::arg;
use jscompat::{math_cos as cos, math_round, math_sin as sin, number_to_string as js};
use serde_json::{Value, json};
use std::{collections::HashMap, f64::consts::PI};

struct Slice<'a> {
    x: f64,
    y: f64,
    rx: f64,
    ry: f64,
    start: f64,
    sweep: f64,
    color: &'a str,
    empty: bool,
    line: &'a Value,
}
impl Slice<'_> {
    fn at(&self, angle: f64) -> [f64; 2] {
        let a = angle * PI / 180.;
        [self.x + cos(a) * self.rx, self.y + sin(a) * self.ry]
    }
    fn rim(&self, paths: &mut Vec<Value>) {
        if self.empty {
            return;
        }
        let rx = js(self.rx);
        let ry = js(self.ry);
        let depth = self.ry * 0.38;
        for offset in [-360., 0., 360.] {
            let a = (self.start + offset).max(0.);
            let b = (self.start + offset + self.sweep).min(180.);
            if b <= a {
                continue;
            }
            let [x, y] = self.at(a);
            let [u, v] = self.at(b);
            let (bottom, back) = (js(v + depth), js(y + depth));
            let [x, y, u, v] = [x, y, u, v].map(js);
            let d = format!(
                "M {x} {y} A {rx} {ry} 0 0 1 {u} {v} L {u} {bottom} A {rx} {ry} 0 0 0 {x} {back} Z"
            );
            paths.push(json!({"d":d,"fill":shade(self.color,0.72)}));
        }
    }
    fn top(&self) -> Value {
        let [x, y] = self.at(self.start).map(js);
        let rx = js(self.rx);
        let ry = js(self.ry);
        let d = if self.sweep >= 359.999 {
            let [u, v] = self.at(self.start + 180.).map(js);
            format!("M {x} {y} A {rx} {ry} 0 1 1 {u} {v} A {rx} {ry} 0 1 1 {x} {y} Z")
        } else {
            let [u, v] = self.at(self.start + self.sweep).map(js);
            let large = u8::from(self.sweep > 180.);
            format!(
                "M {} {} L {x} {y} A {rx} {ry} 0 {large} 1 {u} {v} Z",
                js(self.x),
                js(self.y)
            )
        };
        json!({"d":d,"fill":if self.empty{"transparent"}else{self.color}})
    }
    fn shape(&self, chart: &Chart<'_>, inner: f64, tilted: bool) -> Value {
        let mut node = if tilted {
            self.top()
        } else {
            json!({"cx":self.x,"cy":self.y,"outerR":self.rx,"innerR":inner,"startDeg":self.start,"sweepDeg":self.sweep,"color":self.color})
        };
        if let Some(obj) = node.as_object_mut() {
            if self.empty && !tilted {
                obj.insert("noFill".into(), Value::Bool(true));
            }
            let width = if self.line.get("color").is_some_and(Value::is_null) {
                Some(0.)
            } else {
                self.line.field("widthPt").as_f64().map(|pt| chart.px(pt))
            };
            if tilted && width == Some(0.) {
                return node;
            }
            if let Some(stroke) = self
                .line
                .field("color")
                .as_str()
                .or(tilted.then_some("#ffffff"))
            {
                obj.insert("stroke".into(), Value::String(stroke.into()));
            }
            if let Some(w) = width {
                obj.insert("strokeWidthPx".into(), Value::from(w));
            }
        }
        node
    }
}

impl Chart<'_> {
    pub(super) fn pie(&self, title: f64) -> Option<Drawing> {
        let m = self.model;
        let ser = self.series.first()?;
        let vals = ser.list("values");
        let positive = |v: &Value| v.as_f64().unwrap_or_default().max(0.);
        let total = vals.iter().map(positive).sum::<f64>();
        if total <= 0. || !total.is_finite() {
            return None;
        }
        let mut out = Drawing::default();
        let pct = m.number("pctBase", total);
        let size = self.px(self.body_pt());
        let color = |i| {
            arg(ser.list("pointColors"), i).as_str().unwrap_or_else(|| {
                if m.field("varyColors") == false {
                    ser.field("color")
                        .as_str()
                        .unwrap_or_else(|| self.palette(0))
                } else {
                    self.palette(i)
                }
            })
        };
        let empty = |i| arg(ser.list("pointNoFill"), i) == true;
        let line = |i| arg(ser.list("pointLines"), i);
        let pad = (self.w.min(self.h) * 0.03).max(6.);
        let pos = m.text("legendPos");
        let row = size * 1.2 + 8. * self.scale;
        let sw = size * 0.55;
        let gap = size * 0.25;
        let side = if matches!(pos, "l" | "r" | "tr") {
            (self.w * 0.4).min(self.widest_category(size) + sw + gap + 16. * self.scale)
        } else {
            0.
        };
        let mut x = pad + if pos == "l" { side } else { 0. };
        let mut y = pad + if pos == "t" { row } else { 0. };
        let mut w = self.w - pad * 2. - side;
        let mut h = self.h - pad * 2. - if matches!(pos, "t" | "b") { row } else { 0. };
        let plot = m.field("plotLayout");
        if !plot.is_null() {
            x = plot.number("x", 0.) * self.w;
            y = plot.number("y", 0.) * self.h;
            w = (plot.number("w", 0.) * self.w).max(10.);
            h = (plot.number("h", 0.) * self.h).max(10.);
        }
        let explode = |i| {
            arg(ser.list("pointExplosionPct"), i)
                .as_f64()
                .unwrap_or_else(|| ser.number("explosionPct", 0.))
                .max(0.)
                / 100.
        };
        let max_expl = vals
            .iter()
            .enumerate()
            .filter(|(_, v)| positive(v) > 0.)
            .map(|(i, _)| explode(i))
            .fold(0., f64::max);
        let shrink = 1. + 2. * max_expl;
        let mut half = w.min(h) / 2. + pad;
        if pos == "l" {
            half = half.min(w / 2.);
        }
        if pos == "t" {
            half = half.min(h / 2.);
        }
        let outer = if plot.is_null() {
            (half - crate::coords::px(144000., self.scale)).max(5.)
        } else {
            (w.min(h) / 2.).max(5.)
        } / shrink;
        let inner = outer * m.number("holePct", 0.).clamp(0., 90.) / 100.;
        let cx = x + w / 2.;
        let tilted = m.flag("pseudo3D") && inner == 0.;
        let ky = if tilted {
            sin(m.number("rotXDeg", 30.) * PI / 180.).clamp(0.35, 0.9)
        } else {
            1.
        };
        let rx = if tilted {
            (w / 2.).min(h * 0.81 / (ky * 2.38)).max(5.) / shrink
        } else {
            outer
        };
        let ry = rx * ky;
        let cy = if tilted {
            y + (h - ry * 2.38) / 2. + ry
        } else {
            y + h / 2.
        };
        let mut paths = Vec::new();
        let mut faces = Vec::new();
        let mut wedges = Vec::new();
        let mut angle = m.number("firstSliceAngDeg", 0.) - 90.;
        let mut overrides = HashMap::new();
        for ov in ser.list("dLblOverrides") {
            if let Some(idx) = ov.field("idx").as_u64() {
                overrides.entry(idx as usize).or_insert(ov);
            }
        }
        let mut bytes = 0;
        for (i, value) in vals.iter().enumerate() {
            let v = positive(value);
            if v <= 0. {
                continue;
            }
            let sweep = v / total * 360.;
            let mid = (angle + sweep / 2.) * PI / 180.;
            let offset = explode(i) * 2. * rx;
            let slice = Slice {
                x: cx + cos(mid) * offset,
                y: cy + sin(mid) * offset * ky,
                rx,
                ry,
                start: angle,
                sweep,
                color: color(i),
                empty: empty(i),
                line: line(i),
            };
            if tilted {
                slice.rim(&mut paths);
                faces.push(slice.shape(self, inner, true));
            } else {
                wedges.push(slice.shape(self, inner, false));
            }
            if ser
                .field("dataLabels")
                .as_bool()
                .unwrap_or(m.flag("dataLabels"))
            {
                let ov = overrides.get(&i).copied();
                let show_pct = ov.map_or_else(
                    || m.flag("dataLabelsPct") || m.flag("dataLabelsValPct"),
                    |o| o.flag("pct"),
                );
                let show_val = ov.map_or_else(|| !m.flag("dataLabelsPct"), |o| o.flag("val"));
                let mut parts = Vec::new();
                if show_val {
                    parts.push(num(v));
                }
                if show_pct {
                    parts.push(js(math_round(v / pct * 100.)) + "%");
                }
                let text = self.data_label(ser, i, ov, &parts.join(", "));
                let point = ov.unwrap_or(&Value::Null);
                let pt = point.number("sizePt", m.number("dataLabelPt", 0.));
                let font = if pt != 0. { self.px(pt) } else { size * 0.9 };
                let bold = if point.field("text").is_string() {
                    point.flag("bold")
                } else {
                    m.flag("dataLabelBold")
                };
                let tw = self.label_width(&text, font, bold);
                if !text.is_empty() {
                    let r = if inner > 0. {
                        (inner + outer) / 2.
                    } else {
                        outer * 0.66
                    };
                    let tx = slice.x + cos(mid) * if tilted { rx * 0.66 } else { r } - tw / 2.;
                    let ty = slice.y + sin(mid) * if tilted { ry * 0.66 } else { r } - font * 0.55;
                    let fill = point
                        .get("fill")
                        .unwrap_or_else(|| ser.field("dataLabelFill"))
                        .as_str()
                        .filter(|s| !s.is_empty());
                    let stroke = point
                        .get("border")
                        .unwrap_or_else(|| ser.field("dataLabelBorder"))
                        .as_str()
                        .filter(|s| !s.is_empty());
                    bytes += text.len() + fill.map_or(0, str::len) + stroke.map_or(0, str::len);
                    if bytes > 4_000_000 {
                        return None;
                    }
                    let mut label = json!({"text":text,"x":tx,"y":ty,"fontSizePx":font,"color":point.field("color").as_str().unwrap_or("#FFFFFF")});
                    if let Some(obj) = label.as_object_mut() {
                        if bold {
                            obj.insert("bold".into(), Value::Bool(true));
                        }
                        if let Some(fill) = fill {
                            obj.insert("fill".into(), Value::String(fill.into()));
                        }
                        if let Some(stroke) = stroke {
                            obj.insert("stroke".into(), Value::String(stroke.into()));
                        }
                        if fill.is_some() || stroke.is_some() {
                            obj.insert("w".into(), Value::from(tw));
                        }
                    }
                    out.labels.push(label);
                }
            }
            angle += sweep;
        }
        if tilted {
            paths.append(&mut faces);
            out.paths = Some(paths);
        }
        out.wedges = Some(wedges);
        if pos.is_empty() {
            return Some(out);
        }
        let legend = m
            .field("legendColor")
            .as_str()
            .unwrap_or_else(|| self.label_color());
        if legend.len() > 64 {
            return None;
        }
        let swatch = |i| {
            if empty(i) {
                line(i).field("color").as_str().unwrap_or_else(|| color(i))
            } else {
                color(i)
            }
        };
        if matches!(pos, "t" | "b") {
            let l = m.field("legendLayout");
            let rtl = m.flag("legendRtl");
            let manual = l.text("xMode") == "edge" && l.get("x").is_some() && l.get("w").is_some();
            let left = l.number("x", 0.) * self.w;
            let width = l.number("w", 0.) * self.w;
            let mut items = self
                .categories
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let text = c.as_str().unwrap_or_default();
                    let tw = self.measure(text, size);
                    (i, text, tw, sw + gap + tw + size * 0.5)
                })
                .collect::<Vec<_>>();
            let total = items.iter().map(|t| t.3).sum::<f64>();
            let wrap = manual && total > width;
            let mut x = if manual {
                if rtl { left + width - total } else { left }
            } else {
                ((self.w - total) / 2.).max(pad)
            };
            let top = if manual {
                l.number("y", if pos == "t" { 0. } else { 0.85 }) * self.h
            } else if pos == "t" {
                pad * 0.5 + title
            } else {
                self.h - pad * 0.5 - size * 1.2
            };
            if rtl && !wrap {
                items.reverse();
            }
            for (i, text, tw, item) in items {
                let mut y = top;
                if wrap {
                    x = if rtl {
                        (left + width - item).max(left)
                    } else {
                        left
                    };
                    y += i as f64 * (size * 1.5);
                }
                let sx = if rtl { x + item - sw } else { x };
                let tx = if rtl {
                    x + item - sw - gap - tw
                } else {
                    x + sw + gap
                };
                out.swatches
                    .push(json!({"x":sx,"y":y+size*0.25,"w":sw,"h":size*0.5,"color":swatch(i)}));
                out.label(text, tx, y, size, legend);
                x += item;
            }
        } else {
            let x = if pos == "l" { pad } else { self.w - side };
            let mut y = (cy - self.categories.len() as f64 * row / 2.).max(pad);
            for (i, c) in self.categories.iter().enumerate() {
                out.swatches
                    .push(json!({"x":x,"y":y+size*0.25,"w":sw,"h":sw,"color":swatch(i)}));
                out.label(
                    c.as_str().unwrap_or_default(),
                    x + sw + gap,
                    y,
                    size,
                    legend,
                );
                y += row;
            }
        }
        Some(out)
    }
}

impl Chart<'_> {
    /// The secondary pie carries the last k categories. Its percentages
    /// still refer to the original total, including the first pie.
    pub(super) fn split_pie(&self) -> Option<Drawing> {
        let m = self.model;
        let of = m.field("ofPie");
        let ser = self.series.first()?;
        let values = ser.list("values");
        let n = values.len();
        let cut = n.saturating_sub(
            (of.number("splitPos", 1.) as usize).clamp(1, n.saturating_sub(1).max(1)),
        );
        let color = |i| {
            arg(ser.list("pointColors"), i)
                .as_str()
                .unwrap_or_else(|| self.palette(i))
        };
        let total = |a: &[Value]| {
            a.iter()
                .filter_map(Value::as_f64)
                .map(|x| x.max(0.))
                .sum::<f64>()
        };
        let all = total(values);
        let other = total(values.get(cut..)?);
        let mut main = values.get(..cut)?.to_vec();
        main.push(Value::from(other));
        let main_total = total(&main);
        let size = self.px(self.body_pt());
        let pad = (self.w.min(self.h) * 0.03).max(6.);
        let pos = m.text("legendPos");
        let side = matches!(pos, "l" | "r" | "tr");
        let legend = if side {
            (self.w * 0.4).min(self.widest_category(size) + size * 2.2)
        } else {
            0.
        };
        let row = size * 1.5;
        let x = pad + if pos == "l" { legend } else { 0. };
        let y = pad + if pos == "t" { row } else { 0. };
        let w = self.w - pad * 2. - legend;
        let h = self.h - pad * 2. - if matches!(pos, "t" | "b") { row } else { 0. };
        let k = of.number("secondPieSize", 75.) / 100.;
        let gap = of.number("gapWidth", 100.) / 100. * 2. * k;
        let r = (h / 2.).min(w / (2. + gap + 2. * k)).max(5.);
        let r2 = r * k;
        let left = x + (w - (2. * r + gap * r + 2. * r2)) / 2.;
        let cy = y + h / 2.;
        let cx = left + r;
        let cx2 = left + 2. * r + gap * r + r2;
        let mut out = Drawing::default();
        let mut sub = ser.as_object()?.clone();
        for key in [
            "pointNoFill",
            "pointFills",
            "pointLines",
            "pointExplosionPct",
            "explosionPct",
        ] {
            sub.remove(key);
        }
        let mut model = m.as_object()?.clone();
        for key in ["ofPie", "legendPos", "series", "categories"] {
            model.remove(key);
        }
        model.insert("pctBase".into(), Value::from(all));
        let mut cats = self
            .categories
            .iter()
            .take(cut)
            .cloned()
            .collect::<Vec<_>>();
        cats.push(Value::String(String::new()));
        let mut colors = (0..cut).map(color).collect::<Vec<_>>();
        colors.push(self.palette(n));
        for (center, radius, vals, palette, categories) in [
            (cx, r, main, colors, cats),
            (
                cx2,
                r2,
                values.get(cut..)?.to_vec(),
                (cut..n).map(color).collect(),
                self.categories.iter().skip(cut).cloned().collect(),
            ),
        ] {
            sub.insert("values".into(), Value::Array(vals));
            sub.insert("pointColors".into(), json!(palette));
            let single = [Value::Object(sub.clone())];
            model.insert("plotLayout".into(),json!({"x":(center-radius)/self.w,"y":(cy-radius)/self.h,"w":2.*radius/self.w,"h":2.*radius/self.h}));
            let part = Chart {
                model: &Value::Object(model.clone()),
                series: &single,
                categories: &categories,
                ..*self
            };
            if let Some(mut drawing) = part.pie(0.) {
                if let Some(wedges) = drawing.wedges.filter(|v| !v.is_empty()) {
                    out.wedges.get_or_insert_default().extend(wedges);
                }
                if let Some(paths) = drawing.paths.filter(|v| !v.is_empty()) {
                    out.paths.get_or_insert_default().extend(paths);
                }
                out.labels.append(&mut drawing.labels);
            }
        }
        if other > 0. && main_total > 0. {
            let start =
                -90. + m.number("firstSliceAngDeg", 0.) + (main_total - other) / main_total * 360.;
            for (deg, b) in [
                (start, cy - r2),
                (start + other / main_total * 360., cy + r2),
            ] {
                let t = deg * PI / 180.;
                out.lines.push(
                    json!({"points":[cx+cos(t)*r,cy+sin(t)*r,cx2,b],"color":"#A6A6A6","widthPx":1}),
                );
            }
        }
        if !pos.is_empty() {
            let label = m
                .field("legendColor")
                .as_str()
                .unwrap_or_else(|| self.label_color());
            if label.len() > 64 {
                return None;
            }
            let sw = size * 0.5;
            let horizontal = matches!(pos, "t" | "b");
            let items = self
                .categories
                .iter()
                .map(|v| {
                    let text = v.as_str().unwrap_or_default();
                    (
                        text,
                        if horizontal {
                            sw + 4. + self.measure(text, size) + sw
                        } else {
                            0.
                        },
                    )
                })
                .collect::<Vec<_>>();
            let mut lx = if horizontal {
                ((self.w - items.iter().map(|i| i.1).sum::<f64>()) / 2.).max(pad)
            } else if pos == "l" {
                pad
            } else {
                self.w - legend
            };
            let mut ly = match pos {
                "t" => pad * 0.5,
                "b" => self.h - pad * 0.5 - size * 1.2,
                _ => (cy - items.len() as f64 * row / 2.).max(pad),
            };
            for (i, (text, width)) in items.into_iter().enumerate() {
                out.swatches
                    .push(json!({"x":lx,"y":ly+size*0.25,"w":sw,"h":sw,"color":color(i)}));
                out.label(text, lx + sw + 4., ly, size, label);
                if horizontal {
                    lx += width;
                } else {
                    ly += row;
                }
            }
        }
        Some(out)
    }
}
