//! Column and horizontal-bar layout. Both orientations share stacking,
//! value ranges, data labels and bar sizing.
use super::common::{Axis, Units, linear, log_ticks};
use super::data_table::{Table, format};
use super::{
    Chart, ChartFields, Drawing, MAX_POINTS, Plot, hidden, no_reserve, num, put, title_space,
};
use crate::wire::arg;
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) struct Data<'a> {
    pub axis: Axis,
    pub second: Option<Axis>,
    pub percent: bool,
    pub stacked: bool,
    pub totals: Vec<f64>,
    pub bars: Vec<usize>,
    pub n: usize,
    pub label_size: f64,
    overrides: HashMap<(usize, usize), &'a Value>,
    horizontal: bool,
}
impl Data<'_> {
    pub fn scaled(&self, i: usize, v: f64) -> f64 {
        if self.percent {
            v / self
                .totals
                .get(i)
                .copied()
                .filter(|&t| t != 0.)
                .unwrap_or(1.)
                * 100.
        } else {
            v
        }
    }
}
pub(super) struct Label {
    pub si: usize,
    pub i: usize,
    pub x: f64,
    pub y: f64,
    pub v: f64,
    pub inside: bool,
}
impl Chart<'_> {
    pub(super) fn secondary(&self, s: &Value) -> bool {
        s.flag("secondaryAxis") && self.kind(s) != "bar"
    }
    pub(super) fn data(&self, horizontal: bool, size: f64) -> Option<Data<'_>> {
        let m = self.model;
        let val = m.field("valAxis");
        let val2 = m.field("valAxis2");
        let percent = m.text("grouping") == "percentStacked";
        let stacked = percent || m.text("grouping") == "stacked";
        let n = self.categories.len().max(1);
        let count = self
            .series
            .iter()
            .map(|s| s.list("values").len())
            .max()?
            .max(n);
        let mut totals = vec![0.; count];
        let mut bars = Vec::new();
        let mut overrides = HashMap::new();
        let stack = |s: &Value| {
            horizontal
                || matches!(self.kind(s), "bar" | "area")
                || (m.text("kind") == "line" && self.kind(s) == "line")
        };
        let mut pri = Vec::new();
        let mut sec = Vec::new();
        let mut bytes = 0usize;
        for (i, s) in self.series.iter().enumerate() {
            if horizontal || self.kind(s) == "bar" {
                bars.push(i);
            }
            for ov in s.list("dLblOverrides") {
                if let Some(idx) = ov.field("idx").as_u64() {
                    overrides.entry((i, idx as usize)).or_insert(ov);
                }
            }
            let vals = s.list("values");
            if s.field("dataLabels")
                .as_bool()
                .unwrap_or(m.flag("dataLabels"))
            {
                bytes = bytes.saturating_add(
                    (s.text("name").len()
                        + s.text("dataLabelFill").len()
                        + s.text("dataLabelBorder").len())
                    .saturating_mul(vals.len()),
                );
                if bytes > 8_000_000 {
                    return None;
                }
            }
            let series = if !horizontal && self.secondary(s) {
                &mut sec
            } else {
                &mut pri
            };
            for (v, sum) in vals.iter().zip(&mut totals) {
                let Some(v) = v.as_f64() else {
                    continue;
                };
                series.push(v);
                if stack(s) {
                    *sum += v.abs();
                }
            }
        }
        if pri.is_empty() {
            pri = std::mem::take(&mut sec);
        }
        if pri.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = (0f64, 0f64);
        if stacked {
            if self.series.len().saturating_mul(count) > MAX_POINTS * 4 {
                return None;
            }
            for (i, &total) in totals.iter().enumerate() {
                let (mut neg, mut pos) = (0., 0.);
                for s in self.series {
                    let Some(v) = arg(s.list("values"), i).as_f64() else {
                        continue;
                    };
                    if stack(s) {
                        let v = if percent && total != 0. {
                            v / total * 100.
                        } else {
                            v
                        };
                        neg += v.min(0.);
                        pos += v.max(0.);
                    } else if sec.is_empty() || !self.secondary(s) {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
                lo = lo.min(neg);
                hi = hi.max(pos);
            }
        } else {
            for &v in &pri {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        if percent {
            hi = 100.;
            lo = if lo < 0. { -100. } else { 0. };
        }
        let cap = if horizontal {
            (self.w / (size * 4.5)).floor().clamp(2., 8.)
        } else {
            (self.h / (size * 1.75)).floor().clamp(3., 10.)
        };
        let axis_of = |a: &Value, lo, hi, pct: bool| {
            linear(
                a.number("min", lo),
                a.number("max", hi),
                a.field("min").is_null() && !pct,
                a.field("max").is_null() && !pct,
                Units {
                    legacy: horizontal,
                    max_intervals: Some(cap),
                    major_unit: a.field("majorUnit").as_f64(),
                    no_headroom: false,
                },
            )
        };
        let axis = if !horizontal && let Some(base) = val.field("logBase").as_f64() {
            log_ticks(
                pri.into_iter()
                    .filter(|&x| x > 0.)
                    .fold(f64::INFINITY, f64::min),
                hi,
                val.field("min").as_f64(),
                val.field("max").as_f64(),
                base,
            )
        } else {
            axis_of(val, lo, hi, percent)
        };
        let second = (!sec.is_empty()).then(|| {
            axis_of(
                val2,
                sec.iter().copied().fold(0., f64::min),
                sec.iter().copied().fold(0., f64::max),
                false,
            )
        });
        let label_size = m
            .field("dataLabelPt")
            .as_f64()
            .filter(|&v| v != 0.)
            .map_or(size * 0.9, |v| self.px(v));
        Some(Data {
            axis,
            second,
            percent,
            stacked,
            totals,
            bars,
            n,
            label_size,
            overrides,
            horizontal,
        })
    }

    pub(super) fn point_label(
        &self,
        out: &mut Drawing,
        d: &Data<'_>,
        Label {
            si,
            i,
            mut x,
            mut y,
            v,
            inside,
        }: Label,
    ) {
        let s = arg(self.series, si);
        let m = self.model;
        let active = s
            .field("dataLabels")
            .as_bool()
            .unwrap_or(m.flag("dataLabels"));
        let left = d.horizontal && !inside && ((v < 0.) != m.field("valAxis").flag("reversed"));
        if !active && !left {
            return;
        }
        let code = s
            .field("dataLabelFmt")
            .as_str()
            .or_else(|| m.field("dataLabelFmt").as_str())
            .unwrap_or_else(|| s.text("valFmt"));
        let ov = d.overrides.get(&(si, i)).copied();
        let mut text = self.data_label(s, i, ov, &format(v, code));
        if left {
            x -= self.measure(&text, d.label_size);
        }
        if !active || text.is_empty() {
            return;
        }
        if !d.horizontal && m.flag("dataLabelCaps") {
            text = text.to_uppercase();
        }
        let point = ov.unwrap_or(&Value::Null);
        let size = point
            .field("sizePt")
            .as_f64()
            .filter(|&v| v != 0.)
            .map_or(d.label_size, |v| self.px(v));
        let spacing = if d.horizontal {
            0.
        } else {
            self.px(m.number("dataLabelSpcPt", 0.))
        };
        let vertical = !d.horizontal && m.number("dataLabelRotDeg", 0.) == -90.;
        let w = self.measure(&text, size) + spacing * text.encode_utf16().count() as f64;
        if d.horizontal {
            if inside {
                x -= w / 2.;
            }
            y -= size * 0.55;
        } else if vertical {
            x -= size * 0.55;
            y = if inside {
                y + size * 0.55 + w / 2.
            } else {
                y + size
            };
        } else {
            x -= w / 2.;
        }
        let bold = m.flag("dataLabelBold");
        let default = if d.horizontal {
            "#404040"
        } else {
            m.field("defaultTextColor")
                .as_str()
                .unwrap_or(if bold { "#000000" } else { "#404040" })
        };
        let color = if inside {
            "#FFFFFF"
        } else {
            point.field("color").as_str().unwrap_or(default)
        };
        let mut label = json!({"text":text,"x":x,"y":y,"fontSizePx":size,"color":color});
        if vertical {
            put(&mut label, "rotationDeg", -90);
        }
        if spacing != 0. {
            put(&mut label, "letterSpacingPx", spacing);
        }
        if if point.field("text").is_string() {
            point.flag("bold")
        } else {
            bold
        } {
            put(&mut label, "bold", true);
        }
        let width = if d.horizontal && inside {
            self.measure(&text, size)
        } else {
            w
        };
        for (key, field, default) in [
            ("fill", "fill", "dataLabelFill"),
            ("stroke", "border", "dataLabelBorder"),
        ] {
            if let Some(value) = point
                .get(field)
                .unwrap_or_else(|| s.field(default))
                .as_str()
                .filter(|s| !s.is_empty())
            {
                put(&mut label, key, value);
                put(&mut label, "w", width);
            }
        }
        out.labels.push(label);
    }
}

pub(super) struct Bars<'a> {
    pub origin: f64,
    pub slot: f64,
    pub depth: f64,
    pub project: &'a dyn Fn(f64) -> f64,
}
impl Chart<'_> {
    pub(super) fn bars(&self, out: &mut Drawing, d: &Data<'_>, b: Bars<'_>) -> Option<()> {
        if d.bars.is_empty() {
            return Some(());
        }
        let m = self.model;
        let reversed = m.field("catAxis").flag("reversed");
        let rev = m.field("valAxis").flag("reversed");
        let gap = m.number("gapWidthPct", 150.) / 100.;
        let overlap = (m.number("overlapPct", 0.) / 100.).clamp(-1., 1.);
        let count = d.bars.len() as f64;
        let width = if d.stacked {
            b.slot / (1. + gap)
        } else {
            b.slot / (1. + (1. - overlap) * (count - 1.) + gap)
        };
        let step = width * (1. - overlap);
        let group = if d.stacked {
            width
        } else {
            width + step * (count - 1.)
        };
        let mut draw = |si: usize, slot: usize, i: usize, v: f64, from: f64, to: f64| {
            if arg(self.series, si).flag("noFill") {
                return Some(());
            }
            let row = if reversed != d.horizontal {
                d.n - 1 - i
            } else {
                i
            };
            let j = if d.stacked {
                0
            } else if d.horizontal && !reversed {
                d.bars.len() - 1 - slot
            } else {
                slot
            };
            let origin = b.origin + row as f64 * b.slot + (b.slot - group) / 2. + j as f64 * step;
            let a = (b.project)(from);
            let z = (b.project)(to);
            let lo = a.min(z);
            let hi = a.max(z);
            let span = (hi - lo).max(0.5);
            self.bar(
                out,
                si,
                i,
                if d.horizontal {
                    [lo, origin, span, width]
                } else {
                    [origin, lo, width, span]
                },
            )?;
            let mid = origin + width / 2.;
            let tip = (v >= 0.) != rev;
            let label = d.label_size;
            let (x, y) = if d.horizontal {
                (
                    if d.stacked {
                        (lo + hi) / 2.
                    } else if tip {
                        hi + 4.
                    } else {
                        lo - 4.
                    },
                    mid,
                )
            } else {
                (
                    mid,
                    if d.stacked {
                        (lo + hi) / 2. - label * 0.55
                    } else if tip {
                        lo - label * 1.15 - b.depth
                    } else {
                        hi + label * 0.15 + b.depth
                    },
                )
            };
            self.point_label(
                out,
                d,
                Label {
                    si,
                    i,
                    x,
                    y,
                    v,
                    inside: d.stacked,
                },
            );
            Some(())
        };
        if d.stacked {
            for i in 0..d.n {
                let (mut pos, mut neg) = (0., 0.);
                for &si in &d.bars {
                    let Some(v) = arg(arg(self.series, si).list("values"), i)
                        .as_f64()
                        .filter(|&x| x != 0.)
                    else {
                        continue;
                    };
                    let sum = if v > 0. { &mut pos } else { &mut neg };
                    let from = *sum;
                    *sum += d.scaled(i, v);
                    draw(si, 0, i, v, from, *sum)?;
                }
            }
        } else {
            for (j, &si) in d.bars.iter().enumerate() {
                for (i, v) in arg(self.series, si)
                    .list("values")
                    .iter()
                    .take(d.n)
                    .enumerate()
                {
                    if let Some(v) = v.as_f64() {
                        draw(si, j, i, v, d.axis.min.max(0.), v)?;
                    }
                }
            }
        }
        Some(())
    }
    pub(super) fn hbar(&self) -> Option<Drawing> {
        let m = self.model;
        let val = m.field("valAxis");
        let cat = m.field("catAxis");
        let dt = m.field("dataTable");
        let size = self.px(val.number("labelSizePt", self.body_pt()));
        let font = self.px(cat.number("labelSizePt", val.number("labelSizePt", self.body_pt())));
        let label = self.label_color();
        let color = cat.field("labelColor").as_str().unwrap_or(label);
        let d = self.data(true, size)?;
        let cats = self.categories(false);
        let mut out = Drawing::default();
        let pad = (self.w * 0.01).max(4.);
        let pos = m.text("legendPos");
        let bottom = if pos == "b" { size * 1.6 } else { 0. };
        let cat_w = if no_reserve(cat) {
            0.
        } else {
            cats.iter()
                .map(|t| self.measure(t, font))
                .fold(0., f64::max)
        };
        let ct = self.title_size(cat, font);
        let vt = self.title_size(val, size);
        let title_w = if title_space(cat) { ct * 1.2 + 8. } else { 0. };
        let title_h = if title_space(val) {
            vt * 1.2 + size * 0.4
        } else {
            0.
        };
        let table = !dt.is_null();
        let fs = if table {
            self.px(dt.number("sizePt", self.body_pt()))
        } else {
            0.
        };
        let row = fs * 1.375;
        let header = fs * 1.44;
        let key = if table { self.table_key(fs) } else { 0. };
        let mut x = pad + title_w + (cat_w.min(self.w * 0.35) + 8.).max(key);
        let mut y = pad + if pos == "t" { size * 1.6 + 4. } else { 0. } + size * 0.6;
        let legend = if matches!(pos, "r" | "l" | "tr")
            && !m.flag("legendOverlay")
            && self.series.iter().any(|s| !s.text("name").is_empty())
        {
            size * 0.5
                + 4.
                + self
                    .series
                    .iter()
                    .map(|s| self.measure(s.text("name"), size))
                    .fold(0., f64::max)
                + 8.
        } else {
            0.
        };
        let val_h = size
            * if no_reserve(val) {
                if table { 0. } else { 0.5 }
            } else {
                2.
            };
        let mut w = (self.w - pad - size * 0.7 - legend - x).max(10.);
        let mut h =
            (self.h - pad - title_h - val_h - header - self.series.len() as f64 * row - bottom - y)
                .max(10.);
        let plot = m.field("plotLayout");
        if !plot.is_null() {
            x = plot.number("x", 0.) * self.w;
            y = plot.number("y", 0.) * self.h;
            w = (plot.number("w", 0.) * self.w).max(10.);
            h = (plot.number("h", 0.) * self.h).max(10.);
        }
        let span = d.axis.max - d.axis.min;
        let project = |v| {
            let f = (v - d.axis.min) / if span == 0. { 1. } else { span };
            x + w * if val.flag("reversed") { 1. - f } else { f }
        };
        for &t in &d.axis.ticks {
            let u = project(t);
            if let Some(grid) = self.major(val)
                && t != d.axis.min
            {
                let mut line = json!({"x1":u,"y1":y,"x2":u,"y2":y+h,"color":grid});
                if val.flag("gridDash") {
                    put(&mut line, "dash", json!([4, 4]));
                }
                out.grid.push(line);
            }
            if !hidden(val) {
                let text = if d.percent { num(t) + "%" } else { num(t) };
                out.label(
                    &text,
                    u - self.measure(&text, size) / 2.,
                    y + h + size * 0.75,
                    size,
                    label,
                );
            }
        }
        let stroke = val
            .field("lineColor")
            .as_str()
            .or_else(|| cat.field("lineColor").as_str())
            .unwrap_or("#888888");
        let width = self.px(1.).max(1.);
        if !val.flag("lineHidden") {
            out.axes
                .push(json!({"x1":x,"y1":y+h,"x2":x+w,"y2":y+h,"color":stroke,"widthPx":width}));
        }
        if !cat.flag("lineHidden") {
            out.axes
                .push(json!({"x1":x,"y1":y,"x2":x,"y2":y+h,"color":stroke,"widthPx":width}));
        }
        self.axis_title(&mut out, val, vt, label, |tw| {
            (x + (w - tw) / 2., self.h - pad - bottom - vt * 1.2, 0)
        });
        self.axis_title(&mut out, cat, ct, color, |tw| {
            (pad, y + h / 2. + tw / 2., -90)
        });
        let slot = h / d.n as f64;
        if !hidden(cat) {
            for (i, c) in cats.iter().enumerate() {
                let j = if cat.flag("reversed") { i } else { d.n - 1 - i };
                out.label(
                    c,
                    x - 8. - self.measure(c, font),
                    y + j as f64 * slot + slot / 2. - font * 0.55,
                    font,
                    color,
                );
            }
        }
        self.bars(
            &mut out,
            &d,
            Bars {
                origin: y,
                slot,
                depth: 0.,
                project: &project,
            },
        )?;
        if table {
            let top = y + h + val_h;
            self.table(
                &mut out,
                Table {
                    header_top: top,
                    rows_top: top + header,
                    row_h: row,
                    size: fs,
                    left: x - key.min(x - pad),
                    x,
                    width: w,
                    n: d.n,
                    reverse: false,
                    color: dt.field("textColor").as_str().unwrap_or(color),
                    line_width: self.px(2.25).max(1.5),
                    header: &cats,
                },
            )?;
        }
        self.legend(&mut out, &Plot { x, y, w }, size, pad)?;
        Some(out)
    }
}
