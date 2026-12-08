//! Detect uniformly margined print-page content using visible PDF objects.
use super::geometry::{Rect, print_content_box};
use super::paths::{draw_visibility, rect_in};
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

pub(super) fn detect(
    s: &mut PdfiumSession,
    page: u64,
    width: f64,
    height: f64,
) -> Result<Option<Rect>, PdfiumError> {
    s.with_buffer(16, |s, buf| {
        let count = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as i32;
        let mut boxes = Vec::new();
        let mut fills = Vec::new();
        for i in 0..count {
            let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
                continue;
            };
            let kind = fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? as i32;
            let (visible, opaque) = if kind == 2 {
                let (v, o, _) = draw_visibility(s, obj, buf)?;
                (v, o)
            } else {
                (true, false)
            };
            if !visible {
                continue;
            }
            let Some(rect) = rect_in(s, obj, buf)? else {
                continue;
            };
            if rect.width() <= 0.0 || rect.height() <= 0.0 {
                continue;
            }
            boxes.push(rect);
            if opaque {
                fills.push(rect);
            }
        }
        Ok(fills
            .into_iter()
            .find_map(|r| print_content_box(r, &boxes, width, height)))
    })
}
