//! Probe PDFium pattern fallback fills and retain their true painted pixels.
use super::bitmap::{self, Rgba};
use super::geometry::Rect;
use super::ir::ImageBlock;
use super::paths::rect_in;
use super::render;
use crate::host::d2::pdf::pdfium_session::{
    PdfiumError, PdfiumSession, fpdf, ptr, ptr_at, u32_le_at as u32at,
};
use std::collections::HashSet;

fn alone(
    s: &mut PdfiumSession,
    doc: u64,
    page_index: usize,
    index: usize,
    r: Rect,
    scale: f64,
) -> Result<Option<Rgba>, PdfiumError> {
    Ok(s.with_page(doc, page_index, |s, page| {
        let count = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
        render::strip_page_objects(s, page, 0..count, |i| i == index)?;
        let pw = fpdf!(f64 s, "FPDF_GetPageWidthF", ptr(page))?;
        let ph = fpdf!(f64 s, "FPDF_GetPageHeightF", ptr(page))?;
        render::render_rgba(s, page, r, pw, ph, scale, 0, 1)
    })?
    .flatten())
}
#[derive(Debug, PartialEq)]
enum Verdict {
    Flat,
    Pattern,
    Invisible,
}

fn probe_verdict(pixels: &[u8], channel: u32) -> Verdict {
    let mut sampled = 0;
    let mut covered = 0;
    let mut off = false;
    for p in pixels.as_chunks::<4>().0 {
        sampled += 1;
        if p[3] < 8 {
            continue;
        }
        covered += 1;
        off |= (0..3).any(|k| (p[k] as i32 - channel as i32).abs() > 24);
    }
    if sampled == 0 || (covered as f64) / (sampled as f64) < 0.05 {
        Verdict::Invisible
    } else if off {
        Verdict::Pattern
    } else {
        Verdict::Flat
    }
}

pub(super) fn read(
    s: &mut PdfiumSession,
    doc: u64,
    index: usize,
    page: u64,
    width: f64,
    height: f64,
    skip: usize,
) -> Result<(Vec<ImageBlock>, HashSet<usize>), PdfiumError> {
    s.with_buffer(16, |s, scratch| {
        let total = fpdf!(f64 s, "FPDFPage_CountObjects", ptr(page))? as usize;
        let mut candidates = Vec::new();
        for i in skip..total {
            let Some(obj) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
                continue;
            };
            if fpdf!(f64 s, "FPDFPageObj_GetType", ptr(obj))? != 2.0
                || !fpdf!(bool s, "FPDFPath_GetDrawMode", ptr(obj), ptr_at(scratch, 0), ptr_at(scratch, 4))?
                || u32at(&s.read(scratch, 0, 4)?, 0) == 0
            {
                continue;
            }
            let Some(c) = s.obj_rgba_in("FPDFPageObj_GetFillColor", obj, scratch)? else {
                continue;
            };
            let channel = c[0];
            if channel != c[1]
                || channel != c[2]
                || !matches!(channel, 0xff | 0xbf)
                || c[3] <= 20
            {
                continue;
            }
            let Some(b) = rect_in(s, obj, scratch)? else {
                continue;
            };
            let r = Rect::new(b.x0.max(0.0), b.y0.max(0.0), b.x1.min(width), b.y1.min(height));
            if r.width() < 12.0 || r.height() < 12.0 || r.area() < 400.0 {
                continue;
            }
            candidates.push((i, r, channel));
        }
        candidates.sort_by(|a, b| b.1.area().total_cmp(&a.1.area()));
        let mut images = Vec::new();
        let mut consumed = HashSet::new();
        for (i, r, channel) in candidates.into_iter().take(48) {
            let Some(probe) = alone(s, doc, index, i, r, 24.0 / r.width().max(r.height()))? else {
                continue;
            };
            match probe_verdict(&probe.pixels, channel) {
                Verdict::Invisible => {
                    consumed.insert(i);
                    continue;
                }
                Verdict::Flat if channel != 0xbf => continue,
                _ => {}
            }
            let scale = 1.5_f64.min((4_000_000.0 / r.area()).sqrt());
            let Some(px) = alone(s, doc, index, i, r, scale)? else {
                continue;
            };
            let data = bitmap::encode_png(&px).map_err(PdfiumError::from)?;
            consumed.insert(i);
            images.push(ImageBlock {
                bounds: r,
                data,
                mime: "image/png".into(),
                z: Some(i as i64),
                synthetic: true,
                ..Default::default()
            });
        }
        Ok((images, consumed))
    })
}

#[cfg(test)]
mod tests {
    use super::{Verdict, probe_verdict};

    #[test]
    fn probes_visible_flat_pattern_and_soft_mask() {
        assert_eq!(probe_verdict(&[255, 255, 255, 8], 255), Verdict::Flat);
        assert_eq!(probe_verdict(&[230, 255, 255, 255], 255), Verdict::Pattern);
        assert_eq!(probe_verdict(&[255, 255, 255, 7], 255), Verdict::Invisible);
        let mut pixels = vec![0; 80];
        pixels[0..4].copy_from_slice(&[255, 255, 255, 255]);
        assert_eq!(probe_verdict(&pixels, 255), Verdict::Flat);
        pixels.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(probe_verdict(&pixels, 255), Verdict::Invisible);
    }
}
