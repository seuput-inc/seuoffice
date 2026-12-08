//! Recover invisible OCR glyphs over page-covering scan images.
use super::ir::PdfChar;
use super::quality::whitespace;
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

pub(super) fn image_stats(
    s: &mut PdfiumSession,
    page: u64,
    width: f64,
    height: f64,
) -> Result<(usize, i32), PdfiumError> {
    let area = width * height;
    if area <= 0.0 {
        return Ok((0, -1));
    }
    s.with_buffer(16, |s, buf| {
        let total = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as i32;
        let (mut count, mut top) = (0, -1);
        for i in 0..total {
            let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
                continue;
            };
            if fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? != 3.0 {
                continue;
            }
            let Some([x0, y0, x1, y1]) = s.obj_bounds_in(obj, buf)? else {
                continue;
            };
            let w = x1.min(width) - x0.max(0.0);
            let h = y1.min(height) - y0.max(0.0);
            if w > 0.0 && h > 0.0 && w * h / area >= 0.8 {
                count += 1;
                top = i;
            }
        }
        Ok((count, top))
    })
}
pub(super) fn recover(chars: &mut [PdfChar], covering_images: usize) -> bool {
    let body: Vec<_> = chars
        .iter()
        .filter(|c| !c.is_generated && !whitespace(c.code))
        .collect();
    if body.len() < 20
        || (body.iter().filter(|c| c.invisible).count() as f64) / (body.len() as f64) < 0.8
        || covering_images == 0
    {
        return false;
    }
    for c in chars {
        c.invisible = false;
        if whitespace(c.code) {
            continue;
        }
        let h = c.bounds.height();
        if c.font_size < 2.0 && h >= 2.0 {
            c.font_size = h / 0.72;
        } else if c.font_size >= 2.0 && h < 0.3 * c.font_size {
            c.bounds.y0 = c.origin_y - 0.2 * c.font_size;
            c.bounds.y1 = c.origin_y + 0.8 * c.font_size;
            c.loose_box = c.bounds;
        }
    }
    true
}
