//! `build-chart.ts` of packages/pptx-render: a `ChartModel` into chart
//! render primitives. Split by the TypeScript's sections.

mod common;
mod data_table;
mod hbar;
mod inner;
mod others;
mod pie;
mod three_d;

use crate::wire::{Host, answer, arg};
use serde_json::{Value, json};

/// The exports of this module by their TypeScript names (see [`crate::wire`]).
pub fn wire(name: &str, args: &[Value], host: &dyn Host) -> Option<Result<Value, String>> {
    let num = |i| arg(args, i).as_f64();
    let n = |i| num(i).unwrap_or_default();
    let flag = |i| arg(args, i).as_bool().unwrap_or_default();
    let text = || arg(args, 0).as_str().unwrap_or_default();
    let measure = |t: &str| host.ask("measure", json!([t])).as_f64().unwrap_or_default();
    Some(match name {
        "buildChartNode" => Ok(build(args, host)),
        "ppTicks" => answer(common::linear(
            n(0),
            n(1),
            flag(2),
            flag(3),
            common::Units {
                legacy: flag(4),
                max_intervals: num(5),
                no_headroom: flag(6),
                major_unit: num(7),
            },
        )),
        "ppMinors" => answer(common::linear_minors(
            n(0),
            n(1),
            arg(args, 2)
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            num(3),
        )),
        "logTicks" => answer(common::log_ticks(n(0), n(1), num(2), num(3), n(4))),
        "logMinors" => answer(common::log_minors(n(0), n(1), n(2))),
        "rotatedLabelOrigin" => {
            Ok(json!({"x":n(0)-n(3)*0.55,"y":if flag(4) {n(1)+n(3)*0.55+n(2)/2.} else {n(1)+n(3)}}))
        }
        "applyCaps" => answer(if flag(1) {
            text().to_uppercase()
        } else {
            text().to_owned()
        }),
        "truncateToWidth" => answer(common::truncate(
            text(),
            num(1).unwrap_or(f64::INFINITY),
            measure,
        )),
        "chartWrap" => {
            if text().len() > 65536 {
                answer([text()])
            } else {
                answer(common::wrap(
                    text(),
                    num(1).unwrap_or(f64::INFINITY),
                    measure,
                ))
            }
        }
        _ => return None,
    })
}

use jscompat::number_to_string;
trait ChartFields {
    fn field(&self, key: &str) -> &Value;
    fn flag(&self, key: &str) -> bool {
        self.field(key).as_bool().unwrap_or_default()
    }
    fn number(&self, key: &str, default: f64) -> f64 {
        self.field(key).as_f64().unwrap_or(default)
    }
    fn text(&self, key: &str) -> &str {
        self.field(key).as_str().unwrap_or_default()
    }
    fn list(&self, key: &str) -> &[Value] {
        self.field(key)
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}
impl ChartFields for Value {
    fn field(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&Value::Null)
    }
}

const PALETTE: [&str; 6] = [
    "#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47",
];
const MAX_POINTS: usize = 160_000;

struct Chart<'a> {
    model: &'a Value,
    series: &'a [Value],
    categories: &'a [Value],
    host: &'a dyn Host,
    w: f64,
    h: f64,
    scale: f64,
    heuristic: bool,
    media: bool,
}

#[derive(Default)]
struct Drawing {
    grid: Vec<Value>,
    axes: Vec<Value>,
    labels: Vec<Value>,
    bars: Vec<Value>,
    lines: Vec<Value>,
    markers: Vec<Value>,
    swatches: Vec<Value>,
    rect: Option<Value>,
    paths: Option<Vec<Value>>,
    wedges: Option<Vec<Value>>,
}

impl Drawing {
    fn label(&mut self, text: &str, x: f64, y: f64, size: f64, color: &str) {
        self.labels
            .push(json!({"text":text,"x":x,"y":y,"fontSizePx":size,"color":color}));
    }
    fn into_node(self) -> Value {
        let mut out = serde_json::Map::new();
        for (key, items) in [
            ("gridLines", self.grid),
            ("axisLines", self.axes),
            ("labels", self.labels),
            ("bars", self.bars),
            ("polylines", self.lines),
            ("markers", self.markers),
            ("swatches", self.swatches),
        ] {
            out.insert(key.into(), Value::Array(items));
        }
        if let Some(rect) = self.rect {
            out.insert("plotRect".into(), rect);
        }
        if let Some(paths) = self.paths {
            out.insert("paths".into(), Value::Array(paths));
        }
        if let Some(wedges) = self.wedges {
            out.insert("wedges".into(), Value::Array(wedges));
        }
        Value::Object(out)
    }
}

pub fn build(args: &[Value], host: &dyn Host) -> Value {
    let model = arg(args, 0);
    let frame = arg(args, 1);
    let chart = Chart {
        model,
        series: model.list("series"),
        categories: model.list("categories"),
        host,
        w: frame.number("w", 0.),
        h: frame.number("h", 0.),
        heuristic: arg(args, 3).is_null(),
        media: !arg(args, 4).is_null(),
        scale: arg(args, 2).as_f64().unwrap_or(1.),
    };
    // Bound the primitive count and repeated strings before allocating a
    // drawing. The chart can include 130k points in a single series.
    if chart.series.len() > MAX_POINTS
        || chart.categories.len() > MAX_POINTS
        || chart
            .series
            .iter()
            .map(|s| s.list("values").len())
            .sum::<usize>()
            > 2 * MAX_POINTS
        || model.list("legendOrder").len() > MAX_POINTS
        || model.text("fontFamily").len() > 1024
        || model.text("title").len() > 65536
        || model.list("categoryGroups").len() > MAX_POINTS
        || chart
            .categories
            .iter()
            .any(|c| c.as_str().is_some_and(|t| t.len() > 65536))
        || [
            model,
            model.field("valAxis"),
            model.field("catAxis"),
            model.field("valAxis2"),
            model.field("dataTable"),
        ]
        .iter()
        .any(|a| {
            [
                "legendColor",
                "labelColor",
                "defaultTextColor",
                "gridColor",
                "minorGridColor",
                "lineColor",
                "textColor",
                "titleColor",
            ]
            .iter()
            .any(|k| a.text(k).len() > 64)
        })
        || model
            .list("themePalette")
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.len() > 64))
        || chart.series.iter().any(|s| s.text("color").len() > 64)
    {
        return Value::Null;
    }
    chart.titled().map(Drawing::into_node).unwrap_or_default()
}

impl Chart<'_> {
    fn draw(&self, title_top: f64) -> Option<Drawing> {
        let model = self.model;
        match model.text("kind") {
            "funnel" => self.funnel(),
            "pie" if !model.field("ofPie").is_null() => self.split_pie(),
            "pie" => self.pie(title_top),
            "bar" if model.text("barDir") == "bar" => self.hbar(),
            "bar" | "line" | "area" => {
                let kind = model.text("kind");
                let projected = match kind {
                    "bar" => {
                        !model.field("bar3D").is_null()
                            && matches!(model.text("grouping"), "" | "clustered" | "standard")
                    }
                    "area" => !model.field("area3D").is_null(),
                    _ => false,
                };
                if projected
                    && self.series.iter().all(|s| self.kind(s) == kind)
                    && let Some(node) = self.projected(kind == "area")
                {
                    return Some(node);
                }
                self.inner(title_top)
            }
            "sunburst" => self.sunburst(),
            "scatter" => self.scatter(),
            "radar" => self.radar(),
            _ => None,
        }
    }
}
impl Chart<'_> {
    fn px(&self, pt: f64) -> f64 {
        pt * 96. / 72. * self.scale
    }
    fn body_pt(&self) -> f64 {
        self.model.number("defaultTextPt", 10.)
    }
    fn measure(&self, text: &str, size: f64) -> f64 {
        self.label_width(text, size, false)
    }
    fn label_width(&self, text: &str, size: f64, bold: bool) -> f64 {
        self.styled(text, size, bold, false)
    }
    fn styled(&self, text: &str, size: f64, bold: bool, italic: bool) -> f64 {
        if self.heuristic {
            return crate::metrics::width(text, size, bold);
        }
        self.host
            .ask(
                "measure",
                json!([text,{
                    "fontFamily":self.model.field("fontFamily").as_str().unwrap_or("Calibri"),
                    "fontSizePx":size,"bold":bold,"italic":italic
                }]),
            )
            .as_f64()
            .unwrap_or_default()
    }
    fn palette(&self, i: usize) -> &str {
        let colors = self.model.list("themePalette");
        arg(colors, i % colors.len().max(1))
            .as_str()
            .or_else(|| PALETTE.get(i % PALETTE.len()).copied())
            .unwrap_or_default()
    }
    fn series_color(&self, i: usize) -> &str {
        let ser = arg(self.series, i);
        ser.field("color")
            .as_str()
            .unwrap_or_else(|| self.palette(ser.number("paletteIdx", i as f64) as usize))
    }
    fn widest_category(&self, size: f64) -> f64 {
        self.categories
            .iter()
            .filter_map(Value::as_str)
            .map(|t| self.measure(t, size))
            .fold(0., f64::max)
    }
}

struct Plot {
    x: f64,
    y: f64,
    w: f64,
}

fn num(v: f64) -> String {
    if v == 0. {
        return "0".into();
    }
    let s = number_to_string(v);
    if v.fract() != 0. {
        return s;
    }
    let digits = if v.abs() >= 1e21 {
        format!("{:.0}", v.abs())
    } else {
        number_to_string(v.abs())
    };
    let mut out = if v < 0. { "-".into() } else { String::new() };
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Chart<'_> {
    fn label_color(&self) -> &str {
        self.model
            .field("valAxis")
            .field("labelColor")
            .as_str()
            .or_else(|| self.model.field("defaultTextColor").as_str())
            .unwrap_or(if self.model.flag("hasStylePart") {
                "#666666"
            } else {
                "#000000"
            })
    }
    fn legend(&self, out: &mut Drawing, p: &Plot, size: f64, pad: f64) -> Option<()> {
        let pos = self.model.text("legendPos");
        if pos.is_empty() || self.series.iter().all(|s| s.text("name").is_empty()) {
            return Some(());
        }
        let mut indices = if let Some(order) = self.model.field("legendOrder").as_array() {
            order
                .iter()
                .filter_map(|i| i.as_u64().map(|v| v as usize))
                .collect::<Vec<_>>()
        } else {
            (0..self.series.len()).collect()
        };
        if self.model.text("barDir") == "bar"
            && !self.model.field("catAxis").flag("reversed")
            && self.model.field("legendOrder").is_null()
        {
            indices.reverse();
        }
        let sw = size * 0.5;
        let mut items = Vec::new();
        let mut bytes = 0;
        for i in indices {
            let text = arg(self.series, i).text("name");
            bytes += text.len();
            if bytes > 4_000_000 {
                return None;
            }
            items.push((
                text,
                self.series_color(i),
                sw + 4. + self.measure(text, size) + sw,
            ));
        }
        let horizontal = matches!(pos, "t" | "b");
        let mut x = if horizontal {
            ((self.w - items.iter().map(|v| v.2).sum::<f64>()) / 2.).max(pad)
        } else {
            p.x + p.w + 8.
        };
        let mut y = match pos {
            "t" => pad,
            "b" => self.h - pad - size * 1.2,
            _ => p.y,
        };
        let color = self
            .model
            .field("legendColor")
            .as_str()
            .unwrap_or_else(|| self.label_color());
        if color.len() > 64 {
            return None;
        }
        for (name, fill, width) in items {
            out.swatches
                .push(json!({"x":x,"y":y+size*0.3,"w":sw,"h":sw,"color":fill}));
            out.label(name, x + sw + 4., y, size, color);
            if horizontal {
                x += width;
            } else {
                y += size * 1.5;
            }
        }
        Some(())
    }
}

fn hidden(axis: &Value) -> bool {
    axis.flag("hidden") || axis.flag("tickLblHidden") || axis.flag("tickLblGarbage")
}

fn put(node: &mut Value, key: &str, value: impl Into<Value>) {
    if let Some(obj) = node.as_object_mut() {
        obj.insert(key.into(), value.into());
    }
}
fn no_reserve(a: &Value) -> bool {
    a.flag("hidden") || a.flag("tickLblHidden")
}
fn title_space(a: &Value) -> bool {
    !a.text("title").is_empty() && !a.flag("titleOverlay")
}
impl Chart<'_> {
    fn kind<'a>(&'a self, s: &'a Value) -> &'a str {
        s.field("plotKind")
            .as_str()
            .unwrap_or_else(|| self.model.text("kind"))
    }
    fn major_default(&self) -> &'static str {
        if self.model.flag("hasStylePart") {
            "#E6E6E6"
        } else {
            "#868686"
        }
    }
    fn major<'a>(&self, a: &'a Value) -> Option<&'a str> {
        a.field("gridColor")
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| {
                if a.flag("gridColorAuto") {
                    self.major_default()
                } else {
                    s
                }
            })
    }
    fn categories(&self, caps: bool) -> Vec<String> {
        let empty = self.categories.iter().all(|v| v == "");
        self.categories
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let t = c.as_str().unwrap_or_default();
                if empty {
                    (i + 1).to_string()
                } else if caps {
                    t.to_uppercase()
                } else {
                    t.into()
                }
            })
            .collect()
    }
    fn title_size(&self, a: &Value, default: f64) -> f64 {
        a.field("titleSizePt")
            .as_f64()
            .filter(|&v| v != 0.)
            .map_or(default, |pt| self.px(pt))
    }
    fn axis_title(
        &self,
        out: &mut Drawing,
        a: &Value,
        size: f64,
        color: &str,
        position: impl Fn(f64) -> (f64, f64, i32),
    ) {
        if a.text("title").is_empty() {
            return;
        }
        let text = a.text("title");
        let bold = a.flag("titleBold");
        let italic = a.flag("titleItalic");
        let (x, y, rotation) = position(self.styled(text, size, bold, italic));
        let mut node = json!({"text":text,"x":x,"y":y,"fontSizePx":size,"color":a.field("titleColor").as_str().unwrap_or(color)});
        if bold {
            put(&mut node, "bold", true);
        }
        if italic {
            put(&mut node, "italic", true);
        }
        if rotation != 0 {
            put(&mut node, "rotationDeg", rotation);
        }
        out.labels.push(node);
    }
    fn bar(&self, out: &mut Drawing, si: usize, i: usize, [x, y, w, h]: [f64; 4]) -> Option<()> {
        let ser = arg(self.series, si);
        let color = arg(ser.list("pointColors"), i)
            .as_str()
            .unwrap_or_else(|| self.series_color(si));
        let mut bar = json!({"x":x,"y":y,"w":w,"h":h,"color":color});
        let fill = arg(ser.list("pointFills"), i);
        if !fill.is_null() {
            let media = if self.media {
                json!({"$cb":"media"})
            } else {
                Value::Null
            };
            let resolved = crate::fill::wire(
                "resolveFill",
                &[fill.clone(), json!({"scale":self.scale}), media],
                self.host,
            )?
            .ok()?;
            if resolved.text("kind") != "none" {
                put(&mut bar, "fill", resolved);
            }
        }
        out.bars.push(bar);
        Some(())
    }
}

impl Chart<'_> {
    fn titled(&self) -> Option<Drawing> {
        let m = self.model;
        let title = m.text("title");
        let font = self.px(m.number("titlePt", 18.));
        let bold = m.field("titleBold").as_bool().unwrap_or(true);
        let italic = m.flag("titleItalic");
        let space = self.px(m.number("titleSpcPt", 0.));
        let measure =
            |s: &str| self.styled(s, font, bold, italic) + space * s.encode_utf16().count() as f64;
        let mut labels = Vec::new();
        let mut shrink = 0.;
        let mut offset = 0.;
        if !title.is_empty() {
            let title = if m.flag("titleCaps") {
                title.to_uppercase()
            } else {
                title.into()
            };
            for part in title.split('\n') {
                labels.extend(common::wrap(
                    jscompat::trim(part),
                    (self.w * 0.8).max(40.),
                    measure,
                ));
            }
            let height = font * (0.5 + 1.17 * labels.len() as f64) - 1.;
            if !m.flag("titleOverlay") {
                if !m.field("plotLayout").is_null()
                    && matches!(m.text("kind"), "line" | "bar" | "area" | "pie")
                {
                    offset = height;
                } else {
                    shrink = height;
                }
            }
        }
        let frame = Chart {
            h: if shrink != 0. {
                (self.h - shrink).max(10.)
            } else {
                self.h
            },
            ..*self
        };
        let mut out = frame.draw(offset)?;
        if shrink != 0. {
            out.shift(shrink);
        }
        if m.flag("pseudo3D") && !out.bars.is_empty() {
            out.extrude();
        }
        let color = m
            .field("titleColor")
            .as_str()
            .or_else(|| m.field("defaultTextColor").as_str())
            .unwrap_or(if m.flag("hasStylePart") {
                "#333333"
            } else {
                "#000000"
            });
        for (i, line) in labels.into_iter().enumerate() {
            let mut label = json!({"text":line,"x":((self.w-measure(&line))/2.).max(4.),"y":font*0.55+i as f64*font*1.17,"fontSizePx":font,"color":color,"bold":bold});
            if italic {
                put(&mut label, "italic", true);
            }
            if space != 0. {
                put(&mut label, "letterSpacingPx", space);
            }
            out.labels.push(label);
        }
        let family = m.text("fontFamily");
        if !family.is_empty() {
            if family.len().saturating_mul(out.labels.len()) > 8_000_000 {
                return None;
            }
            for label in &mut out.labels {
                if label.field("fontFamily").is_null() {
                    put(label, "fontFamily", family);
                }
            }
        }
        Some(out)
    }
}
impl Drawing {
    fn shift(&mut self, dy: f64) {
        let shift = |v: &mut Value, key: &str| put(v, key, v.number(key, 0.) + dy);
        for line in self.grid.iter_mut().chain(&mut self.axes) {
            shift(line, "y1");
            shift(line, "y2");
        }
        for v in self
            .labels
            .iter_mut()
            .chain(&mut self.bars)
            .chain(&mut self.markers)
            .chain(&mut self.swatches)
            .chain(self.rect.iter_mut())
        {
            shift(v, "y");
        }
        for p in &mut self.lines {
            if let Some(points) = p.get_mut("points").and_then(Value::as_array_mut) {
                for v in points.iter_mut().skip(1).step_by(2) {
                    *v = Value::from(v.as_f64().unwrap_or_default() + dy);
                }
            }
        }
        for w in self.wedges.iter_mut().flatten() {
            shift(w, "cy");
        }
        for p in self.paths.iter_mut().flatten() {
            shift(p, "dy");
        }
    }
    fn extrude(&mut self) {
        let mut faces = Vec::new();
        for b in &self.bars {
            let [x, y, w, h] = ["x", "y", "w", "h"].map(|k| b.number(k, 0.));
            let d = (w.min(h) * 0.35).clamp(3., 14.);
            let [x, y, r, u, l, t, bottom, back] =
                [x, y, x + w, x + w + d, x + d, y - d, y + h, y + h - d].map(number_to_string);
            let top = format!("M {x} {y} L {r} {y} L {u} {t} L {l} {t} Z");
            let side = format!("M {r} {y} L {u} {t} L {u} {back} L {r} {bottom} Z");
            for (path, factor) in [(top, 1.18), (side, 0.78)] {
                faces.push(json!({"d":path,"fill":three_d::shade(b.text("color"),factor)}));
            }
        }
        if let Some(paths) = self.paths.take() {
            faces.extend(paths);
        }
        self.paths = Some(faces);
    }
}
