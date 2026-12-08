//! Extract page images through nested forms, clipping and inherited alpha.
use super::geometry::Rect;
use super::image_payload::{self, Crop};
use super::ir::ImageBlock;
use super::matrix::{Matrix, intersection};
use super::paths::{clip_and_form_caps, intersect_clip, matrix, rect_in};
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

fn alpha(s: &mut PdfiumSession, obj: u64, scratch: u64) -> Result<Option<u32>, PdfiumError> {
    Ok(s.obj_rgba_in("FPDFPageObj_GetFillColor", obj, scratch)?
        .map(|c| c[3]))
}
struct ImageCtx<'a> {
    doc: u64,
    page: u64,
    rotation: i32,
    f: u64,
    u: u64,
    clips: bool,
    forms: bool,
    skip: &'a dyn Fn(Rect) -> bool,
}
impl ImageCtx<'_> {
    #[allow(clippy::too_many_arguments)]
    fn visit(
        &self,
        s: &mut PdfiumSession,
        obj: u64,
        parent: Option<Matrix>,
        depth: usize,
        z: usize,
        clip: Option<Rect>,
        inherited: u32,
        out: &mut Vec<ImageBlock>,
    ) -> Result<(), PdfiumError> {
        let kind = fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? as i32;
        let Some(clip) = intersect_clip(
            s,
            obj,
            parent.unwrap_or(Matrix::IDENTITY),
            clip,
            self.f,
            self.clips,
        )?
        else {
            return Ok(());
        };
        if kind == 5 {
            if depth >= 4 || !self.forms {
                return Ok(());
            }
            let frame = parent
                .unwrap_or(Matrix::IDENTITY)
                .compose(matrix(s, obj, self.f)?);
            let a = alpha(s, obj, self.u)?.unwrap_or(inherited);
            let count = fpdf!(f64 s, "FPDFFormObj_CountObjects", ptr(obj))? as i32;
            for i in 0..count {
                if let Some(child) = fpdf!(handle s, "FPDFFormObj_GetObject", ptr(obj), i)? {
                    self.visit(s, child, Some(frame), depth + 1, z, clip, a, out)?;
                }
            }
            return Ok(());
        }
        if kind != 3 {
            return Ok(());
        }
        let own = matrix(s, obj, self.f)?;
        let composed = parent.map_or(own, |p| p.compose(own));
        let mirror = parent.map_or((false, false), |_| own.mirror_between(composed));
        let bounds = if parent.is_none() {
            let Some(bounds) = rect_in(s, obj, self.f)? else {
                return Ok(());
            };
            bounds
        } else {
            composed.rect(Rect::new(0.0, 0.0, 1.0, 1.0))
        };
        if bounds.x1 <= bounds.x0 || bounds.y1 <= bounds.y0 {
            return Ok(());
        }
        let a = alpha(s, obj, self.u)?.unwrap_or(inherited);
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
            (shrinks && composed.aligned()).then_some(visible)
        } else {
            None
        };
        if (self.skip)(crop_box.unwrap_or(bounds)) {
            return Ok(());
        }
        let crop = crop_box.map(|b| Crop {
            left: (b.x0 - bounds.x0) / (bounds.x1 - bounds.x0),
            right: (bounds.x1 - b.x1) / (bounds.x1 - bounds.x0),
            top: (bounds.y1 - b.y1) / (bounds.y1 - bounds.y0),
            bottom: (b.y0 - bounds.y0) / (bounds.y1 - bounds.y0),
        });
        if let Some(mut image) = image_payload::extract(
            s,
            self.doc,
            self.page,
            obj,
            bounds,
            crop,
            a,
            self.rotation,
            mirror,
        )? {
            image.bounds = crop_box.unwrap_or(bounds);
            image.z = Some(z as i64);
            out.push(image);
        }
        Ok(())
    }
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
            let (clips, forms) = clip_and_form_caps(s)?;
            let ctx = ImageCtx {
                doc,
                page,
                rotation,
                f,
                u,
                clips,
                forms,
                skip,
            };
            let count = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
            let mut out = Vec::new();
            for i in skip_below..count {
                if let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? {
                    ctx.visit(s, obj, None, 0, i, None, 255, &mut out)?;
                }
            }
            Ok(out)
        })
    })
}
