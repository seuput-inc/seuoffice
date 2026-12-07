//! Detect and rasterize page-covering background stacks.
use super::geometry::Rect;
use super::ir::{PageRender, PdfChar};
use super::paths::{draw_visibility, rect_in};
use super::{image_payload, render};
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};
use std::collections::HashSet;

fn form(
    s: &mut PdfiumSession,
    obj: u64,
    depth: usize,
    forms: bool,
) -> Result<Option<Vec<u64>>, PdfiumError> {
    if depth > 3 || !forms {
        return Ok(None);
    }
    let n = fpdf!(f64 s, "FPDFFormObj_CountObjects", ptr(obj))? as i32;
    if n == 0 || n > 64 {
        return Ok(None);
    }
    let mut texts = Vec::new();
    let mut paint = false;
    for i in 0..n {
        let Some(c) = fpdf!(handle s, "FPDFFormObj_GetObject", ptr(obj), i)? else {
            return Ok(None);
        };
        match fpdf!(f64 s, "FPDFPageObj_GetType", ptr(c))? as i32 {
            1 => texts.push(c),
            5 => {
                let Some(sub) = form(s, c, depth + 1, forms)? else {
                    return Ok(None);
                };
                paint = true;
                texts.extend(sub);
            }
            _ => paint = true,
        }
        if texts.len() > 10 {
            return Ok(None);
        }
    }
    Ok(paint.then_some(texts))
}
pub(super) struct Stack {
    pub count: usize,
    pub raster: bool,
    pub suspect_only: bool,
    pub texts: HashSet<u64>,
}
pub(super) fn detect(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    width: f64,
    height: f64,
    content: Option<Rect>,
) -> Result<Stack, PdfiumError> {
    s.with_buffer(16, |s, b| {
        let forms =
            s.supports("FPDFFormObj_CountObjects")? && s.supports("FPDFFormObj_GetObject")?;
        let total = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
        let (mut count, mut raster, mut sure, mut prefix) = (0, false, false, true);
        let mut texts = HashSet::new();
        let page_rect = Rect::new(0.0, 0.0, width, height);
        for i in 0..total {
            let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
                prefix = false;
                continue;
            };
            let kind = fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? as i32;
            let (visible, opaque, colored) = if kind == 2 {
                draw_visibility(s, obj, b)?
            } else {
                (true, false, false)
            };
            if !visible {
                continue;
            }
            let form_text = if kind == 5 && prefix {
                form(s, obj, 0, forms)?
            } else {
                None
            };
            if !matches!(kind, 2..=4) && form_text.is_none() {
                prefix = false;
                continue;
            }
            let Some(bounds) = rect_in(s, obj, b)? else {
                prefix = false;
                continue;
            };
            let ratio = if prefix { 0.9 } else { 0.96 };
            if !bounds.covers(page_rect, ratio) && !content.is_some_and(|r| bounds.covers(r, ratio))
            {
                prefix = false;
                continue;
            }
            if !prefix
                && kind == 3
                && let Some(px) = image_payload::rendered(s, doc, page, obj, 1.0)?
            {
                let mut sampled = 0;
                let mut transparent = 0;
                for a in px.pixels.iter().skip(3).step_by(16) {
                    sampled += 1;
                    if *a < 250 {
                        transparent += 1;
                    }
                }
                if sampled > 0 && transparent as f64 / sampled as f64 > 0.5 {
                    continue;
                }
            }
            let certain = kind != 2 || colored;
            let suspect = !certain && prefix && opaque;
            let candidate = certain || suspect;
            if prefix || candidate || raster {
                count = i + 1;
            }
            if candidate {
                raster = true;
                sure |= certain;
                if let Some(handles) = form_text {
                    texts.extend(handles);
                }
            }
        }
        Ok(Stack {
            count,
            raster,
            suspect_only: !sure,
            texts,
        })
    })
}
fn near_white(pixels: &[u8]) -> bool {
    pixels
        .chunks(16)
        .all(|p| p.len() >= 3 && p[0] >= 0xf2 && p[1] >= 0xf2 && p[2] >= 0xf2)
}
pub(super) fn bake(
    s: &mut PdfiumSession,
    doc: u64,
    index: usize,
    count: usize,
) -> Result<Option<PageRender>, PdfiumError> {
    Ok(s.with_page(doc, index, |s, page| {
        let total = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
        render::strip_page_objects(s, page, count..total, |_| false)?;
        let Some(rendered) = render::page(s, page, None, 1.5)? else {
            return Ok(None);
        };
        let image = image::load_from_memory(&rendered.data)
            .map_err(|e| PdfiumError::from(e.to_string()))?
            .to_rgba8();
        Ok((!near_white(image.as_raw())).then_some(rendered))
    })?
    .flatten())
}

pub(super) fn remove_buried(
    s: &mut PdfiumSession,
    page: u64,
    stack: &Stack,
    chars: &mut Vec<PdfChar>,
) -> Result<(), PdfiumError> {
    let mut buried = stack.texts.clone();
    for i in 0..stack.count {
        if let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)?
            && fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? == 1.0
        {
            buried.insert(obj);
        }
    }
    if buried.is_empty() {
        return Ok(());
    }
    let Some(tp) = fpdf!(handle s, "FPDFText_LoadPage", ptr(page))? else {
        return Ok(());
    };
    let result = (|| {
        let mut keep = Vec::with_capacity(chars.len());
        for c in chars.drain(..) {
            let remove = if let Some(i) = c.pdf_char_index {
                fpdf!(handle s, "FPDFText_GetTextObject", ptr(tp), i)?
                    .is_some_and(|id| buried.contains(&id))
            } else {
                false
            };
            if !remove {
                keep.push(c);
            }
        }
        *chars = keep;
        Ok(())
    })();
    let close = fpdf!(s, "FPDFText_ClosePage", ptr(tp));
    match (result, close) {
        (Err(e), _) | (Ok(_), Err(e)) => Err(e),
        (Ok(v), Ok(_)) => Ok(v),
    }
}
#[cfg(test)]
mod tests {
    use super::near_white;

    #[test]
    fn background_probe_samples_last_partial_group() {
        assert!(near_white(&[255, 255, 255, 255]));
        assert!(!near_white(&[0, 255, 255, 255]));
        let mut pixels = vec![255; 20];
        pixels[16] = 241;
        assert!(!near_white(&pixels));
        pixels[16] = 242;
        assert!(near_white(&pixels));
    }
}
