//! PDF editor text content and final-output verification.
use super::super::job_source::{
    ipc_as_num as number, ipc_as_str as text, ipc_field as field, ipc_flag as flag, ipc_obj,
    ipc_page_index as page_index,
};
use super::super::pdfium_session::{
    IDENTITY_MATRIX as ID, PdfiumSession, concat_matrix as concat, finish_with, fpdf, ptr,
    transform_rect as transformed,
};
use shell_contract::{IpcValue, runtime::CancelToken};
use std::{collections::HashMap, sync::LazyLock};

mod execution;
mod font;
mod inserts;
mod matching;
mod rebuild;
mod validation;

pub(super) fn apply_text_edits(
    bytes: &[u8],
    edits: &[IpcValue],
    cancel: &CancelToken,
) -> Result<(Vec<u8>, Vec<IpcValue>), String> {
    let (bytes, mut skipped) = execution::apply(
        bytes,
        edits,
        cancel,
        super::super::pdf_codec::relabel_opentype_font_files,
    )?;
    for item in &mut skipped {
        if let IpcValue::Object(fields) = item {
            fields.retain(|(key, _)| key != "__previewProbe")
        }
    }
    Ok((bytes, skipped))
}
pub(super) fn apply_text_inserts(
    bytes: &[u8],
    edits: &[IpcValue],
    cancel: &CancelToken,
) -> Result<(Vec<u8>, Vec<IpcValue>), String> {
    inserts::apply(
        bytes,
        edits,
        cancel,
        super::super::pdf_codec::relabel_opentype_font_files,
    )
}
pub(super) fn validate_text_edits(
    bytes: &[u8],
    edits: &[IpcValue],
    cancel: &CancelToken,
) -> Result<IpcValue, String> {
    validation::validate(bytes, edits, cancel)
}
pub(super) fn can_draw_text(
    text: &str,
    font: Option<&str>,
    bold: bool,
    italic: bool,
) -> Result<bool, String> {
    Ok(validation::can_draw(text, font, bold, italic))
}
pub(super) fn erase_text_runs(
    session: &mut PdfiumSession,
    doc: u64,
    page: u64,
    page_index: f64,
    bytes: &[u8],
    probes: &[IpcValue],
    cancel: &CancelToken,
) -> Result<Vec<bool>, String> {
    let index = if page_index.is_finite()
        && page_index >= 0.0
        && page_index.fract() == 0.0
        && page_index <= u32::MAX as f64
    {
        page_index as usize
    } else {
        usize::MAX
    };
    execution::erase(session, doc, page, index, bytes, probes, cancel)
}

fn skip(page: IpcValue, reason: String) -> IpcValue {
    ipc_obj!("pageIndex" => page, "reason" => IpcValue::String(reason))
}

static RADICALS: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/pdf/src/shared/radicals.ts"
    ));
    fn code(s: &str) -> Option<char> {
        let s = s.trim().strip_prefix("'\\u")?.split('\'').next()?;
        let s = s
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or(s);
        char::from_u32(u32::from_str_radix(s, 16).ok()?)
    }
    source
        .lines()
        .filter_map(|line| {
            let (a, b) = line.split_once(':')?;
            Some((code(a)?, code(b)?))
        })
        .collect()
});
fn norm(text: &str) -> String {
    let folded = text
        .chars()
        .map(|c| RADICALS.get(&c).copied().unwrap_or(c))
        .collect::<String>();
    main_core::pdf::font_locate::nfkc(&folded)
        .chars()
        .filter(|c| !jscompat::is_js_space(*c))
        .collect()
}
#[derive(Clone, Debug)]
struct TextObject {
    handle: u64,
    index: usize,
    font: Option<u64>,
    text: String,
    bounds: [f64; 4],
    chain: Vec<u64>,
    ordinals: Vec<usize>,
}
type Matrix = [f64; 6];
fn object_text(
    session: &mut PdfiumSession,
    obj: u64,
    text_page: u64,
    to_page: Matrix,
    index: usize,
    chain: &[u64],
    ordinals: &[usize],
) -> Result<Option<TextObject>, String> {
    let len =
        usize::try_from(fpdf!(i64 session, "FPDFTextObj_GetText", ptr(obj), ptr(text_page), 0, 0)?)
            .map_err(|_| "invalid PDF text length")?;
    let text = if len > 2 {
        session.with_buffer(len, |s, b| {
            fpdf!(
                s,
                "FPDFTextObj_GetText",
                ptr(obj),
                ptr(text_page),
                ptr(b),
                len
            )?;
            s.read_utf16le(b, len)
        })?
    } else {
        String::new()
    };
    let font = fpdf!(handle session, "FPDFTextObj_GetFont", ptr(obj))?;
    Ok(session.obj_bounds(obj)?.map(|bounds| TextObject {
        handle: obj,
        index,
        font,
        text,
        bounds: transformed(bounds, to_page),
        chain: chain.to_vec(),
        ordinals: ordinals.to_vec(),
    }))
}
#[allow(clippy::too_many_arguments)]
fn walk(
    session: &mut PdfiumSession,
    parent: u64,
    text_page: u64,
    is_form: bool,
    to_page: Matrix,
    chain: &mut Vec<u64>,
    ordinals: &mut Vec<usize>,
    top: usize,
    out: &mut Vec<TextObject>,
) -> Result<(), String> {
    if chain.len() > 8 {
        return Ok(());
    }
    let (count, get) = if is_form {
        ("FPDFFormObj_CountObjects", "FPDFFormObj_GetObject")
    } else {
        ("FPDFPage_CountObjects", "FPDFPage_GetObject")
    };
    let n = fpdf!(i64 session, count, ptr(parent))?;
    let mut ordinal = 0;
    for i in 0..n {
        let Some(obj) = fpdf!(handle session, get, ptr(parent), i)? else {
            continue;
        };
        let kind = fpdf!(i64 session, "FPDFPageObj_GetType", ptr(obj))?;
        let index = if is_form {
            top
        } else {
            usize::try_from(i).map_err(|_| "invalid page object index")?
        };
        if kind == 1 {
            if let Some(obj) =
                object_text(session, obj, text_page, to_page, index, chain, ordinals)?
            {
                out.push(obj)
            }
        } else if kind == 5 {
            let transform = concat(session.obj_matrix(obj)?, to_page);
            chain.push(obj);
            ordinals.push(ordinal);
            walk(
                session, obj, text_page, true, transform, chain, ordinals, index, out,
            )?;
            chain.pop();
            ordinals.pop();
            ordinal += 1
        }
    }
    Ok(())
}
fn push_group<K: PartialEq, T>(groups: &mut Vec<(K, Vec<T>)>, key: K, item: T) {
    if let Some((_, list)) = groups.iter_mut().find(|(k, _)| *k == key) {
        list.push(item);
    } else {
        groups.push((key, vec![item]));
    }
}
fn walk_page(
    session: &mut PdfiumSession,
    page: u64,
    text_page: u64,
) -> Result<Vec<TextObject>, String> {
    let mut objects = Vec::new();
    walk(
        session,
        page,
        text_page,
        false,
        ID,
        &mut Vec::new(),
        &mut Vec::new(),
        0,
        &mut objects,
    )?;
    Ok(objects)
}
fn forms_exclusive(
    tree: &mut Option<super::form_draw_tree::FormDrawTree>,
    source: &[u8],
    page_index: usize,
    objects: &[TextObject],
    indices: &[usize],
) -> Result<bool, String> {
    if !indices.iter().any(|&i| !objects[i].chain.is_empty()) {
        return Ok(true);
    }
    if tree.is_none() {
        *tree = Some(super::form_draw_tree::FormDrawTree::load(source)?);
    }
    Ok(!indices.iter().any(|&i| {
        !objects[i].chain.is_empty()
            && !tree
                .as_ref()
                .is_some_and(|t| t.exclusive(page_index, &objects[i].ordinals))
    }))
}
fn ordered(objects: &[TextObject]) -> Vec<&TextObject> {
    let mut all = objects.iter().collect::<Vec<_>>();
    all.sort_by(|a, b| b.bounds[3].total_cmp(&a.bounds[3]));
    let mut rows: Vec<Vec<&TextObject>> = Vec::new();
    for o in all {
        let same = rows.last().and_then(|r| r.first()).is_some_and(|first| {
            let overlap = first.bounds[3].min(o.bounds[3]) - first.bounds[1].max(o.bounds[1]);
            overlap >= 0.5 * (first.bounds[3] - first.bounds[1]).min(o.bounds[3] - o.bounds[1])
        });
        if !same {
            rows.push(Vec::new())
        }
        if let Some(row) = rows.last_mut() {
            row.push(o)
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.bounds[0].total_cmp(&b.bounds[0]))
    }
    rows.into_iter().flatten().collect()
}

pub(super) fn verify_text_edits(
    bytes: &[u8],
    edits: &[IpcValue],
    password: Option<&str>,
    cancel: &CancelToken,
) -> Result<Vec<IpcValue>, String> {
    let mut session = PdfiumSession::open_with_cancel(bytes, password, cancel.clone())?;
    let doc = session.document();
    let count = fpdf!(i64 session, "FPDF_GetPageCount", ptr(doc))?;
    let mut failures = Vec::new();
    let mut pages: Vec<(usize, Vec<&IpcValue>)> = Vec::new();
    for edit in edits {
        let original = field(edit, "pageIndex")
            .cloned()
            .unwrap_or(IpcValue::Undefined);
        let Some(page) =
            page_index(Some(&original)).filter(|p| i64::try_from(*p).is_ok_and(|p| p < count))
        else {
            failures.push(skip(original, "page missing from saved output".into()));
            continue;
        };
        push_group(&mut pages, page, edit);
    }
    for (index, group) in pages {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let Some(page) = fpdf!(handle session, "FPDF_LoadPage", ptr(doc), index)? else {
            for _ in group {
                failures.push(skip(
                    IpcValue::Number(index as f64),
                    "page unreadable in saved output".into(),
                ))
            }
            continue;
        };
        let result = session.with_text_page(page, |session, text_page| {
            let objects = walk_page(session, page, text_page)?;
            let stream = norm(&objects.iter().map(|o| o.text.as_str()).collect::<String>());
            let visual = norm(
                &ordered(&objects)
                    .iter()
                    .map(|o| o.text.as_str())
                    .collect::<String>(),
            );
            for edit in group {
                let replacement = text(field(edit, "newText")).unwrap_or("");
                for line in replacement.split('\n') {
                    let line = norm(line);
                    if !line.is_empty() && !stream.contains(&line) && !visual.contains(&line) {
                        let snippet = line.encode_utf16().take(20).collect::<Vec<_>>();
                        failures.push(skip(
                            IpcValue::Number(index as f64),
                            format!(
                                "replacement text missing from saved output (\"{}\")",
                                String::from_utf16_lossy(&snippet)
                            ),
                        ));
                        break;
                    }
                }
            }
            Ok(())
        });
        finish_with(result, || {
            fpdf!(session, "FPDF_ClosePage", ptr(page))?;
            Ok(())
        })?;
    }
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_radicals_and_whitespace_match() {
        assert_eq!(norm("⺅ Ａ\n"), norm("亻A"));
    }
    #[test]
    fn geometry_order_tracks_visual_rows() {
        let make = |text: &str, bounds| TextObject {
            handle: 0,
            index: 0,
            font: None,
            text: text.into(),
            bounds,
            chain: vec![],
            ordinals: vec![],
        };
        let objs = vec![
            make("B", [20.0, 0.0, 30.0, 10.0]),
            make("A", [0.0, 0.0, 10.0, 10.0]),
        ];
        assert_eq!(
            ordered(&objs)
                .iter()
                .map(|o| o.text.as_str())
                .collect::<String>(),
            "AB"
        );
    }
}
