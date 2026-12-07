//! Image-object payload selection, mask rendering, and original JPEG preservation.
use super::bitmap::{self, Rgba};
use super::geometry::Rect;
use super::ir::ImageBlock;
use crate::host::d2::pdf::pdfium_session::{
    PdfiumError, PdfiumSession, f32_le_at, fpdf, ptr, ptr_at, u32_le_at,
};

#[derive(Clone, Copy)]
pub(super) struct Crop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}
pub(super) fn rendered(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    obj: u64,
    requested: f64,
) -> Result<Option<Rgba>, PdfiumError> {
    s.with_buffer(24, |s, scratch| {
        let original = if fpdf!(bool s, "FPDFPageObj_GetMatrix", ptr(obj), ptr(scratch))? {
            Some(s.read(scratch, 0, 24)?)
        } else {
            None
        };
        let mut scale = requested;
        if let Some(bytes) = &original {
            let area = f32_le_at(bytes, 0).hypot(f32_le_at(bytes, 4))
                * f32_le_at(bytes, 8).hypot(f32_le_at(bytes, 12));
            if area * scale * scale > 24_000_000.0 {
                scale = (24_000_000.0 / area.max(1.0)).sqrt();
            }
        }
        let restore = if scale != 1.0
            && let Some(bytes) = &original
        {
            let mut changed = bytes.clone();
            for i in (0..16).step_by(4) {
                changed[i..i + 4]
                    .copy_from_slice(&((f32_le_at(bytes, i) * scale) as f32).to_le_bytes());
            }
            s.write(scratch, 0, &changed)?;
            fpdf!(f64 s, "FPDFPageObj_SetMatrix", ptr(obj), ptr(scratch))?;
            true
        } else {
            false
        };
        let image = (|| {
            let Some(bitmap) =
                fpdf!(handle s, "FPDFImageObj_GetRenderedBitmap", ptr(doc), ptr(page), ptr(obj))?
            else {
                return Ok(None);
            };
            let decoded = bitmap::bitmap_to_rgba(s, bitmap);
            let destroyed = fpdf!(s, "FPDFBitmap_Destroy", ptr(bitmap));
            match (decoded, destroyed) {
                (Err(e), _) | (Ok(_), Err(e)) => Err(e),
                (Ok(v), Ok(_)) => Ok(v),
            }
        })();
        let restored = if restore {
            s.write(scratch, 0, original.as_ref().expect("matrix retained"))?;
            fpdf!(s, "FPDFPageObj_SetMatrix", ptr(obj), ptr(scratch)).map(|_| ())
        } else {
            Ok(())
        };
        match (image, restored) {
            (Err(e), _) | (Ok(_), Err(e)) => Err(e),
            (Ok(v), Ok(())) => Ok(v),
        }
    })
}
fn filters(s: &mut PdfiumSession, obj: u64) -> Result<Vec<String>, PdfiumError> {
    let n = fpdf!(f64 s, "FPDFImageObj_GetImageFilterCount", ptr(obj))? as i32;
    let mut result = Vec::new();
    for i in 0..n {
        let len = fpdf!(f64 s, "FPDFImageObj_GetImageFilter", ptr(obj), i, 0, 0)? as usize;
        if len == 0 {
            continue;
        }
        result.push(s.with_buffer(len, |s, buffer| {
            fpdf!(f64 s, "FPDFImageObj_GetImageFilter", ptr(obj), i, ptr(buffer), len)?;
            Ok(String::from_utf8_lossy(&s.read(buffer, 0, len - 1)?).into_owned())
        })?);
    }
    Ok(result)
}
fn raw_jpeg(s: &mut PdfiumSession, obj: u64) -> Result<Option<Vec<u8>>, PdfiumError> {
    let size = fpdf!(f64 s, "FPDFImageObj_GetImageDataRaw", ptr(obj), 0, 0)? as usize;
    if size == 0 {
        return Ok(None);
    }
    s.with_buffer(size, |s, buffer| {
        fpdf!(f64 s, "FPDFImageObj_GetImageDataRaw", ptr(obj), ptr(buffer), size)?;
        let bytes = s.read(buffer, 0, size)?;
        Ok(matches!(bitmap::jpeg_sof_components(&bytes), 1 | 3).then_some(bytes))
    })
}
#[allow(clippy::too_many_arguments)]
pub(super) fn extract(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    obj: u64,
    bounds: Rect,
    crop: Option<Crop>,
    alpha: u32,
    rotation: i32,
    mirror: (bool, bool),
) -> Result<Option<ImageBlock>, PdfiumError> {
    let (w, h) = s.with_buffer(8, |s, scratch| {
        if !fpdf!(bool s, "FPDFImageObj_GetImagePixelSize", ptr(obj), ptr_at(scratch, 0), ptr_at(scratch, 4))?
        {
            return Ok((0, 0));
        }
        let b = s.read(scratch, 0, 8)?;
        Ok((u32_le_at(&b, 0), u32_le_at(&b, 4)))
    })?;
    let mut px = rendered(s, doc, page, obj, 1.0)?;
    let transparent = px
        .as_ref()
        .is_some_and(|p| p.pixels.iter().skip(3).step_by(4).any(|a| *a < 250));
    let needs_surgery = crop.is_some() || alpha < 250 || rotation != 0 || mirror.0 || mirror.1;
    if !transparent
        && !needs_surgery
        && w > 0
        && h > 0
        && filters(s, obj)? == ["DCTDecode"]
        && let Some(data) = raw_jpeg(s, obj)?
    {
        return Ok(Some(ImageBlock {
            bounds,
            data,
            mime: "image/jpeg".into(),
            ..Default::default()
        }));
    }
    let Some(mut image) = px.take() else {
        return Ok(None);
    };
    let gain =
        (w as f64 / (image.width.max(1) as f64)).max(h as f64 / (image.height.max(1) as f64));
    if gain > 1.3 {
        let scale = gain
            .min(4096.0 / image.width.max(1) as f64)
            .min(4096.0 / image.height.max(1) as f64);
        if scale > 1.0
            && let Some(high) = rendered(s, doc, page, obj, scale)?
        {
            image = high;
        }
    }
    if mirror.0 || mirror.1 {
        image = bitmap::mirror(image, mirror.0, mirror.1);
    }
    if let Some(c) = crop {
        let Some(cropped) = bitmap::crop(&image, c.left, c.top, c.right, c.bottom) else {
            return Ok(None);
        };
        image = cropped;
    }
    if alpha < 250 {
        for a in image.pixels.iter_mut().skip(3).step_by(4) {
            *a = ((u32::from(*a) * alpha + 127) >> 8) as u8;
        }
    }
    if rotation != 0 {
        image = bitmap::rotate(image, rotation);
    }
    let data = bitmap::encode_png(&image).map_err(PdfiumError::from)?;
    Ok(Some(ImageBlock {
        bounds,
        data,
        mime: "image/png".into(),
        ..Default::default()
    }))
}
