//! Fidelity checks and flow boundaries shared by PDF output formats.
use jscompat::{is_js_space, trim};
use pdf_analyzer::{
    analyze::confidence::PAGE_CONFIDENCE_MIN,
    geometry::{Rect, bbox_of_points, coverage_ratio},
    ir::*,
};

fn visible(c: &PdfChar) -> bool {
    !c.is_generated && !c.invisible && !trim(&c.text).is_empty()
}

fn white(s: &str) -> bool {
    let s = trim(s);
    s.len() == 6
        && s.as_bytes().as_chunks::<2>().0.iter().all(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|v| u8::from_str_radix(v, 16).ok())
                .is_some_and(|n| n >= 242)
        })
}
pub fn ink(raw: &ExtractedPage) -> Vec<Rect> {
    let mut out: Vec<_> = raw
        .chars
        .iter()
        .filter(|c| visible(c))
        .map(|c| c.bounds)
        .collect();
    out.extend(raw.images.iter().filter(|i| !i.synthetic).map(|i| i.bounds));
    for path in &raw.paths {
        if path.filled && path.fill_alpha.unwrap_or(255) >= 128 && !white(&path.fill_color) {
            out.extend(
                path.subpaths
                    .iter()
                    .filter(|s| s.points.len() >= 3)
                    .map(|s| bbox_of_points(&s.points)),
            );
        }
    }
    out
}
fn count(t: &TextBlock) -> usize {
    t.lines
        .iter()
        .flat_map(|l| &l.spans)
        .flat_map(|s| s.text.chars())
        .filter(|c| !is_js_space(*c))
        .map(char::len_utf16)
        .sum()
}
pub fn fallback(
    raw: &ExtractedPage,
    p: &IrPage,
    cell: bool,
    absolute: bool,
) -> Option<&'static str> {
    if p.scanned || p.degraded {
        return None;
    }
    let chars: usize = p
        .blocks
        .iter()
        .map(|b| match b {
            PageBlock::Image(_) => 0,
            PageBlock::Text(t) => count(t),
            PageBlock::Table(t) => t
                .rows
                .iter()
                .flatten()
                .flat_map(|c| &c.blocks)
                .map(count)
                .sum(),
        })
        .sum();
    let keep = cell && chars >= 40;
    if !keep && !p.ocr_recovered && p.confidence.is_some_and(|c| c < PAGE_CONFIDENCE_MIN) {
        return Some("low-confidence");
    }
    if raw.text_lost
        || (chars == 0 && raw.chars.iter().filter(|c| visible(c)).take(10).count() == 10)
    {
        return Some("content-lost");
    }
    if keep || p.ocr_recovered || raw.ocr_text_recovered || p.render.is_some() {
        return None;
    }
    let coverage = |boxes: &[Rect]| coverage_ratio(boxes, p.width_pt, p.height_pt);
    let authored = coverage(&ink(raw));
    if authored < 0.3 {
        return None;
    }
    let mut emitted: Vec<_> = p
        .blocks
        .iter()
        .filter(|b| !matches!(b,PageBlock::Image(i) if i.synthetic))
        .map(PageBlock::bounds)
        .collect();
    emitted.extend(p.background_panels.iter().map(|i| i.bounds));
    if coverage(&emitted) < 0.35 * authored {
        Some(if absolute && chars > 0 {
            "underlay"
        } else {
            "graphics-lost"
        })
    } else {
        None
    }
}

fn flow(p: &IrPage) -> bool {
    !p.scanned
        && !p.degraded
        && !p.canvas
        && p.background_render.is_none()
        && p.background_panels.is_empty()
        && p.sections.len() <= 1
        && p.sections.iter().all(|s| s.columns.len() <= 1)
}
fn plain(b: &PageBlock) -> Option<&TextBlock> {
    match b {
        PageBlock::Text(t) if t.list.is_none() && t.toc_entry.is_none() && t.card_id.is_none() => {
            Some(t)
        }
        _ => None,
    }
}
fn connects(prev: &IrPage, cur: &IrPage) -> Option<bool> {
    let tail = plain(prev.blocks.last()?)?;
    let head = plain(cur.blocks.first()?)?;
    let last = tail.lines.last()?;
    let first = head.lines.first()?;
    let bounds = prev
        .blocks
        .iter()
        .map(PageBlock::bounds)
        .reduce(Rect::union)?;
    let font = |l: &Line| l.spans.iter().map(|s| s.font_size).fold(1., f64::max);
    let size = font(last);
    let widest = tail
        .lines
        .iter()
        .map(|l| l.bounds.width())
        .fold(0., f64::max);
    Some(
        flow(prev)
            && flow(cur)
            && tail.direction == head.direction
            && prev.height_pt > 0.
            && bounds.height() / prev.height_pt >= 0.72
            && (1. / 1.1..=1.1).contains(&(size / font(first)))
            && last.bounds.width() >= 0.9 * widest
            && (tail.bounds.x0 - head.bounds.x0).abs() <= 0.6 * size
            && head.first_line_indent_pt <= 0.6 * size,
    )
}
/// The host applies these edits to the shared flat and column views.
pub fn stitches(pages: &mut [IrPage]) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut iter = pages.iter_mut();
    if let Some(mut previous) = iter.next() {
        for (i, current) in iter.enumerate() {
            if connects(previous, current) == Some(true) {
                current.blocks.remove(0);
                indices.push(i + 1);
            }
            previous = current;
        }
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;
    fn body(chars: usize) -> IrPage {
        IrPage {
            width_pt: 600.,
            height_pt: 800.,
            blocks: vec![PageBlock::Text(Box::new(TextBlock {
                lines: vec![Line {
                    spans: vec![Span {
                        text: "a ".repeat(chars),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }))],
            ..Default::default()
        }
    }
    #[test]
    fn usable_cells_keep_data_even_at_low_confidence() {
        let raw = ExtractedPage::default();
        for (n, expected) in [(39, Some("low-confidence")), (40, None)] {
            let page = IrPage {
                confidence: Some(0.49),
                ..body(n)
            };
            assert_eq!(fallback(&raw, &page, true, false), expected);
            assert_eq!(fallback(&raw, &page, false, false), Some("low-confidence"));
        }
    }
    #[test]
    fn underlay_requires_absolute_layout_and_editable_text() {
        let raw = ExtractedPage {
            images: vec![ImageBlock {
                bounds: Rect::new(0., 0., 600., 800.),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(fallback(&raw, &body(0), false, true), Some("graphics-lost"));
        assert_eq!(fallback(&raw, &body(1), false, true), Some("underlay"));
        assert_eq!(
            fallback(&raw, &body(1), false, false),
            Some("graphics-lost")
        );
    }
}
