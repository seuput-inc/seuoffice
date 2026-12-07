//! PDFium whole-page and clipped-region rasterization.
use super::bitmap::{self, Rgba};
use super::geometry::Rect;
use super::ir::PageRender;
use super::paths::draw_visibility;
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_rgba(
    s: &mut PdfiumSession,
    page: u64,
    r: Rect,
    pw: f64,
    ph: f64,
    scale: f64,
    fill: u32,
    alpha: i32,
) -> Result<Option<Rgba>, PdfiumError> {
    let w = jscompat::math_round((r.x1 - r.x0) * scale).max(1.0);
    let h = jscompat::math_round((r.y1 - r.y0) * scale).max(1.0);
    let Some(b) = fpdf!(handle s, "FPDFBitmap_Create", w, h, alpha)? else {
        return Ok(None);
    };
    let rendered = (|| {
        fpdf!(f64 s, "FPDFBitmap_FillRect", ptr(b), 0, 0, w, h, fill)?;
        fpdf!(
            s,
            "FPDF_RenderPageBitmap",
            ptr(b),
            ptr(page),
            jscompat::math_round(-r.x0 * scale),
            jscompat::math_round(-(ph - r.y1) * scale),
            jscompat::math_round(pw * scale),
            jscompat::math_round(ph * scale),
            0,
            0
        )?;
        bitmap::bitmap_to_rgba(s, b)
    })();
    let close = fpdf!(s, "FPDFBitmap_Destroy", ptr(b));
    match (rendered, close) {
        (Err(e), _) | (Ok(_), Err(e)) => Err(e),
        (Ok(v), Ok(_)) => Ok(v),
    }
}
pub(super) fn strip_page_objects(
    s: &mut PdfiumSession,
    page: u64,
    range: std::ops::Range<usize>,
    mut keep: impl FnMut(usize) -> bool,
) -> Result<(), PdfiumError> {
    for i in range.rev() {
        if keep(i) {
            continue;
        }
        if let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)?
            && fpdf!(bool s, "FPDFPage_RemoveObject", ptr(page), ptr(obj))?
        {
            fpdf!(s, "FPDFPageObj_Destroy", ptr(obj))?;
        }
    }
    Ok(())
}
pub(super) fn page(
    s: &mut PdfiumSession,
    page: u64,
    region: Option<Rect>,
    scale: f64,
) -> Result<Option<PageRender>, PdfiumError> {
    let pw = fpdf!(f64 s, "FPDF_GetPageWidthF", ptr(page))?;
    let ph = fpdf!(f64 s, "FPDF_GetPageHeightF", ptr(page))?;
    let r = region.unwrap_or(Rect::new(0.0, 0.0, pw, ph));
    let Some(rgba) = render_rgba(s, page, r, pw, ph, scale, u32::MAX, 0)? else {
        return Ok(None);
    };
    let data = bitmap::encode_png(&rgba).map_err(PdfiumError::from)?;
    Ok(Some(PageRender {
        data,
        mime: "image/png".into(),
    }))
}
pub(super) fn by_index(
    s: &mut PdfiumSession,
    doc: u64,
    index: usize,
    scale: f64,
) -> Result<Option<PageRender>, PdfiumError> {
    Ok(s.with_page(doc, index, |s, p| page(s, p, None, scale))?
        .flatten())
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Empty,
    Text,
    Paint,
    Mixed,
}
fn profile(
    s: &mut PdfiumSession,
    form: u64,
    depth: usize,
    scratch: u64,
    forms: bool,
) -> Result<Profile, PdfiumError> {
    if depth > 3 || !forms {
        return Ok(Profile::Mixed);
    }
    let mut text = false;
    let mut paint = false;
    let count = fpdf!(f64 s, "FPDFFormObj_CountObjects", ptr(form))? as i32;
    for i in 0..count {
        let Some(child) = fpdf!(handle s, "FPDFFormObj_GetObject", ptr(form), i)? else {
            continue;
        };
        match fpdf!(f64 s, "FPDFPageObj_GetType", ptr(child))? as i32 {
            1 => text = true,
            5 => match profile(s, child, depth + 1, scratch, forms)? {
                Profile::Mixed => return Ok(Profile::Mixed),
                Profile::Text => text = true,
                Profile::Paint => paint = true,
                Profile::Empty => {}
            },
            2 => paint |= draw_visibility(s, child, scratch)?.0,
            _ => paint = true,
        }
        if text && paint {
            return Ok(Profile::Mixed);
        }
    }
    Ok(if text {
        Profile::Text
    } else if paint {
        Profile::Paint
    } else {
        Profile::Empty
    })
}
pub(super) fn without_text(
    s: &mut PdfiumSession,
    doc: u64,
    index: usize,
    scale: f64,
) -> Result<Option<PageRender>, PdfiumError> {
    Ok(s.with_page(doc, index, |s, p| {
        let forms =
            s.supports("FPDFFormObj_CountObjects")? && s.supports("FPDFFormObj_GetObject")?;
        s.with_buffer(16, |s, scratch| {
            let count = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(p))? as i32;
            for i in (0..count).rev() {
                let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(p), i)? else {
                    continue;
                };
                let kind = fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? as i32;
                let strip = if kind == 1 {
                    true
                } else if kind == 5 {
                    match profile(s, obj, 0, scratch, forms)? {
                        Profile::Mixed => return Ok(None),
                        Profile::Text => true,
                        _ => false,
                    }
                } else {
                    false
                };
                if strip && fpdf!(bool s, "FPDFPage_RemoveObject", ptr(p), ptr(obj))? {
                    fpdf!(s, "FPDFPageObj_Destroy", ptr(obj))?;
                }
            }
            page(s, p, None, scale)
        })
    })?
    .flatten())
}
