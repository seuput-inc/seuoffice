//! Isolate non-page-covering PDF shading objects as transparent decor images.
use super::bitmap::{self, Rgba};
use super::geometry::Rect;
use super::ir::ImageBlock;
use super::page_geometry::transform_rect;
use super::paths::rect_in;
use super::render;
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

#[allow(clippy::too_many_arguments)]
pub(super) fn read(
    s: &mut PdfiumSession,
    doc: u64,
    index: usize,
    width: f64,
    height: f64,
    skip: usize,
    regions: &[Rect],
    rotation: i32,
    dx: f64,
    dy: f64,
) -> Result<Vec<ImageBlock>, PdfiumError> {
    Ok(s.with_page(doc, index, |s, page| {
        let (total, keep) = s.with_buffer(16, |s, scratch| {
            let total = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
            let mut keep = Vec::new();
            for i in skip..total {
                let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
                    continue;
                };
                if fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? != 4.0 {
                    continue;
                }
                let Some(mut r) = rect_in(s, obj, scratch)? else {
                    continue;
                };
                transform_rect(&mut r, dx, dy, rotation, width, height);
                r.x0 = r.x0.max(0.0);
                r.y0 = r.y0.max(0.0);
                r.x1 = r.x1.min(width);
                r.y1 = r.y1.min(height);
                if r.width() < 2.0
                    || r.height() < 2.0
                    || r.area() >= 0.85 * width * height
                    || regions.iter().any(|v| {
                        r.center_x() >= v.x0
                            && r.center_x() <= v.x1
                            && r.center_y() >= v.y0
                            && r.center_y() <= v.y1
                    })
                {
                    continue;
                }
                keep.push((i, r));
            }
            Ok((total, keep))
        })?;
        if keep.is_empty() {
            return Ok(Vec::new());
        }
        render::strip_page_objects(s, page, 0..total, |i| keep.iter().any(|(z, _)| *z == i))?;
        let full = Rect::new(0.0, 0.0, width, height);
        let Some(px) = render::render_rgba(s, page, full, width, height, 2.0, 0, 1)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (z, r) in keep {
            let x = (r.x0 * 2.0).floor().max(0.0) as usize;
            let y = ((height - r.y1) * 2.0).floor().max(0.0) as usize;
            let cw = px
                .width
                .saturating_sub(x)
                .min((r.width() * 2.0).ceil().max(1.0) as usize);
            let ch = px
                .height
                .saturating_sub(y)
                .min((r.height() * 2.0).ceil().max(1.0) as usize);
            if cw == 0 || ch == 0 {
                continue;
            }
            let mut pixels = vec![0; cw * ch * 4];
            for row in 0..ch {
                let source = ((y + row) * px.width + x) * 4;
                let target = row * cw * 4;
                pixels[target..target + cw * 4]
                    .copy_from_slice(&px.pixels[source..source + cw * 4]);
            }
            let image = Rgba {
                pixels,
                width: cw,
                height: ch,
            };
            let data = bitmap::encode_png(&image).map_err(PdfiumError::from)?;
            out.push(ImageBlock {
                bounds: r,
                data,
                mime: "image/png".into(),
                z: Some(z as i64),
                ..Default::default()
            });
        }
        Ok(out)
    })?
    .unwrap_or_default())
}
