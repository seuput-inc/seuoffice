//! Select the page background before requesting costly PDFium transparency probes.
use pdf_analyzer::geometry::{Rect, print_content_box};
use serde::{Deserialize, Serialize};

const PATH: u8 = 2;
const IMAGE: u8 = 3;
const SHADING: u8 = 4;
const FORM: u8 = 5;

#[derive(Deserialize)]
pub struct Object {
    index: usize,
    kind: u8,
    bounds: Option<Rect>,
    fill: Option<[u8; 4]>,
    handles: Option<Vec<u32>>,
    transparency: Option<f64>,
}
#[derive(Serialize)]
pub struct Pattern {
    index: usize,
    #[serde(rename = "box")]
    bounds: Rect,
    channel: u8,
    probe: f64,
    scale: f64,
}
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stack {
    count: usize,
    scans: usize,
    content_box: Option<Rect>,
    raster_indices: Vec<usize>,
    form_text_handles: Vec<u32>,
    suspect_only: bool,
    probes: Vec<usize>,
    patterns: Vec<Pattern>,
}
fn opaque(o: &Object) -> bool {
    o.fill.is_some_and(|[_, _, _, a]| a >= 128)
}
fn content(objects: &[Object], page: Rect) -> Option<Rect> {
    let ink: Vec<_> = objects
        .iter()
        .filter_map(|o| o.bounds)
        .filter(|r| r.area() > 0.)
        .collect();
    objects
        .iter()
        .filter(|o| opaque(o))
        .filter_map(|o| o.bounds)
        .find_map(|r| print_content_box(r, &ink, page.width(), page.height()))
}
fn candidate(o: &Object, page: Rect) -> Option<Pattern> {
    let [r, g, b, a] = o.fill?;
    if r != g || g != b || !matches!(r, 191 | 255) || a <= 20 {
        return None;
    }
    let v = o.bounds?;
    let bounds = Rect::new(
        v.x0.max(0.),
        v.y0.max(0.),
        v.x1.min(page.x1),
        v.y1.min(page.y1),
    );
    if bounds.width() < 12. || bounds.height() < 12. || bounds.area() < 400. {
        return None;
    }
    Some(Pattern {
        index: o.index,
        bounds,
        channel: r,
        probe: 24. / bounds.width().max(bounds.height()),
        scale: 1.5f64.min((4_000_000. / bounds.area()).sqrt()),
    })
}
pub fn stack(objects: &[Object], page: Rect) -> Stack {
    let content_box = content(objects, page);
    let mut result = Stack {
        content_box,
        suspect_only: true,
        ..Default::default()
    };
    let mut prefix = true;
    for obj in objects {
        let Some(b) = obj.bounds else {
            prefix = false;
            continue;
        };
        if obj.kind == IMAGE && page.overlap_ratio(b) >= 0.8 {
            result.scans += 1
        }
        if let Some(pattern) = candidate(obj, page) {
            result.patterns.push(pattern)
        }
        let paint = matches!(obj.kind, PATH | IMAGE | SHADING)
            || (obj.kind == FORM && prefix && obj.handles.is_some());
        // Once the prefix ends, only true full-bleed washes may cover foreground text.
        let cover = if prefix { 0.9 } else { 0.96 };
        if !paint || !(b.covers(page, cover) || content_box.is_some_and(|r| b.covers(r, cover))) {
            prefix = false;
            continue;
        }
        if !prefix && obj.kind == IMAGE {
            match obj.transparency {
                None => {
                    result.probes.push(obj.index);
                    continue;
                }
                Some(v) if v > 0.5 => continue,
                _ => {}
            }
        }
        let sure = obj.kind != PATH
            || opaque(obj) && obj.fill.is_some_and(|[r, g, b, _]| r.min(g).min(b) < 242);
        let raster = sure || prefix && opaque(obj);
        if prefix || raster || !result.raster_indices.is_empty() {
            result.count = obj.index + 1
        }
        if raster {
            result.raster_indices.push(obj.index);
            result.suspect_only &= !sure;
            if let Some(h) = &obj.handles {
                result.form_text_handles.extend(h)
            }
        }
    }
    result
        .patterns
        .sort_by(|a, b| b.bounds.area().total_cmp(&a.bounds.area()));
    result
}
