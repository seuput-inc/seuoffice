//! Validate OCR evidence and synthesize baseline-aligned PDF glyphs.
use jscompat::{is_js_space, math_round, trim};
use pdf_analyzer::{
    geometry::Rect,
    ir::PdfChar,
    script::{east_asian, script_of},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Glyph {
    #[serde(rename = "box")]
    bounds: Rect,
}
#[derive(Deserialize)]
pub struct Line {
    text: String,
    #[serde(rename = "box")]
    bounds: Rect,
    confidence: f64,
    #[serde(default)]
    chars: Vec<Glyph>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recognition {
    lines: Vec<Line>,
    paper_share: Option<f64>,
}
pub(crate) fn weight(c: char) -> f64 {
    if east_asian(script_of(c as u32)) {
        1.
    } else if c == ' ' {
        0.4
    } else if c.is_ascii_uppercase() || c.is_ascii_digit() {
        0.6
    } else if ".,:;!'\"|()[]{}".contains(c) {
        0.3
    } else {
        0.5
    }
}

pub fn glyphs(lines: &[Line], w: f64, h: f64) -> Result<Vec<PdfChar>, String> {
    let mut out = Vec::new();
    for line in lines {
        let b = line.bounds;
        let height = b.y1 * h - b.y0 * h;
        let left = b.x0 * w;
        let right = b.x1 * w;
        if height <= 0. || right <= left || trim(&line.text).is_empty() {
            continue;
        }
        if out.len().saturating_add(line.text.chars().count()) > 100_000 {
            return Err("OCR glyph limit exceeded".into());
        }
        let chars: Vec<_> = line.text.chars().collect();
        let visible = chars.iter().filter(|&&c| !is_js_space(c));
        let cjk = visible
            .clone()
            .filter(|&&c| east_asian(script_of(c as u32)))
            .count()
            * 2
            >= visible.count();
        let size = math_round(height * if cjk { 0.9 } else { 0.72 } * 2.) / 2.;
        if size <= 0. {
            continue;
        }
        let y = b.y0 * h + (height - size * 0.93) / 2. + size * 0.21;
        let glyph = |c: char, x: f64, end: f64| PdfChar {
            text: c.to_string(),
            code: c as u32,
            script: script_of(c as u32),
            bounds: Rect::new(x, y - size * 0.21, end, y + size * 0.72),
            loose_box: Rect::new(x, y - size * 0.25, end, y + size * 0.95),
            origin_x: x,
            origin_y: y,
            font_size: size,
            font_weight: 400.,
            color: "000000".into(),
            font_family: if cjk { "SimSun" } else { "Times New Roman" }.into(),
            ..Default::default()
        };
        let segment = |out: &mut Vec<PdfChar>, part: &[char], start: f64, end: f64| {
            let total: f64 = part.iter().copied().map(weight).sum();
            if total <= 0. || end <= start {
                return;
            }
            let mut x = start;
            for &c in part {
                let next = x + weight(c) / total * (end - start);
                out.push(glyph(if is_js_space(c) { ' ' } else { c }, x, next));
                x = next;
            }
        };
        if line.chars.len() != chars.len()
            || chars
                .iter()
                .zip(&line.chars)
                .any(|(&c, g)| !is_js_space(c) && g.bounds.x1 <= g.bounds.x0)
        {
            segment(&mut out, &chars, left, right);
            continue;
        }
        // Keep the recognized word edges. Individual letter boxes can overlap.
        let mut cursor = left;
        let mut i = 0;
        for group in chars.chunk_by(|a, b| is_js_space(*a) == is_js_space(*b)) {
            let start = i;
            i += group.len();
            if group.first().is_some_and(|&c| is_js_space(c)) {
                continue;
            }
            let x0 = cursor.max(line.chars.get(start).ok_or("Missing OCR start")?.bounds.x0 * w);
            let x1 = (x0 + size * 0.2)
                .max(line.chars.get(i - 1).ok_or("Missing OCR end")?.bounds.x1 * w);
            if start > 0 && x0 > cursor {
                out.push(glyph(' ', cursor, x0))
            }
            segment(&mut out, group, x0, x1);
            cursor = x1;
        }
    }
    Ok(out)
}

pub fn recover(
    mut page: Recognition,
    w: f64,
    h: f64,
) -> Result<Option<(Vec<PdfChar>, f64)>, String> {
    if page.paper_share.is_some_and(|n| n < 0.45) {
        return Ok(None);
    }
    page.lines
        .retain(|l| l.confidence >= 0.3 && !trim(&l.text).is_empty());
    if page.lines.is_empty() || page.lines.iter().map(|l| l.bounds.area()).sum::<f64>() < 0.004 {
        return Ok(None);
    }
    let confidence = page.lines.iter().map(|l| l.confidence).sum::<f64>() / page.lines.len() as f64;
    if confidence < 0.55 {
        return Ok(None);
    }
    let chars = glyphs(&page.lines, w, h)?;
    Ok(
        (chars.iter().filter(|c| !trim(&c.text).is_empty()).count() >= 8)
            .then_some((chars, confidence)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn recognition(n: usize) -> Recognition {
        Recognition {
            lines: vec![Line {
                text: "a".repeat(n),
                bounds: Rect::new(0., 0., 0.5, 0.1),
                confidence: 0.55,
                chars: Vec::new(),
            }],
            paper_share: Some(0.45),
        }
    }
    #[test]
    fn accepts_thresholds_and_rejects_oversized_output() -> Result<(), String> {
        assert!(recover(recognition(7), 600., 800.)?.is_none());
        let (chars, confidence) = recover(recognition(8), 600., 800.)?.ok_or("expected OCR")?;
        assert_eq!(chars.len(), 8);
        assert_eq!(confidence, 0.55);
        assert!(recover(recognition(100001), 600., 800.).is_err());
        Ok(())
    }
}
