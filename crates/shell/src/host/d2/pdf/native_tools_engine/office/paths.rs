//! Page path and clip extraction, including nested form transforms.
use super::geometry::Rect;
use super::ir::{RawPath, RawSubpath};
use super::matrix::{Matrix, intersection};
use crate::host::d2::pdf::pdfium_session::{
    PdfiumError, PdfiumSession, f32_le_at as f32at, fpdf, ptr as p0, ptr_at as ptr,
    u32_le_at as u32at,
};

pub(super) fn matrix(s: &mut PdfiumSession, obj: u64, scratch: u64) -> Result<Matrix, PdfiumError> {
    Ok(Matrix(s.obj_matrix_in(obj, scratch)?))
}
pub(super) fn rect_in(
    s: &mut PdfiumSession,
    obj: u64,
    scratch: u64,
) -> Result<Option<Rect>, PdfiumError> {
    Ok(s.obj_bounds_in(obj, scratch)?
        .map(|[x0, y0, x1, y1]| Rect::new(x0, y0, x1, y1)))
}
pub(super) fn draw_visibility(
    s: &mut PdfiumSession,
    obj: u64,
    b: u64,
) -> Result<(bool, bool, bool), PdfiumError> {
    if !fpdf!(bool s, "FPDFPath_GetDrawMode", p0(obj), ptr(b, 0), ptr(b, 4))? {
        return Ok((false, false, false));
    }
    let data = s.read(b, 0, 8)?;
    let (fill, stroke) = (u32at(&data, 0) != 0, u32at(&data, 4) != 0);
    let (mut visible, mut opaque, mut colored) = (false, false, false);
    for (on, name) in [
        (fill, "FPDFPageObj_GetFillColor"),
        (stroke, "FPDFPageObj_GetStrokeColor"),
    ] {
        if on && let Some(c) = s.obj_rgba_in(name, obj, b)? {
            visible |= c[3] > 0;
            if name == "FPDFPageObj_GetFillColor" {
                opaque = c[3] >= 128;
                colored = opaque && c[..3].iter().any(|&v| v < 0xf2);
            }
        }
    }
    Ok((visible, opaque, colored))
}
pub(super) fn clip_box(
    s: &mut PdfiumSession,
    obj: u64,
    scratch: u64,
) -> Result<Option<Rect>, PdfiumError> {
    let Some(clip) = fpdf!(handle s, "FPDFPageObj_GetClipPath", p0(obj))? else {
        return Ok(None);
    };
    let count = fpdf!(f64 s, "FPDFClipPath_CountPaths", p0(clip))? as i32;
    if count <= 0 {
        return Ok(None);
    }
    let mut bounds = None;
    for p in 0..count {
        let segments = fpdf!(f64 s, "FPDFClipPath_CountPathSegments", p0(clip), p)? as i32;
        if segments <= 0 {
            return Ok(None);
        }
        let mut r = Rect::new(
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for n in 0..segments {
            let Some(seg) = fpdf!(handle s, "FPDFClipPath_GetPathSegment", p0(clip), p, n)? else {
                continue;
            };
            if !fpdf!(bool s, "FPDFPathSegment_GetPoint", p0(seg), ptr(scratch, 0), ptr(scratch, 4))?
            {
                continue;
            }
            let b = s.read(scratch, 0, 8)?;
            let (x, y) = (f32at(&b, 0), f32at(&b, 4));
            r.x0 = r.x0.min(x);
            r.y0 = r.y0.min(y);
            r.x1 = r.x1.max(x);
            r.y1 = r.y1.max(y);
        }
        if r.x0 > r.x1 {
            return Ok(None);
        }
        bounds = Some(match bounds {
            None => r,
            Some(prev) => match intersection(prev, r) {
                Some(v) => v,
                None => {
                    return Ok(Some(Rect::new(0.0, 0.0, 0.0, 0.0)));
                }
            },
        });
    }
    Ok(bounds)
}
pub(super) fn color(
    s: &mut PdfiumSession,
    name: &str,
    obj: u64,
    scratch: u64,
) -> Result<(String, u32), PdfiumError> {
    let Some(c) = s.obj_rgba_in(name, obj, scratch)? else {
        return Ok(("000000".into(), 255));
    };
    Ok((format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]), c[3]))
}
pub(super) fn clip_and_form_caps(s: &mut PdfiumSession) -> Result<(bool, bool), PdfiumError> {
    Ok((
        s.supports_all(&[
            "FPDFPageObj_GetClipPath",
            "FPDFClipPath_CountPaths",
            "FPDFClipPath_CountPathSegments",
            "FPDFClipPath_GetPathSegment",
        ])?,
        s.supports_all(&["FPDFFormObj_CountObjects", "FPDFFormObj_GetObject"])?,
    ))
}
pub(super) fn intersect_clip(
    s: &mut PdfiumSession,
    obj: u64,
    parent: Matrix,
    clip: Option<Rect>,
    f: u64,
    clips: bool,
) -> Result<Option<Option<Rect>>, PdfiumError> {
    let Some(own) = (if clips { clip_box(s, obj, f)? } else { None }) else {
        return Ok(Some(clip));
    };
    let mapped = parent.rect(own);
    Ok(match clip {
        Some(old) => intersection(old, mapped).map(Some),
        None => Some(Some(mapped)),
    })
}
struct PathCtx {
    f: u64,
    u: u64,
    clips: bool,
    forms: bool,
}
impl PathCtx {
    #[allow(clippy::too_many_arguments)]
    fn visit(
        &self,
        s: &mut PdfiumSession,
        obj: u64,
        parent: Matrix,
        depth: usize,
        z: usize,
        clip: Option<Rect>,
        out: &mut Vec<RawPath>,
    ) -> Result<(), PdfiumError> {
        let kind = fpdf!(f64 s, "FPDFPageObj_GetType", p0(obj))? as i32;
        let Some(clip) = intersect_clip(s, obj, parent, clip, self.f, self.clips)? else {
            return Ok(());
        };
        if kind == 5 {
            if depth >= 4 || !self.forms {
                return Ok(());
            }
            let form = parent.compose(matrix(s, obj, self.f)?);
            let children = fpdf!(f64 s, "FPDFFormObj_CountObjects", p0(obj))? as i32;
            for i in 0..children {
                if let Some(child) = fpdf!(handle s, "FPDFFormObj_GetObject", p0(obj), i)? {
                    self.visit(s, child, form, depth + 1, z, clip, out)?;
                }
            }
            return Ok(());
        }
        if kind != 2 {
            return Ok(());
        }
        let drawn = fpdf!(bool s, "FPDFPath_GetDrawMode", p0(obj), ptr(self.u, 0), ptr(self.u, 4))?;
        let (filled, stroked) = if drawn {
            let b = s.read(self.u, 0, 8)?;
            (u32at(&b, 0) != 0, u32at(&b, 4) != 0)
        } else {
            (false, false)
        };
        if !filled && !stroked {
            return Ok(());
        }
        let transform = parent.compose(matrix(s, obj, self.f)?);
        let (fill_color, fill_alpha) = color(s, "FPDFPageObj_GetFillColor", obj, self.u)?;
        let (stroke_color, _) = color(s, "FPDFPageObj_GetStrokeColor", obj, self.u)?;
        let mut stroke_width = if fpdf!(bool s, "FPDFPageObj_GetStrokeWidth", p0(obj), ptr(self.f, 0))?
        {
            f32at(&s.read(self.f, 0, 4)?, 0)
        } else {
            1.0
        };
        let [a, b, c, d, _, _] = transform.0;
        let scale = (a * d - b * c).abs().sqrt();
        stroke_width *= if scale == 0.0 { 1.0 } else { scale };
        let mut paths: Vec<RawSubpath> = Vec::new();
        let count = fpdf!(f64 s, "FPDFPath_CountSegments", p0(obj))? as i32;
        for i in 0..count {
            let Some(seg) = fpdf!(handle s, "FPDFPath_GetPathSegment", p0(obj), i)? else {
                continue;
            };
            let kind = fpdf!(f64 s, "FPDFPathSegment_GetType", p0(seg))? as i32;
            if !fpdf!(bool s, "FPDFPathSegment_GetPoint", p0(seg), ptr(self.f, 0), ptr(self.f, 4))?
            {
                continue;
            }
            let bytes = s.read(self.f, 0, 8)?;
            let point = transform.point(f32at(&bytes, 0), f32at(&bytes, 4));
            if kind == 2 || paths.is_empty() {
                paths.push(RawSubpath {
                    points: vec![point],
                    line_to: Some(vec![false]),
                    ..Default::default()
                });
            } else if let Some(current) = paths.last_mut() {
                current.points.push(point);
                if let Some(lines) = current.line_to.as_mut() {
                    lines.push(kind != 1 && kind != 2);
                }
                if kind == 1 {
                    current.has_curves = true;
                }
            }
            if fpdf!(bool s, "FPDFPathSegment_GetClose", p0(seg))?
                && let Some(current) = paths.last_mut()
            {
                current.closed = true;
            }
        }
        if !paths.is_empty() {
            out.push(RawPath {
                subpaths: paths,
                filled,
                stroked,
                fill_color,
                stroke_color,
                stroke_width,
                fill_alpha: Some(fill_alpha as u8),
                from_form: depth > 0,
                z: Some(z as i64),
                clip_box: clip,
            });
        }
        Ok(())
    }
}
pub(super) fn read_paths(
    s: &mut PdfiumSession,
    page: u64,
    skip: usize,
) -> Result<Vec<RawPath>, PdfiumError> {
    s.with_buffer(24, |s, f| {
        s.with_buffer(16, |s, u| {
            let (clips, forms) = clip_and_form_caps(s)?;
            let ctx = PathCtx { f, u, clips, forms };
            let count = fpdf!(f64 s, "FPDFPage_CountObjects", p0(page))? as usize;
            let mut out = Vec::new();
            for i in skip..count {
                if let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", p0(page), i)? {
                    ctx.visit(s, obj, Matrix::IDENTITY, 0, i, None, &mut out)?;
                }
            }
            Ok(out)
        })
    })
}
