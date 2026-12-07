//! PDF Info dictionary values used by document classification.
use crate::host::d2::pdf::pdfium_session::{PdfiumError, PdfiumSession, fpdf, ptr};

pub(super) fn read(
    s: &mut PdfiumSession,
    doc: u64,
    tag: &str,
) -> Result<Option<String>, PdfiumError> {
    s.with_buffer(tag.len() + 1, |s, key| {
        let mut name = tag.as_bytes().to_vec();
        name.push(0);
        s.write(key, 0, &name)?;
        let needed = fpdf!(f64 s, "FPDF_GetMetaText", ptr(doc), ptr(key), 0, 0)? as usize;
        if needed <= 2 {
            return Ok(None);
        }
        s.with_buffer(needed, |s, buffer| {
            fpdf!(f64 s, "FPDF_GetMetaText", ptr(doc), ptr(key), ptr(buffer), needed)?;
            let value = s.read_utf16le(buffer, needed)?;
            let value = jscompat::trim(&value);
            Ok((!value.is_empty()).then(|| value.to_owned()))
        })
    })
}
