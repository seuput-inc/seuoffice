//! Normalize the PDF user space to display space and choose editable or raster output.
use jscompat::math_round;
use pdf_analyzer::{
    geometry::{Rect, bbox_of_points},
    ir::{ImageBlock, PdfChar, RawPath},
};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[derive(Deserialize, Copy, Clone)]
pub struct Frame {
    width: f64,
    height: f64,
    rotation: u8,
    dx: f64,
    dy: f64,
}
pub(super) fn normalize(a: f64) -> f64 {
    a - TAU * math_round(a / TAU)
}
impl Frame {
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = (x + self.dx, y + self.dy);
        match self.rotation {
            1 => (y, self.height - x),
            2 => (self.width - x, self.height - y),
            3 => (self.width - y, x),
            _ => (x, y),
        }
    }
    fn bounds(&self, b: &mut Rect) {
        let (a, c) = self.point(b.x0, b.y0);
        let (x, y) = self.point(b.x1, b.y1);
        *b = if matches!(self.rotation, 1..=3) {
            Rect::new(a.min(x), c.min(y), a.max(x), c.max(y))
        } else {
            Rect::new(a, c, x, y)
        };
    }
    pub fn glyph(&self, c: &mut PdfChar, widget: bool) {
        self.bounds(&mut c.bounds);
        self.bounds(&mut c.loose_box);
        (c.origin_x, c.origin_y) = self.point(c.origin_x, c.origin_y);
        if !widget && matches!(self.rotation, 1..=3) {
            c.angle = normalize(c.angle + f64::from(self.rotation) * FRAC_PI_2);
        }
    }
    fn artwork(&self, page: &mut Page) {
        if self.rotation == 0 && self.dx == 0. && self.dy == 0. {
            return;
        }
        if let Some(b) = &mut page.content_box {
            self.bounds(b)
        }
        for image in &mut page.images {
            self.bounds(&mut image.bounds)
        }
        for path in &mut page.paths {
            if let Some(b) = &mut path.clip_box {
                self.bounds(b)
            }
            for sub in &mut path.subpaths {
                for p in &mut sub.points {
                    *p = self.point(p.0, p.1)
                }
            }
        }
    }
}
pub fn mojibake(codes: &[u32]) -> bool {
    let n = codes.len() as f64;
    n >= 40.
        && codes.iter().filter(|&&v| matches!(v, 160..=191)).count() as f64 / n >= 0.08
        && codes.iter().filter(|&&v| matches!(v, 192..=255)).count() as f64 / n >= 0.15
}
pub fn whitespace(code: u32) -> bool {
    matches!(code, 32 | 160 | 13 | 10 | 9)
}
pub fn body(c: &PdfChar) -> bool {
    !c.is_generated && !whitespace(c.code)
}
fn control(c: &PdfChar) -> bool {
    matches!(c.code,0..=8|11|12|14..=31|127..=159) && !(c.is_hyphen && c.code == 2)
}
const ANGLE: f64 = 0.26;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    chars: Vec<PdfChar>,
    images: Vec<ImageBlock>,
    #[serde(deserialize_with = "paths")]
    paths: Vec<RawPath>,
    content_box: Option<Rect>,
}
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    degraded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    scanned: bool,
    bad_unicode_ratio: f64,
    quarter_turned: bool,
    rotated_dropped: usize,
}
impl Page {
    fn count(&self, check: impl Fn(&PdfChar) -> bool) -> usize {
        self.chars.iter().filter(|c| body(c) && check(c)).count()
    }
    pub fn finish(
        mut self,
        f: Frame,
        cells: bool,
        recovered: bool,
        dominant: bool,
    ) -> (Self, Quality) {
        f.artwork(&mut self);
        let page = Rect::new(0., 0., f.width, f.height);
        let clip = page.pad(0.01);
        self.chars.retain(|c| clip.overlaps(c.bounds));
        self.images.retain(|i| {
            clip.overlaps(i.bounds)
                && (!recovered || dominant || page.overlap_ratio(i.bounds) < 0.8)
        });
        self.paths.retain(|p| {
            p.subpaths
                .iter()
                .any(|s| !s.points.is_empty() && clip.overlaps(bbox_of_points(&s.points)))
        });
        let n = self.count(|_| true) as f64;
        let mut q = Quality {
            scanned: dominant
                || (n <= 2.
                    && self
                        .images
                        .iter()
                        .any(|i| !i.synthetic && page.overlap_ratio(i.bounds) > 0.8)),
            ..Default::default()
        };
        if n >= 10. {
            if cells
                && self.count(|c| (normalize(c.angle).abs() - PI).abs() < ANGLE) as f64 / n > 0.5
            {
                for c in &mut self.chars {
                    c.angle = normalize(c.angle - PI)
                }
            }
            q.bad_unicode_ratio = self
                .count(|c| matches!(c.code, 0xfffd | 0xfffe | 0xe000..=0xf8ff) || control(c))
                as f64
                / n;
            if q.bad_unicode_ratio > 0.15
                || mojibake(
                    &self
                        .chars
                        .iter()
                        .filter(|c| body(c))
                        .map(|c| c.code)
                        .collect::<Vec<_>>(),
                )
            {
                q.reason = Some("bad-tounicode");
            } else if self.count(|c| c.angle.abs() > ANGLE) as f64 / n > 0.3 {
                if !cells {
                    q.reason = Some("vertical-text")
                } else {
                    // A dominant quarter turn means the whole sheet is sideways. Otherwise
                    // drop only rotated labels that cannot occupy a horizontal cell.
                    let cw = self.count(|c| normalize(c.angle - FRAC_PI_2).abs() <= ANGLE);
                    let ccw = self.count(|c| normalize(c.angle + FRAC_PI_2).abs() <= ANGLE);
                    if cw.max(ccw) as f64 / n > 0.9 {
                        let turn = Frame {
                            width: f.height,
                            height: f.width,
                            rotation: if cw >= ccw { 3 } else { 1 },
                            dx: 0.,
                            dy: 0.,
                        };
                        for c in &mut self.chars {
                            turn.glyph(c, false)
                        }
                        turn.artwork(&mut self);
                        q.quarter_turned = true;
                    }
                    let before = self.chars.len();
                    self.chars
                        .retain(|c| c.is_generated || c.angle.abs() <= ANGLE);
                    q.rotated_dropped = before - self.chars.len();
                }
            }
        }
        q.degraded = q.reason.is_some();
        if !q.degraded && !q.scanned {
            self.chars.retain(|c| c.is_generated || !control(c))
        }
        (self, q)
    }
}

fn paths<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<RawPath>, D::Error> {
    Ok(Vec::<super::art::Path>::deserialize(deserializer)?
        .into_iter()
        .map(super::art::Path::build)
        .collect())
}
