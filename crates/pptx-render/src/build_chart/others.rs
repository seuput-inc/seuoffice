//! ChartEx (funnel and sunburst), radar, and scatter charts.

use super::common::{Axis, Units, linear, round12};
use super::{Chart, ChartFields, Drawing, MAX_POINTS, Plot, hidden, num};
use crate::wire::arg;
use jscompat::{math_cos as cos, math_sin as sin};
use serde_json::{Value, json};
use std::{collections::HashMap, f64::consts::PI};

impl Chart<'_> {
    pub(super) fn funnel(&self) -> Option<Drawing> {
        let series = self.series.first()?;
        let values = series.list("values");
        let max = values
            .iter()
            .filter_map(Value::as_f64)
            .map(f64::abs)
            .fold(0., f64::max);
        if max <= 0. {
            return None;
        }
        let mut out = Drawing::default();
        let size = self.px(self.body_pt()) * 0.9;
        let color = series
            .field("color")
            .as_str()
            .unwrap_or_else(|| self.palette(0));
        let pad = (self.w.min(self.h) * 0.03).max(6.);
        let label_w = self.widest_category(size);
        let x = pad + label_w + size;
        let width = self.w - x - pad;
        let slot = (self.h - pad * 2.) / values.len() as f64;
        let height = slot / (1. + self.model.number("gapWidthPct", 6.) / 100.);
        for (i, v) in values.iter().enumerate() {
            let y = pad + i as f64 * slot + (slot - height) / 2.;
            if let Some(cat) = arg(self.categories, i).as_str().filter(|s| !s.is_empty()) {
                out.label(
                    cat,
                    pad + label_w - self.measure(cat, size),
                    y + height / 2. - size * 0.6,
                    size,
                    "#595959",
                );
            }
            if let Some(v) = v.as_f64().filter(|&v| v > 0.) {
                let w = width * v / max;
                out.bars
                    .push(json!({"x":x+(width-w)/2.,"y":y,"w":w,"h":height,"color":color}));
            }
        }
        Some(out)
    }
}

// Preserve the insertion order of siblings with equal weights. The lookup
// map avoids quadratic scans on charts with many distinct root names.
#[derive(Default)]
struct Branch<'a> {
    label: &'a str,
    weight: f64,
    point: Option<usize>,
    children: Vec<Branch<'a>>,
    lookup: HashMap<&'a str, usize>,
}
impl<'a> Branch<'a> {
    fn child(&mut self, label: &'a str) -> Option<&mut Branch<'a>> {
        let i = *self.lookup.entry(label).or_insert_with(|| {
            self.children.push(Branch {
                label,
                ..Branch::default()
            });
            self.children.len() - 1
        });
        self.children.get_mut(i)
    }
}

impl Chart<'_> {
    pub(super) fn sunburst(&self) -> Option<Drawing> {
        let sb = self.model.field("sunburst");
        let levels = sb.list("levels");
        let sizes = sb.list("sizes");
        if levels.len() > 64 || levels.len().saturating_mul(sizes.len()) > MAX_POINTS {
            return None;
        }
        let mut root = Branch::default();
        let mut rings = 1;
        for (i, v) in sizes.iter().enumerate() {
            let weight = v.as_f64().unwrap_or_default().abs();
            if weight == 0. {
                continue;
            }
            let mut cur = &mut root;
            for (d, level) in levels.iter().rev().enumerate() {
                let Some(label) = level
                    .get(i)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    break;
                };
                cur = cur.child(label)?;
                cur.weight += weight;
                rings = rings.max(d + 1);
            }
            cur.point.get_or_insert(i);
        }
        if root.children.is_empty() {
            return None;
        }
        root.weight = root.children.iter().map(|c| c.weight).sum();
        if !root.weight.is_finite() {
            return None;
        }
        let mut colors = HashMap::new();
        for t in levels
            .last()?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let i = colors.len();
            colors.entry(t).or_insert_with(|| self.palette(i));
        }
        let mut wedges = Vec::new();
        let mut out = Drawing::default();
        let size = self.px(self.body_pt()) * 0.8;
        let dim = self.w.min(self.h);
        let radius = (dim / 2. - (dim * 0.02).max(4.)).max(5.);
        let (cx, cy) = (self.w / 2., self.h / 2.);
        let hole = radius * 0.2;
        let thickness = (radius - hole) / rings as f64;
        // Depth first, with each parent's children drawn in descending
        // value order, carrying the parent's resolved color.
        let mut stack = vec![(&mut root, 0usize, -90., 360., self.palette(0))];
        while let Some((branch, depth, start, sweep, inherited)) = stack.pop() {
            let custom = branch
                .point
                .and_then(|i| arg(sb.list("pointColors"), i).as_str());
            let color = custom.unwrap_or(inherited);
            if color.len() > 64 {
                return None;
            }
            let hidden = custom.is_some_and(|s| {
                s.len() == 9
                    && s.starts_with('#')
                    && s.ends_with("00")
                    && s.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
            });
            if depth > 0 && !hidden {
                let d = depth as f64;
                wedges.push(json!({"cx":cx,"cy":cy,"innerR":hole+(d-1.)*thickness,"outerR":hole+d*thickness,"startDeg":start,"sweepDeg":sweep,"color":color}));
                let r = hole + (d - 0.5) * thickness;
                let angle = start + sweep / 2.;
                let w = self.measure(branch.label, size);
                let arc = (sweep / 360.) * 2. * PI * r;
                if w < arc * 0.9 && size < thickness * 0.9 {
                    let mut rot = angle + 90.;
                    while rot > 90. {
                        rot -= 180.;
                    }
                    while rot < -90. {
                        rot += 180.;
                    }
                    let rad = rot * PI / 180.;
                    let x =
                        cx + r * cos(angle * PI / 180.) - w / 2. * cos(rad) + size / 2. * sin(rad);
                    let y =
                        cy + r * sin(angle * PI / 180.) - w / 2. * sin(rad) - size / 2. * cos(rad);
                    out.labels.push(json!({"text":branch.label,"x":x,"y":y,"fontSizePx":size,"color":"#FFFFFF","rotationDeg":rot}));
                }
            }
            let mut offset = start;
            branch
                .children
                .sort_by(|a, b| b.weight.total_cmp(&a.weight));
            let mut items = Vec::new();
            for child in &mut branch.children {
                let span = child.weight / branch.weight * sweep;
                let fill = if depth == 0 {
                    colors.get(child.label).copied().unwrap_or(inherited)
                } else {
                    color
                };
                items.push((child, depth + 1, offset, span, fill));
                offset += span;
            }
            stack.extend(items.into_iter().rev());
        }
        out.wedges = Some(wedges);
        Some(out)
    }
}

fn ticks(axis: &Value, min: f64, max: f64) -> Axis {
    linear(
        axis.number("min", min),
        axis.number("max", max),
        axis.field("min").is_null(),
        axis.field("max").is_null(),
        Units {
            legacy: true,
            ..Units::default()
        },
    )
}
fn alpha(color: &str) -> String {
    let t = color.trim();
    if let Some(hex) = t
        .strip_prefix('#')
        .and_then(|v| v.get(..6))
        .and_then(|s| u32::from_str_radix(s, 16).ok())
    {
        format!(
            "rgba({}, {}, {}, 0.4)",
            hex >> 16,
            (hex >> 8) & 255,
            hex & 255
        )
    } else {
        t.into()
    }
}

impl Chart<'_> {
    pub(super) fn radar(&self) -> Option<Drawing> {
        let n = self
            .series
            .iter()
            .map(|s| s.list("values").len())
            .max()
            .unwrap_or_default()
            .max(self.categories.len());
        if n < 3 {
            return None;
        }
        let mut vals = self
            .series
            .iter()
            .flat_map(|s| s.list("values"))
            .filter_map(Value::as_f64)
            .peekable();
        vals.peek()?;
        let (lo, hi) = vals.fold((0f64, 0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let val = self.model.field("valAxis");
        let size = self.px(val.number("labelSizePt", self.body_pt()));
        let axis = ticks(val, lo, hi);
        let pad = (self.w.min(self.h) * 0.03).max(6.);
        let pos = self.model.text("legendPos");
        let leg_h = if matches!(pos, "t" | "b") {
            size * 1.6
        } else {
            0.
        };
        let max_w = self.widest_category(size);
        let side = if matches!(pos, "l" | "r" | "tr") {
            self.series
                .iter()
                .map(|s| self.measure(s.text("name"), size))
                .fold(0., f64::max)
                + size * 2.2
        } else {
            0.
        };
        let w = self.w - pad * 2. - side - max_w * 2.;
        let h = self.h - pad * 2. - leg_h - size * 2.4;
        let r = (w.min(h) / 2.).max(5.);
        let cx = pad + max_w + w / 2. + if pos == "l" { side } else { 0. };
        let cy = pad + size * 1.2 + if pos == "t" { leg_h } else { 0. } + h / 2.;
        let p = Plot {
            x: cx - r,
            y: cy - r,
            w: r * 2.,
        };
        let angle = |i: usize| -PI / 2. + (i as f64 / n as f64) * PI * 2.;
        let at = |i, v| {
            let a = angle(i);
            let radius = r * (v - axis.min)
                / if axis.max == axis.min {
                    1.
                } else {
                    axis.max - axis.min
                };
            [cx + cos(a) * radius, cy + sin(a) * radius]
        };
        let grid = val.field("gridColor").as_str().unwrap_or("#D9D9D9");
        let label = self.label_color();
        let cat = self
            .model
            .field("catAxis")
            .field("labelColor")
            .as_str()
            .unwrap_or(label);
        if grid.len() > 64 || cat.len() > 64 || n * axis.ticks.len() > 480_000 {
            return None;
        }
        let mut out = Drawing::default();
        for &t in &axis.ticks {
            if t == axis.min {
                continue;
            }
            let points = (0..n).flat_map(|i| at(i, t)).collect::<Vec<_>>();
            out.lines
                .push(json!({"points":points,"color":grid,"widthPx":1,"closed":true}));
        }
        for i in 0..n {
            let [x, y] = at(i, axis.max);
            out.grid
                .push(json!({"x1":cx,"y1":cy,"x2":x,"y2":y,"color":grid}));
        }
        for t in axis.ticks {
            let [x, y] = at(0, t);
            let text = num(t);
            out.label(
                &text,
                x - self.measure(&text, size) - 4.,
                y - size * 0.55,
                size * 0.9,
                label,
            );
        }
        for (i, category) in self.categories.iter().enumerate() {
            let text = category.as_str().unwrap_or_default();
            let a = angle(i);
            let x = cx + cos(a) * (r + size * 0.5);
            let y = cy + sin(a) * (r + size * 0.5);
            let w = self.measure(text, size);
            let ax = if cos(a) > 0.3 {
                x
            } else if cos(a) < -0.3 {
                x - w
            } else {
                x - w / 2.
            };
            let ay = if sin(a) > 0.3 {
                y
            } else if sin(a) < -0.3 {
                y - size
            } else {
                y - size * 0.55
            };
            out.label(text, ax, ay, size, cat);
        }
        let style = self.model.text("radarStyle");
        for (i, ser) in self.series.iter().enumerate() {
            let color = self.series_color(i);
            let mut points = Vec::new();
            for (j, v) in ser.list("values").iter().enumerate() {
                let Some(v) = v.as_f64() else {
                    continue;
                };
                let [x, y] = at(j, v);
                points.extend([x, y]);
                if ser.field("marker").as_bool().unwrap_or(style == "marker") {
                    out.markers
                        .push(json!({"x":x,"y":y,"r":self.px(3.).max(2.),"color":color}));
                }
            }
            if points.len() >= 6 {
                let mut line = json!({"points":points,"color":color,"widthPx":self.px(1.5).max(1.5),"closed":true});
                if style == "filled"
                    && let Some(obj) = line.as_object_mut()
                {
                    obj.insert("fill".into(), Value::String(alpha(color)));
                }
                out.lines.push(line);
            }
        }
        self.legend(&mut out, &p, size, pad)?;
        Some(out)
    }
}

fn points(ser: &Value) -> impl Iterator<Item = (usize, f64, f64)> + '_ {
    ser.list("values").iter().enumerate().filter_map(|(i, v)| {
        Some((
            i,
            arg(ser.list("xValues"), i)
                .as_f64()
                .unwrap_or((i + 1) as f64),
            v.as_f64()?,
        ))
    })
}
impl Chart<'_> {
    pub(super) fn data_label(
        &self,
        ser: &Value,
        i: usize,
        override_at: Option<&Value>,
        value: &str,
    ) -> String {
        if override_at.is_some_and(|o| o.flag("hidden"))
            || (override_at.is_none() && ser.flag("dLblOnlyPoints"))
        {
            return String::new();
        }
        if let Some(text) = override_at.and_then(|o| o.field("text").as_str()) {
            return text.into();
        }
        let mut parts = Vec::new();
        if override_at.map_or_else(|| self.model.flag("dataLabelSerName"), |o| o.flag("ser")) {
            parts.push(ser.text("name"));
        }
        if override_at.map_or_else(|| self.model.flag("dataLabelCatName"), |o| o.flag("cat")) {
            parts.push(arg(self.categories, i).as_str().unwrap_or_default());
        }
        if override_at.map_or_else(
            || !self.model.flag("dataLabelNoValue"),
            |o| o.flag("val") || o.flag("pct"),
        ) {
            parts.push(value);
        }
        parts.retain(|s| !s.is_empty());
        parts.join(", ")
    }
    pub(super) fn scatter(&self) -> Option<Drawing> {
        let m = self.model;
        let cat = m.field("catAxis");
        let val = m.field("valAxis");
        let size = self.px(val.number("labelSizePt", self.body_pt()));
        let mut pts = self.series.iter().flat_map(points).peekable();
        pts.peek()?;
        let (xmin, xmax, ymin, ymax) = pts
            .fold((0f64, 0f64, 0f64, 0f64), |(a, b, c, d), (_, x, y)| {
                (a.min(x), b.max(x), c.min(y), d.max(y))
            });
        let bubbles = self
            .series
            .iter()
            .any(|s| !s.list("bubbleSizes").is_empty());
        let scale = m.number("bubbleScale", 100.) / 100.;
        let axis = |ax: &Value, lo, hi| {
            let extra = if bubbles {
                (hi - lo) * 0.25 * scale / 2.
            } else {
                0.
            };
            ticks(ax, lo - if lo < 0. { extra } else { 0. }, hi + extra)
        };
        let tx = axis(cat, xmin, xmax);
        let ty = axis(val, ymin, ymax);
        let pad = (self.w * 0.01).max(4.);
        let pos = m.text("legendPos");
        let x = pad
            + ty.ticks
                .iter()
                .map(|&v| self.measure(&num(v), size))
                .fold(0., f64::max)
            + 10.;
        let y = pad + if pos == "t" { size * 1.6 + 4. } else { 0. } + size * 0.6;
        let w = (self.w - pad - size * 0.7 - x).max(10.);
        let h = (self.h - pad - size * 1.5 - if pos == "b" { size * 1.6 } else { 0. } - y).max(10.);
        let p = Plot { x, y, w };
        let ratio = |t: &Axis, v| (v - t.min) / if t.max == t.min { 1. } else { t.max - t.min };
        let x_of = |v| x + w * ratio(&tx, v);
        let y_of = |v| y + h * (1. - ratio(&ty, v));
        let mut out = Drawing::default();
        for (ax, t, vertical) in [(val, &ty, false), (cat, &tx, true)] {
            let grid = ax.text("gridColor");
            let color = if vertical {
                cat.field("labelColor")
                    .as_str()
                    .unwrap_or_else(|| self.label_color())
            } else {
                self.label_color()
            };
            if grid.len() > 64 || color.len() > 64 {
                return None;
            }
            for &v in &t.ticks {
                let (a, b) = if vertical { (x_of(v), y) } else { (x, y_of(v)) };
                if !grid.is_empty() && v != t.min {
                    let mut line = json!({"x1":a,"y1":b,"x2":if vertical{a}else{x+w},"y2":if vertical{y+h}else{b},"color":grid});
                    if ax.flag("gridDash")
                        && let Some(obj) = line.as_object_mut()
                    {
                        obj.insert("dash".into(), json!([4, 4]));
                    }
                    out.grid.push(line);
                }
                if !hidden(ax) {
                    let text = num(v);
                    let width = self.measure(&text, size);
                    let (lx, ly) = if vertical {
                        (a - width / 2., y + h + size * 0.35)
                    } else {
                        (x - 6. - width, b - size * 0.55)
                    };
                    out.label(&text, lx, ly, size, color);
                }
            }
        }
        let color = val
            .field("lineColor")
            .as_str()
            .or_else(|| cat.field("lineColor").as_str())
            .unwrap_or("#888888");
        let width = self.px(1.).max(1.);
        if !cat.flag("lineHidden") {
            out.axes
                .push(json!({"x1":x,"y1":y+h,"x2":x+w,"y2":y+h,"color":color,"widthPx":width}));
        }
        if !val.flag("lineHidden") {
            out.axes
                .push(json!({"x1":x,"y1":y,"x2":x,"y2":y+h,"color":color,"widthPx":width}));
        }
        let style = m.field("scatterStyle").as_str().unwrap_or("lineMarker");
        let smooth = style.starts_with("smooth");
        let line_w = self
            .px(if m.flag("hasStylePart") { 1.5 } else { 2.25 })
            .max(1.5);
        let marker = self.px(3.).max(2.);
        let largest = self
            .series
            .iter()
            .flat_map(|s| s.list("bubbleSizes"))
            .filter_map(Value::as_f64)
            .map(f64::abs)
            .fold(0., f64::max);
        let max_r = w.min(h) * 0.25 * scale / 2.;
        let label = m.field("defaultTextColor").as_str().unwrap_or("#404040");
        if label.len() > 64 {
            return None;
        }
        let mut bytes = 0;
        for (si, ser) in self.series.iter().enumerate() {
            let color = self.series_color(si);
            let sizes = ser.list("bubbleSizes");
            let has_marker = ser
                .field("marker")
                .as_bool()
                .unwrap_or(!matches!(style, "line" | "smooth" | "none"));
            let mut flat = Vec::new();
            let mut overrides = HashMap::new();
            for ov in ser.list("dLblOverrides") {
                if let Some(idx) = ov.field("idx").as_u64() {
                    overrides.entry(idx as usize).or_insert(ov);
                }
            }
            for (i, vx, vy) in points(ser) {
                let x = x_of(vx);
                let y = y_of(vy);
                flat.extend([x, y]);
                let s = arg(sizes, i).as_f64().unwrap_or_default().abs();
                let bubble = !sizes.is_empty() && largest > 0.;
                let r = if bubble && s > 0. {
                    max_r
                        * if m.flag("bubbleSizeIsWidth") {
                            s / largest
                        } else {
                            (s / largest).sqrt()
                        }
                } else {
                    marker
                };
                if if bubble { s > 0. } else { has_marker } {
                    out.markers.push(json!({"x":x,"y":y,"r":r,"color":color}));
                }
                if let Some(cell) = arg(ser.list("pointLabels"), i)
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    out.label(cell, x + r + 4., y - size * 0.55, size * 0.9, label);
                }
                if ser
                    .field("dataLabels")
                    .as_bool()
                    .unwrap_or(m.flag("dataLabels"))
                {
                    let text =
                        self.data_label(ser, i, overrides.get(&i).copied(), &num(round12(vy)));
                    bytes += text.len();
                    if bytes > 4_000_000 {
                        return None;
                    }
                    if !text.is_empty() {
                        out.label(
                            &text,
                            x - self.measure(&text, size * 0.9) / 2.,
                            y - size * 1.3,
                            size * 0.9,
                            label,
                        );
                    }
                }
            }
            if (smooth || style.starts_with("line")) && sizes.is_empty() && flat.len() >= 4 {
                let mut line = json!({"points":flat,"color":color,"widthPx":line_w});
                if (smooth || ser.flag("smooth"))
                    && let Some(obj) = line.as_object_mut()
                {
                    obj.insert("smooth".into(), Value::Bool(true));
                }
                out.lines.push(line);
            }
        }
        self.legend(&mut out, &p, size, pad)?;
        Some(out)
    }
}
