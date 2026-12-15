//! Shared orthographic stage and painter ordering for 3D column and area charts.
use super::common::{Axis, Units, linear};
use super::{Chart, ChartFields, Drawing, MAX_POINTS, Plot, hidden, num};
use crate::wire::arg;
use jscompat::{math_cos as cos, math_round, math_sin as sin, number_to_string};
use serde_json::{Value, json};
use std::f64::consts::PI;

struct Stage {
    axis: Axis,
    labels: Vec<String>,
    n: usize,
    width: f64,
    height: f64,
    depth: f64,
    origin: f64,
    top: f64,
    sa: f64,
    ca: f64,
    sb: f64,
    cb: f64,
}
type Point = [f64; 3];

pub(super) fn shade(color: &str, factor: f64) -> String {
    if color.len() != 7
        || !color.starts_with('#')
        || !color.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
    {
        return color.to_owned();
    }
    let Some(rgb) = color.get(1..).and_then(|s| u32::from_str_radix(s, 16).ok()) else {
        return color.to_owned();
    };
    let channel = |shift: u32| math_round(f64::from((rgb >> shift) & 255) * factor).min(255.) as u8;
    format!("#{:02x}{:02x}{:02x}", channel(16), channel(8), channel(0))
}

impl Stage {
    fn xy(&self, [x, y, z]: Point) -> [f64; 2] {
        [
            self.origin + x * self.cb + z * self.sb,
            self.top + y * self.ca + x * self.sa * self.sb - z * self.sa * self.cb,
        ]
    }
    fn y(&self, value: f64) -> f64 {
        let span = self.axis.max - self.axis.min;
        self.height * (1. - (value - self.axis.min) / if span == 0. { 1. } else { span })
    }
    fn x(&self, i: usize) -> f64 {
        if self.n > 1 {
            i as f64 / (self.n - 1) as f64 * self.width
        } else {
            self.width / 2.
        }
    }
    fn polygon(
        &self,
        points: impl IntoIterator<Item = Point>,
        fill: &str,
        stroke: Option<&str>,
    ) -> Value {
        let mut path = String::new();
        for point in points {
            let [x, y] = self.xy(point);
            path.push_str(if path.is_empty() { "M " } else { " L " });
            path.push_str(&number_to_string(math_round(x * 100.) / 100.));
            path.push(' ');
            path.push_str(&number_to_string(math_round(y * 100.) / 100.));
        }
        path.push_str(" Z");
        match stroke {
            Some(s) => json!({"d":path,"fill":fill,"stroke":s}),
            None => json!({"d":path,"fill":fill}),
        }
    }

    fn walls(&self, out: &mut Drawing, chart: &Chart<'_>, size: f64) {
        let m = chart.model;
        let val = m.field("valAxis");
        let cat = m.field("catAxis");
        let grid = val.field("gridColor").as_str().unwrap_or("#D9D9D9");
        let mut wall = |a, b| {
            let [x, y] = self.xy(a);
            let [u, v] = self.xy(b);
            out.grid
                .push(json!({"x1":x,"y1":y,"x2":u,"y2":v,"color":grid}));
        };
        let (w, h, d) = (self.width, self.height, self.depth);
        for &t in &self.axis.ticks {
            let y = self.y(t);
            wall([0., y, d], [w, y, d]);
            wall([0., y, 0.], [0., y, d]);
        }
        wall([0., h, 0.], [0., h, d]);
        wall([w, h, 0.], [w, h, d]);
        wall([0., h, d], [w, h, d]);
        wall([0., 0., d], [0., h, d]);
        if !cat.flag("lineHidden") {
            let color = val
                .field("lineColor")
                .as_str()
                .or_else(|| cat.field("lineColor").as_str())
                .unwrap_or("#888888");
            let [x, y] = self.xy([0., h, 0.]);
            let [u, v] = self.xy([w, h, 0.]);
            out.axes.push(
                json!({"x1":x,"y1":y,"x2":u,"y2":v,"color":color,"widthPx":chart.px(1.).max(1.)}),
            );
        }
        if !hidden(val) {
            for (&t, label) in self.axis.ticks.iter().zip(&self.labels) {
                let [_, sy] = self.xy([0., self.y(t), 0.]);
                out.label(
                    label,
                    self.origin - 6. - chart.measure(label, size),
                    sy - size * 0.55,
                    size,
                    chart.label_color(),
                );
            }
        }
    }

    fn bars(
        &self,
        chart: &Chart<'_>,
        paths: &mut Vec<Value>,
        gap: f64,
        depth_factor: f64,
        spacing: f64,
    ) -> f64 {
        let slot = self.width / self.n as f64;
        let width = slot / (1. + gap);
        let depth = width * depth_factor;
        let row = depth * spacing;
        let base = self.axis.min.max(0.);
        for (si, s) in chart.series.iter().enumerate().rev() {
            let z = si as f64 * row + (row - depth) / 2.;
            let back = z + depth;
            for (i, value) in s.list("values").iter().enumerate() {
                let Some(v) = value.as_f64() else {
                    continue;
                };
                let x = i as f64 * slot + (slot - width) / 2.;
                let right = x + width;
                let top = self.y(v.max(base));
                let bottom = self.y(v.min(base));
                if bottom - top < 0.5 {
                    continue;
                }
                let color = arg(s.list("pointColors"), i)
                    .as_str()
                    .unwrap_or_else(|| chart.series_color(si));
                paths.push(self.polygon(
                    [
                        [x, top, back],
                        [right, top, back],
                        [right, top, z],
                        [x, top, z],
                    ],
                    &shade(color, 0.82),
                    None,
                ));
                paths.push(self.polygon(
                    [
                        [right, top, z],
                        [right, top, back],
                        [right, bottom, back],
                        [right, bottom, z],
                    ],
                    &shade(color, 0.62),
                    None,
                ));
                paths.push(self.polygon(
                    [
                        [x, top, z],
                        [right, top, z],
                        [right, bottom, z],
                        [x, bottom, z],
                    ],
                    color,
                    None,
                ));
            }
        }
        row
    }

    fn ribbons(&self, chart: &Chart<'_>, paths: &mut Vec<Value>, layout: &Area) -> f64 {
        let row = layout.row_per_width * self.width;
        let depth = layout.row_per_width * 0.62 * self.width;
        let base = self.axis.min.max(0.).min(self.axis.max);
        let base_y = self.y(base);
        let roof = |paths: &mut Vec<Value>, ys: &[f64], z: f64, color: &str| {
            let fill = shade(color, 0.82);
            let stroke = shade(color, 0.62);
            for (i, (&a, &b)) in ys.iter().zip(ys.iter().skip(1)).enumerate() {
                let (x, x2) = (self.x(i), self.x(i + 1));
                paths.push(self.polygon(
                    [[x, a, z], [x2, b, z], [x2, b, z + depth], [x, a, z + depth]],
                    &fill,
                    Some(&stroke),
                ));
            }
        };
        let end = |paths: &mut Vec<Value>, top: f64, bottom: f64, z: f64, color: &str| {
            if bottom - top < 0.5 {
                return;
            }
            let w = self.width;
            paths.push(self.polygon(
                [
                    [w, top, z],
                    [w, top, z + depth],
                    [w, bottom, z + depth],
                    [w, bottom, z],
                ],
                &shade(color, 0.72),
                Some(&shade(color, 0.62)),
            ));
        };
        let mut sums = vec![0.; self.n];
        let mut top = None;
        for j in 0..chart.series.len() {
            let si = if layout.stacked {
                j
            } else {
                chart.series.len() - 1 - j
            };
            let s = arg(chart.series, si);
            let values = s.list("values");
            if !values.iter().any(Value::is_number) {
                continue;
            }
            let color = chart.series_color(si);
            let z = if layout.stacked { 0. } else { si as f64 * row };
            let lower: Vec<_> = sums.iter().map(|&v| self.y(v)).collect();
            let upper: Vec<_> = sums
                .iter_mut()
                .enumerate()
                .map(|(i, sum)| {
                    let v = layout.value(values, i);
                    if layout.stacked {
                        *sum += v.max(0.);
                        self.y(*sum)
                    } else {
                        self.y(v.max(base))
                    }
                })
                .collect();
            let up = upper.iter().enumerate().map(|(i, &y)| [self.x(i), y, z]);
            let last = upper.last().copied().unwrap_or_default();
            let stroke = shade(color, 0.62);
            if layout.stacked {
                let down = lower
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, &y)| [self.x(i), y, z]);
                paths.push(self.polygon(up.chain(down), color, Some(&stroke)));
                end(
                    paths,
                    last,
                    lower.last().copied().unwrap_or_default(),
                    z,
                    color,
                );
                top = Some((upper, color));
            } else {
                roof(paths, &upper, z, color);
                end(paths, last, base_y, z, color);
                paths.push(self.polygon(
                    up.chain([[self.width, base_y, z], [0., base_y, z]]),
                    color,
                    Some(&stroke),
                ));
            }
        }
        if let Some((ys, color)) = top {
            roof(paths, &ys, 0., color);
        }
        row
    }
}
struct Area {
    stacked: bool,
    percent: bool,
    totals: Vec<f64>,
    row_per_width: f64,
}
impl Area {
    fn value(&self, values: &[Value], i: usize) -> f64 {
        let v = arg(values, i).as_f64().unwrap_or_default();
        if !self.percent {
            return v;
        }
        v / self
            .totals
            .get(i)
            .copied()
            .filter(|&x| x != 0.)
            .unwrap_or(1.)
            * 100.
    }
}

impl Chart<'_> {
    pub(super) fn projected(&self, area: bool) -> Option<Drawing> {
        let m = self.model;
        let val = m.field("valAxis");
        let cat = m.field("catAxis");
        let view = m.field(if area { "area3D" } else { "bar3D" });
        let size = self.px(val.number("labelSizePt", self.body_pt()));
        let cat_size =
            self.px(cat.number("labelSizePt", val.number("labelSizePt", self.body_pt())));
        let cat_color = cat
            .field("labelColor")
            .as_str()
            .unwrap_or_else(|| self.label_color());
        let n = self
            .series
            .iter()
            .map(|s| s.list("values").len())
            .max()?
            .max(self.categories.len())
            .max(1);
        if cat_color.len() > 64
            || self.label_color().len() > 64
            || val.text("gridColor").len() > 64
            || (area && n.saturating_mul(self.series.len()) > MAX_POINTS)
        {
            return None;
        }
        let count = self.series.len() as f64;
        let percent = area && m.text("grouping") == "percentStacked";
        let stacked = area && (percent || m.text("grouping") == "stacked");
        let rows = if stacked { 1. } else { count };
        let gap = m.number("gapWidthPct", 150.) / 100.;
        let factor = view.number("depthPct", 100.) / 100.;
        let spacing = 1. + view.number("gapDepthPct", 150.) / 100.;
        let ratio = if area {
            0.225 + 0.135 * (rows - 1.)
        } else {
            (1. / n as f64 / (1. + gap)) * factor * spacing * count
        };
        let mut all = self
            .series
            .iter()
            .flat_map(|s| s.list("values"))
            .filter_map(Value::as_f64)
            .peekable();
        all.peek()?;
        let (mut lo, mut hi) = all.fold((0f64, 0f64), |(a, b), v| (a.min(v), b.max(v)));
        let mut layout = Area {
            stacked,
            percent,
            totals: Vec::new(),
            row_per_width: ratio / rows,
        };
        if percent {
            layout.totals = (0..n)
                .map(|i| {
                    self.series
                        .iter()
                        .map(|s| arg(s.list("values"), i).as_f64().unwrap_or_default().abs())
                        .sum()
                })
                .collect();
            hi = 100.;
            lo = if lo < 0. { -100. } else { 0. };
        } else if stacked {
            for i in 0..n {
                let (neg, pos) = self.series.iter().fold((0., 0.), |(a, b), s| {
                    let v = layout.value(s.list("values"), i);
                    (a + v.min(0.), b + v.max(0.))
                });
                lo = lo.min(neg);
                hi = hi.max(pos);
            }
        }
        let pad = (self.w * 0.01).max(4.);
        let pos = m.text("legendPos");
        let side = matches!(pos, "l" | "r");
        let has_cats = !hidden(cat)
            && self
                .categories
                .iter()
                .any(|s| s.as_str().is_some_and(|v| !v.is_empty()));
        let names = |sz| {
            self.series
                .iter()
                .map(|s| self.measure(s.text("name"), sz))
                .fold(0., f64::max)
        };
        let reserve = || {
            let legend = if side { size + names(size) + 12. } else { 0. };
            let gutter = if view.flag("serAxLabels") {
                (names(cat_size) + 8.) / 2.
            } else {
                0.
            };
            (legend, gutter)
        };
        let x = view.number("rotX", 0.) * PI / 180.;
        let y = view.number("rotY", 0.) * PI / 180.;
        let (sa, ca, sb, cb) = (sin(x), cos(x), sin(y), cos(y));
        let avail_y = pad + if pos == "t" { size * 1.6 + 4. } else { 0. } + size * 0.6;
        let bottom = self.h
            - pad
            - if !area || has_cats {
                cat_size * 1.6
            } else {
                0.
            }
            - if pos == "b" { size * 1.6 } else { 0. };
        let avail_h = (bottom - avail_y).max(20.);
        let reserved = area.then(reserve);
        let fit = |cap: Option<f64>| {
            let axis = linear(
                val.number("min", lo),
                val.number("max", hi),
                val.field("min").is_null() && !percent,
                val.field("max").is_null() && !percent,
                Units {
                    max_intervals: cap,
                    no_headroom: true,
                    ..Units::default()
                },
            );
            let labels = axis
                .ticks
                .iter()
                .map(|&t| if percent { num(t) + "%" } else { num(t) })
                .collect::<Vec<_>>();
            let tick_w = if val.flag("hidden") || val.flag("tickLblHidden") {
                0.
            } else {
                labels
                    .iter()
                    .map(|t| self.measure(t, size))
                    .fold(0., f64::max)
            };
            let (legend, gutter) = reserved.unwrap_or_else(reserve);
            let avail_x = pad + tick_w + 8.;
            let avail_w = (self.w - pad - legend - gutter - avail_x).max(20.);
            let dd = if area { ratio - 0.225 } else { 0. };
            let width = avail_w * (0.88 * (1. - 0.35 * dd)) / (cb + ratio * sb);
            let depth = ratio * width;
            let fill = if area { 0.78 * (1. - 1.7 * dd) } else { 0.84 };
            let height = ((avail_h * fill - width * sa * sb - depth * sa * cb) / ca).max(20.);
            let origin = avail_x + (avail_w - (width * cb + depth * sb)) * (0.42 + 1.5 * dd);
            let top = avail_y
                + (avail_h - (height * ca + width * sa * sb + depth * sa * cb))
                    * if area { 0.37 } else { 0.3 }
                + depth * sa * cb;
            (
                Stage {
                    axis,
                    labels,
                    n,
                    width,
                    height,
                    depth,
                    origin,
                    top,
                    sa,
                    ca,
                    sb,
                    cb,
                },
                legend,
            )
        };
        let (first, legend) = fit(None);
        let stage = if area {
            fit(Some((first.height / (size * 1.75)).floor().clamp(2., 10.))).0
        } else {
            first
        };
        let mut out = Drawing::default();
        stage.walls(&mut out, self, size);
        let mut paths = Vec::new();
        let row = if area {
            stage.ribbons(self, &mut paths, &layout)
        } else {
            stage.bars(self, &mut paths, gap, factor, spacing)
        };
        out.paths = Some(paths);
        if !hidden(cat) {
            for (i, c) in self.categories.iter().enumerate() {
                let text = c.as_str().unwrap_or_default();
                if area && text.is_empty() {
                    continue;
                }
                let u = if area {
                    stage.x(i)
                } else {
                    (i as f64 + 0.5) * (stage.width / n as f64)
                };
                let [x, y] = stage.xy([u, stage.height, 0.]);
                out.label(
                    text,
                    x - self.measure(text, cat_size) / 2.,
                    y + cat_size * 0.4,
                    cat_size,
                    cat_color,
                );
            }
        }
        if view.flag("serAxLabels") && !stacked {
            for (i, s) in self.series.iter().enumerate() {
                let name = s.text("name");
                if name.is_empty() {
                    continue;
                }
                let [x, y] = stage.xy([stage.width, stage.height, i as f64 * row + row / 2.]);
                out.label(name, x + 6., y - cat_size * 0.35, cat_size, cat_color);
            }
        }
        let offset = if side {
            ((avail_h - count * size * 1.5) / 2.).max(0.)
        } else {
            0.
        };
        let plot = Plot {
            x: stage.origin,
            y: avail_y + offset,
            w: self.w - stage.origin - pad - legend,
        };
        self.legend(&mut out, &plot, size, pad)?;
        Some(out)
    }
}
