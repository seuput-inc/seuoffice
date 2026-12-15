//! Text visibility probes, hyperlink annotations and form field placement.
use super::page::{Frame, body, whitespace};
use crate::ocr::weight;
use jscompat::is_js_space;
use pdf_analyzer::{geometry::Rect, ir::PdfChar, script::script_of};
use serde::Deserialize;

pub fn safe(uri: &str) -> bool {
    !uri.chars()
        .any(|c| c < ' ' || c == '\u{7f}' || is_js_space(c))
        && uri.split_once(':').is_some_and(|(scheme, _)| {
            matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "ftp" | "mailto" | "tel"
            )
        })
}
#[derive(Deserialize)]
pub struct Link {
    href: String,
    rect: Rect,
}
fn dark(s: &str) -> bool {
    let [_, r, g, b] = u32::from_str_radix(s, 16).unwrap_or_default().to_be_bytes();
    (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255. <= 0.5
}
pub fn probes(chars: &[PdfChar]) -> Vec<(Rect, Vec<usize>)> {
    let mut sizes: Vec<_> = chars
        .iter()
        .filter(|c| c.code > 32 && c.font_size > 0.)
        .map(|c| c.font_size)
        .collect();
    sizes.sort_by(f64::total_cmp);
    let Some(&median) = sizes.get(sizes.len() / 2) else {
        return vec![];
    };
    let mut suspects: Vec<_> = chars
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.code > 32
                && c.font_size > 0.
                && c.font_size <= 0.7 * median
                && dark(&c.color)
                && c.bounds.area() > 0.
        })
        .collect();
    suspects.sort_by(|(_, a), (_, b)| {
        b.origin_y
            .total_cmp(&a.origin_y)
            .then(a.bounds.x0.total_cmp(&b.bounds.x0))
    });
    suspects
        .chunk_by(|(_, a), (_, b)| {
            (a.origin_y - b.origin_y).abs() <= 2. && b.bounds.x0 - a.bounds.x1 <= 24.
        })
        .take(12)
        .filter_map(|group| {
            let bounds = group.iter().map(|(_, c)| c.bounds).reduce(Rect::union)?;
            Some((bounds.pad(1.), group.iter().map(|(i, _)| *i).collect()))
        })
        .collect()
}
fn snap(chars: &mut Vec<PdfChar>, mut c: PdfChar) {
    let (cx, cy) = (c.bounds.center_x(), c.bounds.center_y());
    let mut best = None;
    let mut key = f64::INFINITY;
    for (i, r) in chars.iter().enumerate() {
        let b = r.bounds;
        if !body(r) || cy < b.y0 || cy > b.y1 {
            continue;
        }
        let gap = (b.x0 - c.bounds.x1).max(c.bounds.x0 - b.x1).max(0.);
        let distance = gap + (b.center_x() - cx).abs() * 0.001;
        if distance < key {
            best = Some((i, r, gap));
            key = distance
        }
    }
    let Some((i, r, gap)) = best else {
        chars.push(c);
        return;
    };
    let size = r.font_size;
    let x = if gap >= 24. {
        c.bounds.x0
    } else if r.bounds.center_x() >= cx {
        r.bounds.x0 - size - 2.
    } else {
        r.bounds.x1 + 2.
    };
    c.origin_x = x;
    c.origin_y = r.origin_y;
    c.font_size = size;
    c.font_family.clone_from(&r.font_family);
    c.bounds = Rect::new(x, r.origin_y, x + size, r.origin_y + size);
    c.loose_box = c.bounds;
    chars.insert(i + usize::from(x > r.bounds.x0), c);
}
#[derive(Deserialize)]
pub struct Widgets {
    text: Vec<PdfChar>,
    glyphs: Vec<PdfChar>,
}
pub fn prepare(
    mut chars: Vec<PdfChar>,
    widgets: Widgets,
    f: Frame,
    images: usize,
) -> (Vec<PdfChar>, bool, bool, usize, bool) {
    for mut c in widgets.text {
        f.glyph(&mut c, true);
        chars.push(c)
    }
    for mut c in widgets.glyphs {
        f.glyph(&mut c, true);
        snap(&mut chars, c)
    }
    let n = chars.iter().filter(|c| body(c)).count();
    let hidden = chars.iter().filter(|c| body(c) && c.invisible).count();
    let recovered = images > 0 && n >= 20 && hidden as f64 / n as f64 >= 0.8;
    if recovered {
        for c in &mut chars {
            c.invisible = false;
            if whitespace(c.code) {
                continue;
            }
            let h = c.bounds.height();
            if c.font_size < 2. && h >= 2. {
                c.font_size = h / 0.72
            } else if c.font_size >= 2. && h < c.font_size * 0.3 {
                c.bounds.y0 = c.origin_y - 0.2 * c.font_size;
                c.bounds.y1 = c.origin_y + 0.8 * c.font_size;
                c.loose_box = c.bounds;
            }
        }
    }
    (
        chars,
        recovered,
        recovered && images >= 3,
        if recovered { n } else { n - hidden },
        n > 2,
    )
}
pub fn field(b: Rect, value: &str, multi: bool, size: Option<f64>) -> Result<Vec<PdfChar>, String> {
    let mut out = Vec::new();
    let w = b.width() - 4.;
    let h = b.height() - 4.;
    if w <= 0. || h <= 0. {
        return Ok(out);
    }
    if value.chars().count() > 100_000 {
        return Err("PDF widget text limit exceeded".into());
    }
    let mut fs = size.filter(|&n| n > 0.).unwrap_or(14.).min(h.max(5.));
    let multi = multi || value.contains(['\r', '\n']);
    let mut row = 0;
    for text in value.replace("\r\n", "\n").split(['\r', '\n']) {
        let chars: Vec<_> = text.chars().collect();
        if !multi {
            let natural = chars.iter().map(|&c| weight(c) * fs).sum::<f64>();
            if natural > w {
                fs = (fs * w / natural).max(5.)
            }
        }
        if chars.is_empty() {
            row += 1;
            continue;
        }
        let mut rest = chars.as_slice();
        while !rest.is_empty() {
            let mut end = 0;
            let mut width = 0.;
            let mut space = 0;
            for &c in rest {
                let advance = weight(c) * fs;
                if multi && width + advance > w && end > 0 {
                    break;
                }
                width += advance;
                end += 1;
                if c == ' ' {
                    space = end
                }
            }
            if end < rest.len() && space > 1 {
                end = space
            }
            let (line, next) = rest.split_at_checked(end).ok_or("Invalid PDF row length")?;
            rest = next;
            let top = if multi {
                b.y1 - 2.
            } else {
                b.center_y() + fs * (0.72 + 0.21) / 2.
            };
            let y = top - f64::from(row) * (fs * 1.15) - fs * 0.72;
            if y < b.y0 {
                return Ok(out);
            }
            row += 1;
            let mut x = b.x0 + 2.;
            for &c in line {
                let end = x + weight(c) * fs;
                if end > b.x1 - 2. + 0.01 {
                    break;
                }
                out.push(PdfChar {
                    code: c as u32,
                    text: if is_js_space(c) { ' ' } else { c }.to_string(),
                    bounds: Rect::new(x, y - fs * 0.21, end, y + fs * 0.72),
                    loose_box: Rect::new(x, y - fs * 0.25, end, y + fs * 0.95),
                    origin_x: x,
                    origin_y: y,
                    font_size: fs,
                    font_weight: 400.,
                    font_family: "Helvetica".into(),
                    color: "000000".into(),
                    is_generated: true,
                    script: script_of(c as u32),
                    ..Default::default()
                });
                x = end;
            }
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glyph {
    matrix: Option<[f64; 4]>,
    render_mode: i32,
    name_weight: Option<String>,
    #[serde(flatten)]
    glyph: PdfChar,
}
/// Apply font descriptors and horizontal scale in page space, then place
/// annotations before the crop-origin shift and page rotation.
pub fn glyphs(rows: Vec<Glyph>, links: &[Link], frame: Frame) -> Result<Vec<PdfChar>, String> {
    let mut result = Vec::with_capacity(rows.len());
    let mut remaining = 64usize << 20;
    for row in rows {
        let mut c = row.glyph;
        c.text = if c.code == 0 {
            String::new()
        } else {
            char::from_u32(c.code)
                .unwrap_or(char::REPLACEMENT_CHARACTER)
                .to_string()
        };
        c.script = script_of(c.code);
        c.angle = super::page::normalize(c.angle);
        c.invisible = matches!(row.render_mode, 3 | 7);
        c.font_weight = match row.name_weight.as_deref() {
            Some("bold") => c.font_weight.max(700.),
            Some("regular") => 400.,
            _ if c.font_weight > 0. => c.font_weight,
            _ => 400.,
        };
        c.hscale = Some(1.);
        if let Some([a, b, d, e]) = row.matrix {
            let sx = jscompat::math_hypot(&[a, b]);
            let sy = jscompat::math_hypot(&[d, e]);
            if sx > 0. && sy > 0. {
                c.hscale = Some(sx / sy);
                c.font_size *= sy
            }
        }
        if !c.is_generated
            && let Some(link) = links.iter().find(|l| l.rect.contains_center(c.bounds))
        {
            remaining = remaining
                .checked_sub(link.href.len())
                .ok_or("PDF link size limit exceeded")?;
            c.href = Some(link.href.clone());
        }
        frame.glyph(&mut c, false);
        result.push(c);
    }
    Ok(result)
}
