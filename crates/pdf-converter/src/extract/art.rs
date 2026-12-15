//! Form transforms and clipping in parent PDF coordinates.
use jscompat::math_round;
use pdf_analyzer::{
    geometry::{Rect, bbox_of_points},
    ir::{RawPath, RawSubpath},
};
use serde::{Deserialize, Serialize};
pub type Matrix = [f64; 6];
pub fn compose([a, b, c, d, e, f]: Matrix, [g, h, i, j, k, l]: Matrix) -> Matrix {
    [
        a * g + c * h,
        b * g + d * h,
        a * i + c * j,
        b * i + d * j,
        a * k + c * l + e,
        b * k + d * l + f,
    ]
}
pub fn mapped([a, b, c, d, e, f]: Matrix, r: Rect) -> Rect {
    let point = |(x, y): (f64, f64)| (a * x + c * y + e, b * x + d * y + f);
    bbox_of_points(&[(r.x0, r.y0), (r.x0, r.y1), (r.x1, r.y0), (r.x1, r.y1)].map(point))
}
fn aligned([a, b, c, d, _, _]: Matrix) -> bool {
    b.abs() + c.abs() < 0.001 * (a.abs() + d.abs())
}
#[derive(Serialize, Deserialize, Default)]
pub struct Mirror {
    pub x: bool,
    pub y: bool,
}
pub fn mirror(own: Matrix, composed: Matrix) -> Mirror {
    let [a, _, _, d, _, _] = own;
    let [b, _, _, e, _, _] = composed;
    if aligned(own) && aligned(composed) {
        Mirror {
            x: a * b < 0.,
            y: d * e < 0.,
        }
    } else {
        Mirror::default()
    }
}
#[derive(Serialize, Deserialize, Copy, Clone)]
pub struct Crop {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}
impl Crop {
    pub fn window(self, w: usize, h: usize) -> (usize, usize, usize, usize) {
        let bound = |f: f64, n: usize| (math_round(f * n as f64) as usize).min(n);
        (
            bound(self.left, w),
            bound(self.top, h),
            bound(1. - self.right, w),
            bound(1. - self.bottom, h),
        )
    }
    pub fn dimensions(self, w: usize, h: usize, rotation: u8) -> Option<(usize, usize)> {
        let (l, t, r, b) = self.window(w, h);
        if r <= l || b <= t {
            return None;
        }
        Some(if matches!(rotation, 1 | 3) {
            (b - t, r - l)
        } else {
            (r - l, b - t)
        })
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    #[serde(rename = "box")]
    bounds: Rect,
    crop_box: Option<Rect>,
    crop: Option<Crop>,
    mirror: Mirror,
}
pub fn placement(
    own: Matrix,
    parent: Option<Matrix>,
    bounds: Option<Rect>,
    clip: Option<Rect>,
    alpha: f64,
) -> Option<Placement> {
    let composed = parent.map_or(own, |p| compose(p, own));
    let b = bounds.unwrap_or_else(|| mapped(composed, Rect::new(0., 0., 1., 1.)));
    if b.area() <= 0. || alpha <= 20. {
        return None;
    }
    let mut out = Placement {
        bounds: b,
        crop_box: None,
        crop: None,
        mirror: mirror(own, composed),
    };
    if let Some(r) = clip {
        let v = Rect::new(
            b.x0.max(r.x0),
            b.y0.max(r.y0),
            b.x1.min(r.x1),
            b.y1.min(r.y1),
        );
        if v.area() <= 0. {
            return None;
        }
        let [left, right, top, bottom] = [v.x0 - b.x0, b.x1 - v.x1, b.y1 - v.y1, v.y0 - b.y0];
        if aligned(composed) && [left, right, top, bottom].iter().any(|v| *v > 1.) {
            out.crop_box = Some(v);
            out.crop = Some(Crop {
                left: left / b.width(),
                right: right / b.width(),
                top: top / b.height(),
                bottom: bottom / b.height(),
            });
        }
    }
    Some(out)
}
pub fn gain(w: f64, h: f64, natural_w: f64, natural_h: f64) -> f64 {
    let scale = (natural_w / w.max(1.)).max(natural_h / h.max(1.));
    if scale > 1.3 {
        scale.min(4096. / w.max(1.)).min(4096. / h.max(1.))
    } else {
        1.
    }
}
#[derive(Deserialize)]
pub struct Path {
    matrix: Matrix,
    segments: Vec<(f64, f64, i32, bool)>,
    #[serde(flatten)]
    path: RawPath,
}
impl Path {
    pub fn build(mut self) -> RawPath {
        let [a, b, c, d, e, f] = self.matrix;
        let scale = (a * d - b * c).abs().sqrt();
        if scale > 0. {
            self.path.stroke_width *= scale
        }
        for (x, y, kind, close) in self.segments {
            let p = (a * x + c * y + e, b * x + d * y + f);
            // PDFium segment kinds: 2 begins a new subpath, 1 is a Bezier control or endpoint.
            if kind == 2 || self.path.subpaths.is_empty() {
                self.path.subpaths.push(RawSubpath {
                    points: vec![p],
                    closed: close,
                    has_curves: false,
                    line_to: Some(vec![false]),
                });
            } else if let Some(s) = self.path.subpaths.last_mut() {
                s.points.push(p);
                s.closed |= close;
                s.has_curves |= kind == 1;
                s.line_to.get_or_insert_default().push(kind != 1);
            }
        }
        self.path
    }
}
