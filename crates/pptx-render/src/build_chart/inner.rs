//! Cartesian frame, axis labels, overlaid and stacked series.
use super::common::{self, Axis, cjk};
use super::data_table::{Table, format};
use super::hbar::{Bars, Data, Label};
use super::{Chart, ChartFields, Drawing, hidden, no_reserve, num, put, title_space};
use crate::wire::arg;
use jscompat::{math_cos as cos, math_sin as sin, number_to_string as js};
use serde_json::{Value, json};
use std::f64::consts::PI;

struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    depth: f64,
    n: usize,
    rev: bool,
    reverse_cat: bool,
}
impl Frame {
    fn slot(&self) -> f64 {
        self.w / self.n as f64
    }
    fn center(&self, i: usize) -> f64 {
        let j = if self.reverse_cat { self.n - 1 - i } else { i };
        self.x + (j as f64 + 0.5) * self.slot()
    }
    fn project(&self, axis: &Axis, v: f64, reverse: bool, log: bool) -> f64 {
        let (v, lo, hi) = if log {
            (
                libm::log(v.max(axis.min)),
                libm::log(axis.min),
                libm::log(axis.max),
            )
        } else {
            (v, axis.min, axis.max)
        };
        let f = (v - lo) / if hi == lo { 1. } else { hi - lo };
        self.y + self.h * if reverse { f } else { 1. - f }
    }
}
fn dash(style: &str, width: f64) -> Vec<f64> {
    let units: &[u8] = match style {
        "dot" => &[1, 3],
        "sysDot" => &[1, 1],
        "sysDash" => &[3, 1],
        "lgDash" => &[8, 3],
        "dashDot" => &[4, 3, 1, 3],
        "lgDashDot" => &[8, 3, 1, 3],
        "lgDashDotDot" => &[8, 3, 1, 3, 1, 3],
        "sysDashDot" => &[3, 1, 1, 1],
        "sysDashDotDot" => &[3, 1, 1, 1, 1, 1],
        _ => &[4, 3],
    };
    units
        .iter()
        .map(|&n| f64::from(n) * width.max(1.))
        .collect()
}

fn labels(axis: &Axis, a: &Value, percent: bool, log: bool) -> Vec<String> {
    axis.ticks
        .iter()
        .map(|&v| {
            if percent {
                num(v) + "%"
            } else if !a.text("numFmt").is_empty() {
                format(v, a.text("numFmt"))
            } else if log {
                js(v)
            } else {
                num(v)
            }
        })
        .collect()
}

struct Legend {
    size: f64,
    bold: bool,
    col: f64,
    side: f64,
    overlay: f64,
    title_top: f64,
    pad: f64,
}
impl Chart<'_> {
    fn cartesian_legend(&self, out: &mut Drawing, f: &Frame, l: Legend) -> Option<()> {
        let m = self.model;
        let pos = m.text("legendPos");
        if pos.is_empty() || !self.series.iter().any(|s| !s.text("name").is_empty()) {
            return Some(());
        }
        let order = if let Some(v) = m.field("legendOrder").as_array() {
            v.iter()
                .filter_map(|v| v.as_u64().map(|v| v as usize))
                .collect::<Vec<_>>()
        } else {
            (0..self.series.len()).collect()
        };
        let size = l.size;
        let key = size
            * if order
                .iter()
                .any(|&i| self.series.get(i).is_some_and(|s| self.kind(s) == "line"))
            {
                2.25
            } else {
                0.5
            };
        let mut bytes = 0;
        let mut items = Vec::new();
        for i in order {
            let name = arg(self.series, i).text("name");
            bytes += name.len();
            if bytes > 4_000_000 {
                return None;
            }
            items.push((
                i,
                name,
                key + 4. + self.label_width(name, size, l.bold) + size * 0.5,
            ));
        }
        let horizontal = matches!(pos, "t" | "b");
        let pad = l.pad;
        let (x, y, w, h) = if horizontal {
            let total = items.iter().map(|it| it.2).sum::<f64>();
            (
                ((self.w - total) / 2.).max(pad),
                if pos == "t" {
                    pad + l.title_top
                } else {
                    self.h - pad - size * 1.2
                },
                total,
                size * 1.2,
            )
        } else {
            let height = items.len() as f64 * size * 1.5;
            let x = if m.flag("legendOverlay") {
                l.overlay.max(f.x + 4.)
            } else {
                f.x + f.w + 8. + l.side
            };
            (
                x,
                if pos == "tr" {
                    f.y
                } else {
                    (f.y + (f.h - height) / 2.).max(pad)
                },
                l.col,
                height,
            )
        };
        let layout = m.field("legendLayout");
        let position = |axis: &str, mode: &str, auto: f64, extent: f64, block: f64| {
            let p = layout.field(axis).as_f64().map_or(auto, |v| {
                if layout.text(mode) == "edge" {
                    v * extent
                } else {
                    auto + v * extent
                }
            });
            p.max(pad).min((extent - block - pad).max(pad))
        };
        let mut x = position("x", "xMode", x, self.w, w);
        let mut y = position("y", "yMode", y, self.h, h);
        let label = m
            .field("legendColor")
            .as_str()
            .unwrap_or_else(|| self.label_color());
        for (i, text, width) in items {
            let color = self.series_color(i);
            if let Some(s) = self.series.get(i)
                && self.kind(s) == "line"
            {
                let cy = y + size * 0.55;
                out.lines.push(json!({"points":[x,cy,x+key,cy],"color":color,"widthPx":self.px(2.25).max(1.5)}));
                if s.flag("marker") {
                    out.markers
                        .push(json!({"x":x+key/2.,"y":cy,"r":size*0.28,"color":color}));
                }
            } else {
                out.swatches
                    .push(json!({"x":x,"y":y+size*0.3,"w":key,"h":size*0.5,"color":color}));
            }
            out.label(text, x + key + 4., y, size, label);
            if l.bold {
                put(out.labels.last_mut()?, "bold", true);
            }
            if horizontal {
                x += width;
            } else {
                y += size * 1.5;
            }
        }
        Some(())
    }

    fn lines(&self, out: &mut Drawing, f: &Frame, d: &Data<'_>) -> Option<()> {
        let m = self.model;
        let width = self
            .px(if m.flag("hasStylePart") { 1.5 } else { 2.25 })
            .max(1.5);
        let mut area = vec![0.; f.n];
        let mut lines = vec![0.; f.n];
        let mut totals = vec![0.; f.n];
        if d.percent {
            for s in self.series.iter().filter(|s| self.kind(s) == "area") {
                for (v, total) in s.list("values").iter().zip(&mut totals) {
                    *total += v.as_f64().unwrap_or_default().abs();
                }
            }
        }
        let project = |v, secondary| {
            if secondary && let Some(axis) = &d.second {
                f.project(axis, v, m.field("valAxis2").flag("reversed"), false)
            } else {
                f.project(
                    &d.axis,
                    v,
                    f.rev,
                    !m.field("valAxis").field("logBase").is_null(),
                )
            }
        };
        for (si, s) in self.series.iter().enumerate() {
            let kind = self.kind(s);
            if kind == "bar" {
                continue;
            }
            let color = self.series_color(si);
            let sec = d.second.is_some() && self.secondary(s);
            let vals = s.list("values");
            let mut points = Vec::new();
            if kind == "area" && d.stacked && !sec {
                let mut bottom = Vec::new();
                for (i, (sum, &total)) in area.iter_mut().zip(&totals).enumerate() {
                    let raw = arg(vals, i).as_f64();
                    let v = raw.unwrap_or_default();
                    let x = f.center(i);
                    let y0 = project(*sum, false);
                    bottom.push([x, y0]);
                    *sum += if d.percent {
                        v / if total == 0. { 1. } else { total } * 100.
                    } else {
                        v
                    };
                    let y1 = project(*sum, false);
                    points.extend([x, y1]);
                    if let Some(v) = raw {
                        self.point_label(
                            out,
                            d,
                            Label {
                                si,
                                i,
                                x,
                                y: (y0 + y1) / 2. - d.label_size * 0.55,
                                v,
                                inside: true,
                            },
                        );
                    }
                }
                points.extend(bottom.into_iter().rev().flatten());
                out.lines.push(
                    json!({"points":points,"color":color,"widthPx":1,"closed":true,"fill":color}),
                );
                continue;
            }
            let stack = kind == "line" && d.stacked && !sec && m.text("kind") == "line";
            for (i, (value, sum)) in vals.iter().zip(&mut lines).enumerate() {
                let Some(v) = value.as_f64() else {
                    continue;
                };
                let x = f.center(i);
                let y = project(
                    if stack {
                        *sum += d.scaled(i, v);
                        *sum
                    } else {
                        v
                    },
                    sec,
                );
                points.extend([x, y]);
                if kind == "line" && s.flag("marker") {
                    out.markers
                        .push(json!({"x":x,"y":y,"r":self.px(3.).max(2.),"color":color}));
                }
                self.point_label(
                    out,
                    d,
                    Label {
                        si,
                        i,
                        x,
                        y: y - d.label_size * 1.3,
                        v,
                        inside: false,
                    },
                );
            }
            if points.len() < 4 || s.flag("fromStock") {
                continue;
            }
            if kind == "area" {
                let a = if sec { d.second.as_ref()? } else { &d.axis };
                let base = project(a.min.max(0.).min(a.max), sec);
                let first = *points.first()?;
                let last = *points.get(points.len() - 2)?;
                points.splice(0..0, [first, base]);
                points.extend([last, base]);
                out.lines.push(
                    json!({"points":points,"color":color,"widthPx":1,"closed":true,"fill":color}),
                );
            } else {
                let w = s
                    .field("lineWidthPt")
                    .as_f64()
                    .filter(|&v| v != 0.)
                    .map_or(width, |pt| self.px(pt).max(1.));
                let mut line = json!({"points":points,"color":color,"widthPx":w});
                if s.flag("smooth") {
                    put(&mut line, "smooth", true);
                }
                if !s.text("dash").is_empty() {
                    put(&mut line, "dash", json!(dash(s.text("dash"), w)));
                }
                out.lines.push(line);
            }
        }
        let stock = m.field("stock");
        if !stock.is_null() {
            let s = self
                .series
                .iter()
                .filter(|s| s.flag("fromStock"))
                .collect::<Vec<_>>();
            if s.len().saturating_mul(f.n) > super::MAX_POINTS * 4 {
                return None;
            }
            let sec = s.first().is_some_and(|s| self.secondary(s));
            let width = self.px(1.).max(1.);
            let bar = f.slot() / (1. + stock.number("gapWidthPct", 150.) / 100.);
            for i in 0..f.n {
                let vals = s
                    .iter()
                    .filter_map(|s| arg(s.list("values"), i).as_f64())
                    .collect::<Vec<_>>();
                if vals.len() < 2 {
                    continue;
                }
                let x = f.center(i);
                if stock.flag("hiLowLines") {
                    let high = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let low = vals.iter().copied().fold(f64::INFINITY, f64::min);
                    out.axes.push(json!({"x1":x,"y1":project(high,sec),"x2":x,"y2":project(low,sec),"color":"#000000","widthPx":width}));
                }
                if s.len() >= 4
                    && stock.flag("upDownBars")
                    && let Some(open) = arg(s.first()?.list("values"), i).as_f64()
                    && let Some(close) = arg(s.last()?.list("values"), i).as_f64()
                    && open != close
                {
                    let y = project(open.max(close), sec);
                    let b = project(open.min(close), sec);
                    out.lines.push(json!({"points":[x-bar/2.,y,x+bar/2.,y,x+bar/2.,b,x-bar/2.,b],"color":"#000000","widthPx":width,"closed":true,"fill":if close>=open{"#FFFFFF"}else{"#404040"}}));
                }
            }
        }
        Some(())
    }
}
impl Chart<'_> {
    fn minor<'b>(&self, a: &'b Value) -> Option<&'b str> {
        a.field("minorGridColor").as_str().or_else(|| {
            (a.flag("minorGridAuto") && !self.model.flag("hasStylePart")).then_some("#B7B7B7")
        })
    }
    fn grid_line(&self, out: &mut Drawing, a: &Value, minor: bool, [x, y, r, b]: [f64; 4]) {
        let color = if minor { self.minor(a) } else { self.major(a) };
        let Some(color) = color.filter(|s| !s.is_empty()) else {
            return;
        };
        let mut line = json!({"x1":x,"x2":r,"y1":y,"y2":b,"color":color});
        let width = a.number(
            if minor {
                "minorGridWidthEmu"
            } else {
                "gridWidthEmu"
            },
            0.,
        );
        let w = if width != 0. {
            let w = crate::coords::px(width, self.scale).max(0.75);
            put(&mut line, "widthPx", w);
            w
        } else {
            1.
        };
        if !minor && a.flag("gridDash") {
            put(&mut line, "dash", json!(dash(a.text("gridDashVal"), w)));
        }
        out.grid.push(line);
    }
    pub(super) fn inner(&self, title_top: f64) -> Option<Drawing> {
        let m = self.model;
        let [val, cat, sec, dt, layout] =
            ["valAxis", "catAxis", "valAxis2", "dataTable", "plotLayout"].map(|k| m.field(k));
        let pt = val.number("labelSizePt", self.body_pt());
        let sz = self.px(pt);
        let color = self.label_color();
        let table = !dt.is_null();
        let font = self.px(dt.number("sizePt", cat.number("labelSizePt", pt)));
        let cat_color = cat.field("labelColor").as_str().unwrap_or(color);
        let cc = dt.field("textColor").as_str().unwrap_or(cat_color);
        let pitch = font * if table { 1.6 } else { 1.2 };
        let spacing = self.px(cat.number("labelSpcPt", 0.));
        let measure = |s: &str| {
            let rest = s.chars().filter(|&c| !cjk(c)).collect::<String>();
            let count = s.chars().filter(|&c| cjk(c)).count();
            (if rest.is_empty() {
                0.
            } else {
                self.measure(&rest, font)
            }) + count as f64 * font
                + spacing * s.encode_utf16().count() as f64
        };
        let cats = self.categories(cat.flag("labelCaps"));
        let d = self.data(false, sz)?;
        let mut out = Drawing::default();
        let second = d.second.is_some();
        let pad = (self.w * 0.01).max(4.);
        let pos = m.text("legendPos");
        let size = self.px(m.number("legendPt", pt));
        let bold = m.flag("legendBold");
        let lay = m.field("legendLayout");
        let left = lay.text("yMode") == "edge"
            && lay
                .field("y")
                .as_f64()
                .is_some_and(|v| (v > 0.5) != (pos == "b"));
        let overlay = m.flag("legendOverlay");
        let lh = if matches!(pos, "t" | "b") && !overlay && !left {
            size * 1.6
        } else {
            0.
        };
        let col = if matches!(pos, "l" | "r" | "tr")
            && self.series.iter().any(|s| !s.text("name").is_empty())
        {
            size * 0.5
                + 4.
                + self
                    .series
                    .iter()
                    .map(|s| self.label_width(s.text("name"), size, bold))
                    .fold(0., f64::max)
                + 8.
        } else {
            0.
        };
        let lw = if overlay { 0. } else { col };
        let log = val.field("logBase").is_number();
        let ticks = labels(&d.axis, val, d.percent, log);
        let widest =
            |v: &[String], size| v.iter().map(|t| self.measure(t, size)).fold(0., f64::max);
        let label_w = if no_reserve(val) {
            0.
        } else if val.flag("tickLblGarbage") {
            self.measure(&format(0., val.text("numFmt")), sz) * 1.2
        } else {
            widest(&ticks, sz)
        };
        let vt = self.title_size(val, sz);
        let tw = if title_space(val) {
            vt * 1.2 + sz * 0.7
        } else {
            0.
        };
        let fs2 = self.px(sec.number("labelSizePt", pt));
        let labels2 = d
            .second
            .as_ref()
            .map(|a| labels(a, sec, false, false))
            .unwrap_or_default();
        let w2 = widest(&labels2, fs2);
        let vt2 = self.title_size(sec, fs2);
        let tw2 = if second && title_space(sec) {
            vt2 * 1.2 + fs2 * 0.7
        } else {
            0.
        };
        let gap = if no_reserve(val) { 6. } else { sz * 0.95 };
        let right = !m.flag("pseudo3D")
            && !second
            && (cat.flag("reversed") != (val.text("crosses") == "max"));
        let side = tw + label_w + gap;
        let fs = if table {
            self.px(dt.number("sizePt", self.body_pt()))
        } else {
            0.
        };
        let row = fs * 2.;
        let rows = self.series.len() as f64;
        let key = if table { self.table_key(fs) } else { 0. };
        let x = pad + (if right { sz * 0.7 } else { side }).max(key);
        let y = (if table { 0. } else { pad })
            + if pos == "t" { lh + 4. } else { 0. }
            + if no_reserve(val) { 0. } else { sz * 0.6 };
        let r = self.w
            - pad
            - if second {
                w2 + tw2 + 10.
            } else if right {
                side
            } else {
                sz * 0.7
            }
            - lw;
        let n = d.n;
        let widest = cats.iter().map(|s| measure(s)).fold(1., f64::max);
        let skip = cat.number("tickLblSkip", 1.).max(1.);
        let slot = (r - x).max(10.) / n as f64 * skip;
        let rot = cat.field("labelRotDeg").as_f64();
        let limit = if cats.iter().any(|t| t.chars().any(cjk)) {
            (self.h * 0.35 / (font * 1.2)).floor().max(3.)
        } else {
            3.
        };
        let wrap = |w: f64| {
            if rot.is_some() || n < 2 || widest <= w * 1.05 {
                return None;
            }
            let lines = cats
                .iter()
                .map(|s| common::wrap(s, w * 0.95, measure))
                .collect::<Vec<_>>();
            (lines
                .iter()
                .all(|ls| ls.len() as f64 <= limit && ls.iter().all(|l| measure(l) <= w * 1.05))
                && lines.iter().any(|ls| ls.len() > 1))
            .then_some(lines)
        };
        let wrapped = wrap(slot);
        let rotate = |w, wrapped: bool| {
            rot.map_or(
                !wrapped && n > 1 && widest > w * if cat.flag("isDate") { 1. } else { 1.3 },
                |v| v != 0.,
            )
        };
        let deg = rot.filter(|&v| v != 0.).unwrap_or(-45.);
        let rad = deg.abs() * PI / 180.;
        let (s, c) = (sin(rad), cos(rad));
        let band = (self.h - rows * row / 2.) * 0.4;
        let rotated = rotate(slot, wrapped.is_some());
        let reserve = if rotated {
            (widest * s.abs() + font * c.abs()).min(band) + font * 0.2
        } else {
            pitch
                * wrapped
                    .as_ref()
                    .and_then(|w| w.iter().map(Vec::len).max())
                    .unwrap_or(1) as f64
                + font * if table { 1.05 } else { 0.9 }
        };
        let grouped = !m.field("categoryGroups").is_null();
        let zero = d.axis.min < 0.
            && d.axis.max > 0.
            && cat.text("tickLblPos") != "low"
            && !no_reserve(cat)
            && !rotated
            && !table
            && !grouped
            && layout.is_null()
            && !m.flag("pseudo3D");
        let ct = self.title_size(cat, font);
        let tg = if title_space(cat) {
            ct * 1.2 + font * 0.4
        } else {
            0.
        };
        let gh = if grouped && !no_reserve(cat) {
            font * 1.5
        } else {
            0.
        };
        let legend_bottom = if pos == "b" { lh } else { 0. };
        let b = self.h
            - (if table { 0. } else { pad })
            - (if no_reserve(cat) || zero { 0. } else { reserve })
            - (if zero { sz * 0.6 } else { 0. })
            - gh
            - tg
            - rows * row
            - legend_bottom;
        let mut f = Frame {
            x,
            y,
            w: (r - x).max(10.),
            h: (b - y).max(10.),
            n,
            depth: 0.,
            rev: val.flag("reversed"),
            reverse_cat: cat.flag("reversed"),
        };
        if !table && !layout.is_null() {
            let lx = layout.number("x", 0.);
            f.x = (lx * self.w).max(if right || no_reserve(val) {
                0.
            } else {
                label_w + gap
            });
            f.y = layout.number("y", 0.) * self.h;
            f.w = ((lx + layout.number("w", 0.)) * self.w - f.x).max(10.);
            f.h = (layout.number("h", 0.) * self.h).max(10.);
        }
        if m.flag("pseudo3D") && !d.bars.is_empty() && m.text("kind") == "bar" {
            let bar = f.slot()
                / ((if d.stacked { 1. } else { d.bars.len() as f64 })
                    + m.number("gapWidthPct", 150.) / 100.);
            f.depth = (bar * 0.8).min(f.w * 0.06).min(f.h * 0.15);
            f.x += f.depth;
            f.y += f.depth;
            f.w -= f.depth * 3.;
            f.h -= f.depth;
        }
        let y_of = |v| f.project(&d.axis, v, f.rev, log);
        let gx = f.x + f.depth * 0.5;
        let gy = f.y - f.depth;
        let end = f.x + f.w;
        let bottom = f.y + f.h;
        let border = m.field("plotBorder");
        if !m.field("plotFill").is_null() || !border.is_null() {
            let mut rect = json!({"x":gx,"y":gy,"w":f.w,"h":f.h});
            if !border.is_null() {
                put(&mut rect, "borderColor", border.text("color"));
                put(
                    &mut rect,
                    "borderWidthPx",
                    crate::coords::px(border.number("widthEmu", 0.), self.scale).max(0.75),
                );
            }
            out.rect = Some(rect);
        }
        if self.minor(val).is_some() {
            let a = &d.axis;
            let minors = if log {
                common::log_minors(a.min, a.max, val.number("logBase", 10.))
            } else {
                common::linear_minors(
                    a.min,
                    a.max,
                    json!(a.ticks).as_array()?,
                    val.field("minorUnit").as_f64(),
                )
            };
            for v in minors {
                let y = y_of(v) - f.depth;
                self.grid_line(&mut out, val, true, [gx, y, gx + f.w, y]);
            }
        }
        for (&v, t) in d.axis.ticks.iter().zip(&ticks) {
            let y = y_of(v) - f.depth;
            self.grid_line(&mut out, val, false, [gx, y, gx + f.w, y]);
            if !hidden(val) {
                out.label(
                    t,
                    if right {
                        end + gap
                    } else {
                        gx - gap - self.measure(t, sz)
                    },
                    y - sz * 0.55,
                    sz,
                    color,
                );
                if val.flag("labelBold") {
                    put(out.labels.last_mut()?, "bold", true);
                }
            }
        }
        let axis = val
            .field("lineColor")
            .as_str()
            .or_else(|| cat.field("lineColor").as_str())
            .unwrap_or("#888888");
        let aw = self.px(1.).max(1.);
        let cross = if f.depth != 0. {
            bottom
        } else {
            y_of(d.axis.min.max(0.).min(d.axis.max))
        };
        if !cat.flag("lineHidden") {
            out.axes
                .push(json!({"x1":f.x,"x2":end,"y1":cross,"y2":cross,"widthPx":aw,"color":axis}));
        }
        if !val.flag("hidden") && !val.flag("lineHidden") {
            let x = if right { end } else { gx };
            out.axes
                .push(json!({"x1":x,"x2":x,"y1":gy,"y2":gy+f.h,"widthPx":aw,"color":axis}));
        }
        if let Some(a) = &d.second {
            let color = sec.field("labelColor").as_str().unwrap_or(color);
            if !sec.flag("lineHidden") {
                out.axes.push(json!({"x1":end,"x2":end,"y1":f.y,"y2":bottom,"widthPx":aw,"color":sec.field("lineColor").as_str().unwrap_or(axis)}));
            }
            for (&v, t) in a.ticks.iter().zip(&labels2) {
                out.label(
                    t,
                    end + 6.,
                    f.project(a, v, sec.flag("reversed"), false) - fs2 * 0.55,
                    fs2,
                    color,
                );
            }
            self.axis_title(&mut out, sec, vt2, color, |w| {
                (self.w - pad, f.y + f.h / 2. - w / 2., 90)
            });
        }
        self.axis_title(&mut out, cat, ct, cat_color, |w| {
            (
                f.x + (f.w - w) / 2.,
                self.h - pad - legend_bottom - ct * 1.2,
                0,
            )
        });
        self.axis_title(&mut out, val, vt, color, |w| {
            (
                if right {
                    self.w - pad - lw - vt * 1.2
                } else {
                    pad
                },
                f.y + f.h / 2. + w / 2.,
                -90,
            )
        });
        let slot = f.slot();
        let step = (cat.number("tickMarkSkip", 1.) as usize).clamp(1, n + 1);
        for i in (0..=n).step_by(step) {
            let x = gx + i as f64 * slot;
            if i > 0 {
                self.grid_line(&mut out, cat, false, [x, gy, x, gy + f.h]);
            }
            if i < n {
                let x = x + slot / 2.;
                self.grid_line(&mut out, cat, true, [x, gy, x, gy + f.h]);
            }
        }
        let wrapped = wrap(slot * skip);
        let rotated = rotate(slot * skip, wrapped.is_some());
        let base = if zero { cross } else { bottom };
        if !hidden(cat) {
            for (i, t) in cats.iter().enumerate() {
                if i as f64 % skip != 0. {
                    continue;
                }
                let x = f.center(i);
                let start = out.labels.len();
                if rotated {
                    let max_w = if s > 0.01 {
                        (band - font * c) / s
                    } else {
                        f64::INFINITY
                    };
                    let t = common::truncate(t, max_w, measure);
                    let w = measure(&t);
                    out.label(
                        &t,
                        x - (if deg < 0. { w * c } else { 0. }) - font * 0.5,
                        bottom + font * 0.15 + if deg < 0. { w * s } else { 0. },
                        font,
                        cc,
                    );
                    put(out.labels.last_mut()?, "rotationDeg", deg);
                } else {
                    let lines = wrapped
                        .as_ref()
                        .and_then(|a| a.get(i))
                        .map_or(std::slice::from_ref(t), Vec::as_slice);
                    let y = if table {
                        base + (reserve - pitch * lines.len() as f64) / 2.
                    } else if zero && f.rev {
                        base - font * (1.75 + 1.2 * (lines.len() as f64 - 1.))
                    } else {
                        base + font * 0.75
                    };
                    for (j, line) in lines.iter().enumerate() {
                        out.label(line, x - measure(line) / 2., y + j as f64 * pitch, font, cc);
                    }
                }
                for label in out.labels.get_mut(start..)? {
                    if cat.flag("labelBold") {
                        put(label, "bold", true);
                    }
                    if spacing != 0. {
                        put(label, "letterSpacingPx", spacing);
                    }
                }
            }
        }
        if table && rows > 0. {
            self.table(
                &mut out,
                Table {
                    header_top: bottom,
                    rows_top: bottom + (if no_reserve(cat) { 0. } else { reserve }) + gh,
                    row_h: row,
                    size: fs,
                    left: f.x - key.min(f.x - pad),
                    x: f.x,
                    width: f.w,
                    n,
                    reverse: f.reverse_cat,
                    color: cc,
                    line_width: self.px(2.25).max(1.5),
                    header: &[],
                },
            )?;
        }
        if !hidden(cat) {
            let groups = m.list("categoryGroups");
            for (i, g) in groups.iter().enumerate() {
                let start = g.number("start", 0.);
                let end = arg(groups, i + 1).number("start", n as f64);
                let (lo, hi) = if f.reverse_cat {
                    (n as f64 - end, n as f64 - start)
                } else {
                    (start, end)
                };
                let t = g.text("label");
                out.label(
                    t,
                    f.x + (lo + hi) / 2. * slot - self.measure(t, font) / 2.,
                    bottom + reserve + font * 0.35,
                    font,
                    cc,
                );
                if start > 0. {
                    let x = f.x + if f.reverse_cat { hi } else { start } * slot;
                    out.axes.push(json!({"x1":x,"x2":x,"y1":bottom,"y2":bottom+reserve+font*1.5,"widthPx":1,"color":cat.field("lineColor").as_str().unwrap_or("#888888")}));
                }
            }
        }
        self.bars(
            &mut out,
            &d,
            Bars {
                origin: f.x,
                slot,
                depth: f.depth,
                project: &y_of,
            },
        )?;
        self.lines(&mut out, &f, &d)?;
        let overlay = if second {
            self.w - pad - col + 6.
        } else {
            self.w - pad - if right { side } else { sz * 0.7 } - col + 8.
        };
        let side = if second {
            w2 + tw2 + 8.
        } else if right {
            side
        } else {
            0.
        };
        self.cartesian_legend(
            &mut out,
            &f,
            Legend {
                size,
                bold,
                col,
                side,
                overlay,
                title_top,
                pad,
            },
        )?;
        Some(out)
    }
}
