//! Permanent PDFium redaction with preflight against recoverable image and form data.

use super::super::job_source::{ipc_as_num, ipc_field, ipc_num};
use super::super::pdfium_session::{PdfiumSession, fpdf, ptr, rects_intersect};
use sha2::{Digest, Sha256};
use shell_contract::{IpcValue, runtime::CancelToken};
use std::collections::{HashMap, HashSet};

fn page(s: &mut PdfiumSession, doc: u64, index: usize) -> Result<u64, String> {
    fpdf!(handle s, "FPDF_LoadPage", ptr(doc), index)?
        .ok_or_else(|| format!("PDFium could not load redaction page {}", index + 1))
}
fn annotation_rect(s: &mut PdfiumSession, annot: u64, index: usize) -> Result<[f64; 4], String> {
    s.annot_rect(annot)?
        .ok_or_else(|| format!("PDFium could not inspect annotation on page {}", index + 1))
}
fn image_hash(s: &mut PdfiumSession, object: u64) -> Result<[u8; 32], String> {
    let len = usize::try_from(fpdf!(i64 s, "FPDFImageObj_GetImageDataRaw", ptr(object), 0, 0)?)
        .ok()
        .filter(|value| *value > 0)
        .ok_or("PDFium could not inspect image data safely")?;
    let bytes = s.with_buffer_str(len, |s, buffer| {
        let written = fpdf!(i64 s, "FPDFImageObj_GetImageDataRaw", ptr(object), ptr(buffer), len)?;
        if written != len as i64 {
            return Err("PDFium could not inspect image data safely".into());
        }
        Ok(s.read(buffer, 0, len)?)
    })?;
    Ok(Sha256::digest(bytes).into())
}
fn image_census(
    s: &mut PdfiumSession,
    object: u64,
    counts: &mut HashMap<[u8; 32], usize>,
    seen: &mut HashSet<u64>,
) -> Result<bool, String> {
    if !seen.insert(object) {
        return Ok(false);
    }
    match fpdf!(i64 s, "FPDFPageObj_GetType", ptr(object))? {
        3 => {
            *counts.entry(image_hash(s, object)?).or_insert(0) += 1;
            Ok(true)
        }
        5 => {
            let count = fpdf!(i64 s, "FPDFFormObj_CountObjects", ptr(object))?;
            let mut any = false;
            for i in 0..count {
                if let Some(child) = fpdf!(handle s, "FPDFFormObj_GetObject", ptr(object), i)? {
                    any |= image_census(s, child, counts, seen)?;
                }
            }
            Ok(any)
        }
        _ => Ok(false),
    }
}
fn check_page(
    s: &mut PdfiumSession,
    page: u64,
    index: usize,
    region: [f64; 4],
    counts: &HashMap<[u8; 32], usize>,
) -> Result<(), String> {
    let count = fpdf!(i64 s, "FPDFPage_CountObjects", ptr(page))?;
    for i in 0..count {
        let Some(object) = fpdf!(handle s, "FPDFPage_GetObject", ptr(page), i)? else {
            continue;
        };
        let Some(bounds) = s.obj_bounds(object)? else {
            continue;
        };
        if !rects_intersect(region, bounds) {
            continue;
        }
        match fpdf!(i64 s, "FPDFPageObj_GetType", ptr(object))? {
            3 if counts.get(&image_hash(s, object)?).copied().unwrap_or(0) > 1 => {
                return Err(format!(
                    "redaction intersects a shared image on page {}; refusing unsafe image mutation",
                    index + 1
                ));
            }
            5 => {
                let mut ignored = HashMap::new();
                if image_census(s, object, &mut ignored, &mut HashSet::new())? {
                    return Err(format!(
                        "redaction intersects an image Form XObject on page {}; refusing unsafe image mutation",
                        index + 1
                    ));
                }
            }
            _ => {}
        }
    }
    let count = fpdf!(i64 s, "FPDFPage_GetAnnotCount", ptr(page))?;
    for i in 0..count {
        let annot = fpdf!(handle s, "FPDFPage_GetAnnot", ptr(page), i)?
            .ok_or_else(|| format!("PDFium could not inspect annotation on page {}", index + 1))?;
        let subtype = fpdf!(i64 s, "FPDFAnnot_GetSubtype", ptr(annot))?;
        let hit = if subtype == 20 {
            rects_intersect(region, annotation_rect(s, annot, index)?)
        } else {
            false
        };
        fpdf!(s, "FPDFPage_CloseAnnot", ptr(annot))?;
        if hit {
            return Err(format!(
                "redaction intersects a form field on page {}; refusing recoverable field data",
                index + 1
            ));
        }
    }
    Ok(())
}
fn remove_annotations(
    s: &mut PdfiumSession,
    page: u64,
    index: usize,
    region: [f64; 4],
) -> Result<(), String> {
    let count = fpdf!(i64 s, "FPDFPage_GetAnnotCount", ptr(page))?;
    for i in (0..count).rev() {
        let annot = fpdf!(handle s, "FPDFPage_GetAnnot", ptr(page), i)?
            .ok_or_else(|| format!("PDFium could not inspect annotation on page {}", index + 1))?;
        let hit = rects_intersect(region, annotation_rect(s, annot, index)?);
        fpdf!(s, "FPDFPage_CloseAnnot", ptr(annot))?;
        if hit && !fpdf!(bool s, "FPDFPage_RemoveAnnot", ptr(page), i)? {
            return Err(format!(
                "PDFium could not remove annotation on page {}",
                index + 1
            ));
        }
    }
    Ok(())
}

pub(super) fn apply(
    bytes: &[u8],
    regions: &[IpcValue],
    cancel: &CancelToken,
) -> Result<Vec<u8>, String> {
    if regions.is_empty() || regions.len() > 500 {
        return Err("invalid redaction regions".into());
    }
    let mut parsed = Vec::with_capacity(regions.len());
    for region in regions {
        let index = ipc_num(region, "pageIndex")
            .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)
            .ok_or("invalid redaction page")?;
        let Some(IpcValue::Array(rect)) = ipc_field(region, "rect") else {
            return Err("invalid redaction rectangle".into());
        };
        if rect.len() != 4 {
            return Err("invalid redaction rectangle".into());
        }
        let mut coords = [0.0; 4];
        for (i, value) in rect.iter().enumerate() {
            coords[i] = ipc_as_num(Some(value))
                .filter(|n| n.is_finite() && n.abs() <= 3.402823466e38)
                .ok_or("invalid redaction rectangle")?;
        }
        if coords[0] == coords[2] || coords[1] == coords[3] {
            return Err("invalid redaction rectangle".into());
        }
        parsed.push((
            index as usize,
            [
                coords[0].min(coords[2]),
                coords[1].min(coords[3]),
                coords[0].max(coords[2]),
                coords[1].max(coords[3]),
            ],
        ));
    }
    let mut session = PdfiumSession::open_with_cancel(bytes, None, cancel.clone())?;
    let doc = session.document();
    let count = usize::try_from(fpdf!(i64 session, "FPDF_GetPageCount", ptr(doc))?)
        .map_err(|_| "invalid PDF page count")?;
    if parsed.iter().any(|(index, _)| *index >= count) {
        return Err("redaction page index out of range".into());
    }
    let mut counts = HashMap::new();
    for index in 0..count {
        let page = page(&mut session, doc, index)?;
        let total = fpdf!(i64 session, "FPDFPage_CountObjects", ptr(page))?;
        for i in 0..total {
            if let Some(object) = fpdf!(handle session, "FPDFPage_GetObject", ptr(page), i)? {
                image_census(&mut session, object, &mut counts, &mut HashSet::new())?;
            }
        }
        fpdf!(session, "FPDF_ClosePage", ptr(page))?;
    }
    for (index, rect) in &parsed {
        let page = page(&mut session, doc, *index)?;
        check_page(&mut session, page, *index, *rect, &counts)?;
        fpdf!(session, "FPDF_ClosePage", ptr(page))?;
    }
    for (index, rect) in parsed {
        let page = page(&mut session, doc, index)?;
        remove_annotations(&mut session, page, index, rect)?;
        let annot = fpdf!(handle session, "FPDFPage_CreateAnnot", ptr(page), 28)?
            .ok_or_else(|| format!("PDFium could not create redaction on page {}", index + 1))?;
        let mut raw = [0u8; 16];
        for (i, value) in rect.iter().enumerate() {
            raw[i * 4..i * 4 + 4].copy_from_slice(&(*value as f32).to_le_bytes());
        }
        session.with_buffer_str(16, |session, buffer| {
            session.write(buffer, 0, &raw)?;
            if !fpdf!(bool session, "FPDFAnnot_SetRect", ptr(annot), ptr(buffer))? {
                return Err(format!(
                    "PDFium rejected redaction rectangle on page {}",
                    index + 1
                ));
            }
            Ok(())
        })?;
        if !fpdf!(bool session, "EPDFAnnot_SetColor", ptr(annot), 2, 0, 0, 0)? {
            return Err(format!(
                "PDFium could not style redaction on page {}",
                index + 1
            ));
        }
        if !fpdf!(bool session, "EPDFAnnot_ApplyRedaction", ptr(page), ptr(annot))? {
            return Err(format!(
                "PDFium could not apply redaction on page {}",
                index + 1
            ));
        }
        let blackout = fpdf!(
            handle session,
            "FPDFPageObj_CreateNewRect",
            rect[0],
            rect[3],
            rect[2] - rect[0],
            rect[1] - rect[3]
        )?
        .ok_or("PDFium could not create blackout")?;
        if !fpdf!(bool session, "FPDFPageObj_SetFillColor", ptr(blackout), 0, 0, 0, 255)?
            || !fpdf!(bool session, "FPDFPath_SetDrawMode", ptr(blackout), 1, 0)?
        {
            return Err("PDFium could not create blackout".into());
        }
        fpdf!(session, "FPDFPage_InsertObject", ptr(page), ptr(blackout))?;
        fpdf!(session, "FPDFPage_CloseAnnot", ptr(annot))?;
        if !fpdf!(bool session, "FPDFPage_GenerateContent", ptr(page))? {
            return Err(format!(
                "PDFium could not serialize redaction on page {}",
                index + 1
            ));
        }
        fpdf!(session, "FPDF_ClosePage", ptr(page))?;
    }
    Ok(session.save_as_copy()?)
}
