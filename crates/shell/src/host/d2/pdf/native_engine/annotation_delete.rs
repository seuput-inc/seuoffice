//! Delete annotations only when their stable identity still matches.

use super::super::job_source::{ipc_as_rect, ipc_field, ipc_num, ipc_str};
use super::super::pdfium_session::{PdfiumSession, fpdf, ptr};
use shell_contract::{IpcValue, runtime::CancelToken};

fn rect_matches(actual: [f64; 4], expected: [f64; 4], note: bool) -> bool {
    let norm = |r: [f64; 4]| {
        [
            r[0].min(r[2]),
            r[1].min(r[3]),
            r[0].max(r[2]),
            r[1].max(r[3]),
        ]
    };
    let (a, b) = (norm(actual), norm(expected));
    if note {
        (a[0] - b[0]).abs() <= 2.0 && (a[3] - b[3]).abs() <= 2.0
    } else {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2.0)
    }
}

fn matches(session: &mut PdfiumSession, annot: u64, delete: &IpcValue) -> Result<bool, String> {
    let subtype = match ipc_str(delete, "subtype") {
        Some("highlight") => 9,
        Some("underline") => 10,
        Some("squiggly") => 11,
        Some("strikeout") => 12,
        Some("note") => 1,
        Some("polygon") => 7,
        _ => return Ok(false),
    };
    if fpdf!(session, "FPDFAnnot_GetSubtype", ptr(annot))?.as_i64() != Some(subtype) {
        return Ok(false);
    }
    let Some(expected) = ipc_as_rect(ipc_field(delete, "rect")) else {
        return Ok(false);
    };
    let Some(actual) = session.annot_rect(annot)? else {
        return Ok(false);
    };
    if !rect_matches(actual, expected, subtype == 1) {
        return Ok(false);
    }
    let expected = match ipc_field(delete, "contents") {
        None | Some(IpcValue::Undefined) => return Ok(true),
        Some(IpcValue::String(value)) => value.as_str(),
        _ => return Ok(false),
    };
    let content = session.with_buffer_str(9, |s, key| {
        s.write(key, 0, b"Contents\0")?;
        let len = fpdf!(s, "FPDFAnnot_GetStringValue", ptr(annot), ptr(key), 0, 0)?
            .as_u64()
            .ok_or("invalid annotation contents size")? as usize;
        if len <= 2 {
            return Ok(String::new());
        }
        s.with_buffer_str(len, |s, buf| {
            fpdf!(
                s,
                "FPDFAnnot_GetStringValue",
                ptr(annot),
                ptr(key),
                ptr(buf),
                len
            )?;
            Ok(s.read_utf16le(buf, len)?)
        })
    })?;
    Ok(content == expected)
}

pub(super) fn remove(
    session: &mut PdfiumSession,
    page: u64,
    delete: &IpcValue,
) -> Result<bool, String> {
    let object = ipc_num(delete, "objNum").unwrap_or(0.0);
    if let Some(annot) =
        fpdf!(handle session, "EPDFPage_GetAnnotByObjectNumber", ptr(page), object)?
    {
        let matched = matches(session, annot, delete)?;
        fpdf!(session, "FPDFPage_CloseAnnot", ptr(annot))?;
        if matched && fpdf!(bool session, "EPDFPage_RemoveAnnotByObjectNumber", ptr(page), object)?
        {
            return Ok(true);
        }
    }
    let count = fpdf!(i64 session, "FPDFPage_GetAnnotCount", ptr(page))?;
    for index in 0..count {
        let Some(annot) = fpdf!(handle session, "FPDFPage_GetAnnot", ptr(page), index)? else {
            continue;
        };
        let matched = matches(session, annot, delete)?;
        fpdf!(session, "FPDFPage_CloseAnnot", ptr(annot))?;
        if matched {
            return Ok(fpdf!(bool session, "FPDFPage_RemoveAnnot", ptr(page), index)?);
        }
    }
    Ok(false)
}

pub(super) fn apply(
    bytes: &[u8],
    deletes: &[IpcValue],
    cancel: &CancelToken,
) -> Result<Vec<u8>, String> {
    if cancel.is_cancelled() {
        return Err("PDF save cancelled".into());
    }
    if deletes.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mut session = PdfiumSession::open_with_cancel(bytes, None, cancel.clone())?;
    let doc = session.document();
    let count = fpdf!(i64 session, "FPDF_GetPageCount", ptr(doc))?;
    let mut pages: Vec<(i64, Vec<&IpcValue>)> = Vec::new();
    for delete in deletes {
        let Some(page) = ipc_num(delete, "pageIndex") else {
            continue;
        };
        if page < 0.0 || page >= count as f64 {
            continue;
        }
        let page = page as i64;
        if let Some((_, group)) = pages.iter_mut().find(|(index, _)| *index == page) {
            group.push(delete);
        } else {
            pages.push((page, vec![delete]));
        }
    }
    let mut removed = 0;
    for (index, group) in pages {
        let Some(page) = fpdf!(handle session, "FPDF_LoadPage", ptr(doc), index)? else {
            continue;
        };
        for delete in group {
            if remove(&mut session, page, delete)? {
                removed += 1;
            }
        }
        fpdf!(session, "FPDF_ClosePage", ptr(page))?;
    }
    if removed == 0 {
        return Ok(bytes.to_vec());
    }
    Ok(session.save_as_copy()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_match_top_left_while_other_annotations_match_all_bounds() {
        let original = [10.0, 20.0, 30.0, 40.0];
        let resized = [11.0, 5.0, 50.0, 39.0];
        assert!(rect_matches(original, resized, true));
        assert!(!rect_matches(original, resized, false));
        assert!(!rect_matches(original, [13.0, 20.0, 30.0, 40.0], true));
    }
}
