//! Preserve the source object's outline and synthetic bold stroke.
use super::super::PdfiumSession;
use crate::host::d2::pdf::pdfium_session::{PdfiumError, f32_le, fpdf, ptr};

#[derive(Clone, Copy)]
pub(super) struct Stroke {
    pub mode: i64,
    pub color: [u8; 4],
    pub width: f64,
    pub same_as_fill: bool,
}
pub(super) fn color(
    s: &mut PdfiumSession,
    obj: u64,
    method: &str,
) -> Result<Option<[u8; 4]>, String> {
    Ok(s.obj_rgba(method, obj)?
        .map(|c| [c[0] as u8, c[1] as u8, c[2] as u8, c[3] as u8]))
}
pub(super) fn read(s: &mut PdfiumSession, obj: u64) -> Result<Option<Stroke>, String> {
    let mode = fpdf!(i64 s, "FPDFTextObj_GetTextRenderMode", ptr(obj))?;
    if mode != 2 && mode != 6 {
        return Ok(None);
    }
    let Some(stroke) = color(s, obj, "FPDFPageObj_GetStrokeColor")? else {
        return Ok(None);
    };
    let width = s.with_buffer(4, |s, b| -> Result<f64, PdfiumError> {
        if !fpdf!(bool s, "FPDFPageObj_GetStrokeWidth", ptr(obj), ptr(b))? {
            return Ok(0.0);
        }
        f32_le(&s.read(b, 0, 4)?, 0)
    })?;
    let same_as_fill =
        color(s, obj, "FPDFPageObj_GetFillColor")?.is_some_and(|fill| fill[..3] == stroke[..3]);
    Ok(Some(Stroke {
        mode,
        color: stroke,
        width,
        same_as_fill,
    }))
}
pub(super) fn apply(
    s: &mut PdfiumSession,
    obj: u64,
    color: [u8; 4],
    width: f64,
    mode: i64,
) -> Result<(), String> {
    fpdf!(s, "FPDFTextObj_SetTextRenderMode", ptr(obj), mode)?;
    fpdf!(
        s,
        "FPDFPageObj_SetStrokeColor",
        ptr(obj),
        color[0],
        color[1],
        color[2],
        color[3]
    )?;
    fpdf!(s, "FPDFPageObj_SetStrokeWidth", ptr(obj), width)?;
    fpdf!(s, "FPDFPageObj_SetLineJoin", ptr(obj), 1)?;
    Ok(())
}
