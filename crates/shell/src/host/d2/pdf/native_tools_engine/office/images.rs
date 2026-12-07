//! Extract page images through nested forms, clipping and inherited alpha.
use super::geometry::Rect;
use super::image_payload::{self, Crop};
use super::ir::ImageBlock;
use super::matrix::{Matrix, intersection};
use super::paths::{clip_box, matrix, rect_in};
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

fn alpha(s: &mut PdfiumSession, obj: u64, scratch: u64) -> Result<Option<u32>, PdfiumError> {
    Ok(s.obj_rgba_in("FPDFPageObj_GetFillColor", obj, scratch)?
        .map(|c| c[3]))
}
#[allow(clippy::too_many_arguments)]
fn visit(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    obj: u64,
    parent: Option<Matrix>,
    depth: usize,
    z: usize,
    mut clip: Option<Rect>,
    inherited: u32,
    rotation: i32,
    f: u64,
    u: u64,
    clips: bool,
    forms: bool,
    skip: &dyn Fn(Rect) -> bool,
    out: &mut Vec<ImageBlock>,
) -> Result<(), PdfiumError> {
    let kind = fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? as i32;
    if let Some(own) = if clips { clip_box(s, obj, f)? } else { None } {
        let mapped = parent.unwrap_or(Matrix::IDENTITY).rect(own);
        clip = Some(if let Some(old) = clip {
            let Some(overlap) = intersection(old, mapped) else {
                return Ok(());
            };
            overlap
        } else {
            mapped
        });
    }
    if kind == 5 {
        if depth >= 4 || !forms {
            return Ok(());
        }
        let frame = parent
            .unwrap_or(Matrix::IDENTITY)
            .compose(matrix(s, obj, f)?);
        let a = alpha(s, obj, u)?.unwrap_or(inherited);
        let count = fpdf!(f64 s, "FPDFFormObj_CountObjects", ptr(obj))? as i32;
        for i in 0..count {
            if let Some(child) = fpdf!(handle s, "FPDFFormObj_GetObject", ptr(obj), i)? {
                visit(
                    s,
                    doc,
                    page,
                    child,
                    Some(frame),
                    depth + 1,
                    z,
                    clip,
                    a,
                    rotation,
                    f,
                    u,
                    clips,
                    forms,
                    skip,
                    out,
                )?;
            }
        }
        return Ok(());
    }
    if kind != 3 {
        return Ok(());
    }
    let own = matrix(s, obj, f)?;
    let composed = parent.map_or(own, |p| p.compose(own));
    let mirror = parent.map_or((false, false), |_| own.mirror_between(composed));
    let bounds = if parent.is_none() {
        let Some(bounds) = rect_in(s, obj, f)? else {
            return Ok(());
        };
        bounds
    } else {
        composed.rect(Rect::new(0.0, 0.0, 1.0, 1.0))
    };
    if bounds.x1 <= bounds.x0 || bounds.y1 <= bounds.y0 {
        return Ok(());
    }
    let a = alpha(s, obj, u)?.unwrap_or(inherited);
    if a <= 20 {
        return Ok(());
    }
    let crop_box = if let Some(clip) = clip {
        let Some(visible) = intersection(bounds, clip) else {
            return Ok(());
        };
        let shrinks = visible.x0 - bounds.x0 > 1.0
            || visible.y0 - bounds.y0 > 1.0
            || bounds.x1 - visible.x1 > 1.0
            || bounds.y1 - visible.y1 > 1.0;
        if shrinks && composed.aligned() {
            Some(visible)
        } else {
            None
        }
    } else {
        None
    };
    if skip(crop_box.unwrap_or(bounds)) {
        return Ok(());
    }
    let crop = crop_box.map(|b| Crop {
        left: (b.x0 - bounds.x0) / (bounds.x1 - bounds.x0),
        right: (bounds.x1 - b.x1) / (bounds.x1 - bounds.x0),
        top: (bounds.y1 - b.y1) / (bounds.y1 - bounds.y0),
        bottom: (b.y0 - bounds.y0) / (bounds.y1 - bounds.y0),
    });
    if let Some(mut image) =
        image_payload::extract(s, doc, page, obj, bounds, crop, a, rotation, mirror)?
    {
        image.bounds = crop_box.unwrap_or(bounds);
        image.z = Some(z as i64);
        out.push(image);
    }
    Ok(())
}
pub(super) fn read_images(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    skip_below: usize,
    rotation: i32,
    skip: &dyn Fn(Rect) -> bool,
) -> Result<Vec<ImageBlock>, PdfiumError> {
    s.with_buffer(24, |s, f| {
        s.with_buffer(16, |s, u| {
            let clips = s.supports("FPDFPageObj_GetClipPath")?
                && s.supports("FPDFClipPath_CountPaths")?
                && s.supports("FPDFClipPath_CountPathSegments")?
                && s.supports("FPDFClipPath_GetPathSegment")?;
            let forms =
                s.supports("FPDFFormObj_CountObjects")? && s.supports("FPDFFormObj_GetObject")?;
            let count = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
            let mut out = Vec::new();
            for i in skip_below..count {
                if let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? {
                    visit(
                        s, doc, page, obj, None, 0, i, None, 255, rotation, f, u, clips, forms,
                        skip, &mut out,
                    )?;
                }
            }
            Ok(out)
        })
    })
}
