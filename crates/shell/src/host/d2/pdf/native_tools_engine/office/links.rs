//! Read supported URI and in-document links and attach them to source glyphs.
use super::geometry::Rect;
use super::ir::PdfChar;
use crate::host::d2::pdf::pdfium_session::{
    PdfiumError, PdfiumSession, f32_le_at as n, fpdf, ptr, ptr_at, u32_le_at,
};

struct Link {
    rect: Rect,
    href: String,
}
fn safe_uri(uri: &str) -> bool {
    if uri
        .chars()
        .any(|c| c < '\u{20}' || c == '\u{7f}' || jscompat::is_js_space(c))
    {
        return false;
    }
    let lower = uri.to_ascii_lowercase();
    ["http:", "https:", "ftp:", "mailto:", "tel:"]
        .iter()
        .any(|p| lower.starts_with(p))
}
fn uri(s: &mut PdfiumSession, doc: u64, action: u64) -> Result<String, PdfiumError> {
    let len = fpdf!(f64 s, "FPDFAction_GetURIPath", ptr(doc), ptr(action), 0, 0)? as usize;
    if len <= 1 || len > 8192 {
        return Ok(String::new());
    }
    s.with_buffer(len, |s, b| {
        fpdf!(f64 s, "FPDFAction_GetURIPath", ptr(doc), ptr(action), ptr(b), len)?;
        let data = s.read(b, 0, len - 1)?;
        Ok(jscompat::trim(&String::from_utf8_lossy(&data)).to_owned())
    })
}
pub(super) fn tag(
    s: &mut PdfiumSession,
    doc: u64,
    page: u64,
    chars: &mut [PdfChar],
) -> Result<(), PdfiumError> {
    for name in [
        "FPDFLink_Enumerate",
        "FPDFLink_GetAnnotRect",
        "FPDFLink_GetAction",
        "FPDFLink_GetDest",
        "FPDFAction_GetType",
        "FPDFAction_GetDest",
        "FPDFAction_GetURIPath",
        "FPDFDest_GetDestPageIndex",
    ] {
        if !s.supports(name)? {
            return Ok(());
        }
    }
    s.with_buffer(24, |s, scratch| {
        s.write(scratch, 0, &[0, 0, 0, 0])?;
        let mut links = Vec::new();
        while links.len() < 2000
            && fpdf!(bool s, "FPDFLink_Enumerate", ptr(page), ptr_at(scratch, 0), ptr_at(scratch, 4))?
        {
            let link = u32_le_at(&s.read(scratch, 4, 4)?, 0) as u64;
            if link == 0 || !fpdf!(bool s, "FPDFLink_GetAnnotRect", ptr(link), ptr_at(scratch, 8))? {
                continue;
            }
            let bytes = s.read(scratch, 8, 16)?;
            let rect = Rect::new(n(&bytes, 0).min(n(&bytes, 8)), n(&bytes, 4).min(n(&bytes, 12)), n(&bytes, 0).max(n(&bytes, 8)), n(&bytes, 4).max(n(&bytes, 12)));
            if rect.x1 <= rect.x0 || rect.y1 <= rect.y0 {
                continue;
            }
            let action = fpdf!(handle s, "FPDFLink_GetAction", ptr(link))?;
            let mut href = String::new();
            let dest = if let Some(action) = action {
                match fpdf!(f64 s, "FPDFAction_GetType", ptr(action))? as i32 {
                    3 => {
                        href = uri(s, doc, action)?;
                        None
                    }
                    1 => fpdf!(handle s, "FPDFAction_GetDest", ptr(doc), ptr(action))?,
                    _ => None,
                }
            } else {
                fpdf!(handle s, "FPDFLink_GetDest", ptr(doc), ptr(link))?
            };
            if href.is_empty()
                && let Some(dest) = dest
            {
                let index = fpdf!(f64 s, "FPDFDest_GetDestPageIndex", ptr(doc), ptr(dest))? as i32;
                if index >= 0 {
                    href = format!("#_pdfpage{}", index + 1);
                }
            }
            if !href.is_empty() && (href.starts_with('#') || safe_uri(&href)) {
                links.push(Link { rect, href });
            }
        }
        for c in chars.iter_mut().filter(|c| !c.is_generated) {
            let x = (c.bounds.x0 + c.bounds.x1) / 2.0;
            let y = (c.bounds.y0 + c.bounds.y1) / 2.0;
            if let Some(link) = links
                .iter()
                .find(|l| x >= l.rect.x0 && x <= l.rect.x1 && y >= l.rect.y0 && y <= l.rect.y1)
            {
                c.href = Some(link.href.clone());
            }
        }
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uri_schemes_and_whitespace_are_checked() {
        assert!(safe_uri("HTTPS://example.org/a"));
        assert!(safe_uri("mailto:a@example.org"));
        assert!(!safe_uri("javascript:alert(1)"));
        assert!(!safe_uri("https://host/a b"));
    }
}
