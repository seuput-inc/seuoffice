//! Numeric labels and chart data tables.
use super::{Chart, ChartFields, Drawing, common::round12, num};
use jscompat::number_to_string as js;
use serde_json::{Value, json};

fn fixed(v: f64, dec: usize) -> String {
    if v.abs() >= 1e21 {
        return js(v);
    }
    // Rust rounds ties to even. Ask for one guard digit and resolve exact
    // decimal halves towards the larger magnitude, as Number.toFixed does.
    let mut text = format!("{:.*}", dec, v.abs());
    let exact = format!("{:.*}", dec + 55, v.abs());
    let digits = exact.split_once('.').map(|s| s.1).unwrap_or_default();
    if digits
        .get(dec..)
        .is_some_and(|t| t.trim_end_matches('0') == "5")
    {
        let unrounded = exact.get(..text.len()).unwrap_or_default();
        if text == unrounded {
            let mut carry = true;
            let mut rev = Vec::new();
            for b in text.bytes().rev() {
                rev.push(if b == b'.' || !carry {
                    b
                } else if b == b'9' {
                    b'0'
                } else {
                    carry = false;
                    b + 1
                });
            }
            if carry {
                rev.push(b'1');
            }
            text = rev.into_iter().rev().map(char::from).collect();
        }
    }
    if v < 0. {
        text.insert(0, '-');
    }
    text
}

pub(super) fn format(v: f64, code: &str) -> String {
    if code.is_empty() {
        return js(round12(v));
    }
    if code.len() > 512 {
        return num(round12(v));
    }
    let mut quoted = false;
    let clean = code
        .chars()
        .filter(|&c| {
            if c == '"' {
                quoted = !quoted;
                false
            } else {
                !quoted
            }
        })
        .collect::<String>();
    let first = clean.trim().split(';').next().unwrap_or_default();
    let pct = first.ends_with('%');
    let raw = first.strip_suffix('%').unwrap_or(first);
    let (whole, decimal) = raw.split_once('.').unwrap_or((raw, ""));
    if !whole.ends_with('0')
        || !whole.bytes().all(|b| matches!(b, b'#' | b',' | b'0'))
        || raw.ends_with('.')
        || decimal.len() > 100
        || !decimal.bytes().all(|b| b == b'0')
    {
        return num(round12(v));
    }
    let scaled = if pct { v * 100. } else { v };
    let mut text = fixed(scaled, decimal.len());
    if whole.contains(',') {
        let (head, tail) = text.split_once('.').unwrap_or((&text, ""));
        let digits = head.trim_start_matches('-');
        let mut grouped = String::new();
        if head.starts_with('-') {
            grouped.push('-');
        }
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        if !tail.is_empty() {
            grouped.push('.');
            grouped.push_str(tail);
        }
        text = grouped;
    }
    if pct {
        text.push('%');
    }
    text
}

fn series_name(s: &Value, i: usize) -> String {
    s.field("name")
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Series{}", js(s.number("paletteIdx", i as f64) + 1.)))
}

pub(super) struct Table<'a> {
    pub header_top: f64,
    pub rows_top: f64,
    pub row_h: f64,
    pub size: f64,
    pub left: f64,
    pub x: f64,
    pub width: f64,
    pub n: usize,
    pub reverse: bool,
    pub color: &'a str,
    pub line_width: f64,
    pub header: &'a [String],
}

impl Chart<'_> {
    pub(super) fn table_key(&self, size: f64) -> f64 {
        let key = if self.model.field("dataTable").flag("showKeys") {
            size * (1.7 + 0.1)
        } else {
            0.
        };
        key + self
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| self.measure(&series_name(s, i), size))
            .fold(0., f64::max)
            + size * 1.2
    }
    pub(super) fn table(&self, out: &mut Drawing, l: Table<'_>) -> Option<()> {
        let dt = self.model.field("dataTable");
        let color = dt
            .field("lineColor")
            .as_str()
            .unwrap_or_else(|| self.major_default());
        if color.len() > 64 || l.color.len() > 64 {
            return None;
        }
        let slot = l.width / l.n as f64;
        let right = l.x + l.width;
        let bottom = l.rows_top + self.series.len() as f64 * l.row_h;
        let mut line = |x, y, u, v| {
            out.grid
                .push(json!({"x1":x,"y1":y,"x2":u,"y2":v,"color":color,"widthPx":1}))
        };
        if dt.flag("outline") {
            line(l.left, l.header_top, right, l.header_top);
            line(l.left, bottom, right, bottom);
            line(l.left, l.header_top, l.left, bottom);
            line(right, l.header_top, right, bottom);
        }
        if dt.flag("horzBorder") {
            for i in 0..self.series.len() {
                let y = l.rows_top + i as f64 * l.row_h;
                line(l.left, y, right, y);
            }
        }
        if dt.flag("vertBorder") {
            for i in 0..l.n {
                let x = l.x + i as f64 * slot;
                line(x, l.header_top, x, bottom);
            }
        }
        let size = l.size;
        let fit = |out: &mut Drawing, text: &str, i: usize, y: f64| {
            let j = if l.reverse { l.n - 1 - i } else { i };
            let cx = l.x + (j as f64 + 0.5) * slot;
            let w = self.measure(text, size);
            let font = if w > slot * 0.95 {
                (size * ((slot * 0.95) / w)).max(4.)
            } else {
                size
            };
            out.label(
                text,
                cx - w * font / size / 2.,
                y + (size - font) * 0.6,
                font,
                l.color,
            );
        };
        for (i, t) in l.header.iter().take(l.n).enumerate() {
            fit(
                out,
                t,
                i,
                l.header_top + (l.rows_top - l.header_top - size * 1.2) / 2.,
            );
        }
        for (si, s) in self.series.iter().enumerate() {
            let row = l.rows_top + si as f64 * l.row_h;
            let y = row + (l.row_h - size * 1.2) / 2.;
            let mut x = l.left + size * 0.3;
            if dt.flag("showKeys") {
                let w = size * 1.7;
                let color = self.series_color(si);
                let cy = row + l.row_h / 2.;
                if self.kind(s) == "line" {
                    out.lines
                        .push(json!({"points":[x,cy,x+w,cy],"color":color,"widthPx":l.line_width}));
                    if s.flag("marker") {
                        out.markers
                            .push(json!({"x":x+w/2.,"y":cy,"r":size*0.28,"color":color}));
                    }
                } else {
                    out.swatches
                        .push(json!({"x":x,"y":cy-size*0.25,"w":w,"h":size*0.5,"color":color}));
                }
                x += size * (1.7 + 0.1);
            }
            out.label(&series_name(s, si), x, y, size, l.color);
            let axis = self.model.field(if s.flag("secondaryAxis") {
                "valAxis2"
            } else {
                "valAxis"
            });
            let fmt = s
                .field("valFmt")
                .as_str()
                .unwrap_or_else(|| axis.text("numFmt"));
            for (i, v) in s.list("values").iter().take(l.n).enumerate() {
                if let Some(v) = v.as_f64() {
                    fit(out, &format(v, fmt), i, y);
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::format;
    #[test]
    fn numeric_formats() {
        assert_eq!(format(12.5, "0"), "13");
        assert_eq!(format(-2.25, "0.0"), "-2.3");
        assert_eq!(format(0.125, "0.0%"), "12.5%");
        assert_eq!(format(1234.567, "#,##0.00"), "1,234.57");
        assert_eq!(format(1234., ""), "1234");
    }
}
