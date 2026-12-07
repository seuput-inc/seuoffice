//! Preserve untouched source objects, including their own fonts and spacing.
use super::super::{PdfiumSession, TextObject, field, ordered, text};
use super::fold::{fold, index_of, whitespace_clamp};
use super::style::RunStyle;
use crate::host::d2::pdf::pdfium_session::{PdfiumError, f32_le, f64_le, fpdf, ptr, ptr_at};
use shell_contract::IpcValue;
use std::collections::HashMap;

pub(super) struct Keep<'a> {
    pub src: &'a TextObject,
    pub start: usize,
    pub end: usize,
    pub advance: f64,
    pub x: f64,
    pub y: f64,
    pub color: Option<[u8; 3]>,
}

pub(super) fn plan<'a>(
    session: &mut PdfiumSession,
    text_page: u64,
    matches: &'a [TextObject],
    replacement: &str,
    styles: Option<&[Option<RunStyle>]>,
    color: Option<[u8; 3]>,
    edit: &IpcValue,
) -> Result<Option<Vec<Keep<'a>>>, String> {
    let mut chars: HashMap<u64, Vec<i64>> =
        matches.iter().map(|o| (o.handle, Vec::new())).collect();
    let total = fpdf!(i64 session, "FPDFText_CountChars", ptr(text_page))?;
    for i in 0..total {
        let value = fpdf!(session, "FPDFText_GetTextObject", ptr(text_page), i)?;
        if let Some(id) = value.get("ref").and_then(|v| v.as_u64())
            && let Some(list) = chars.get_mut(&id)
        {
            list.push(i);
        }
    }
    let mut units = Vec::new();
    let mut counts = Vec::new();
    let mut geometry = Vec::new();
    let sorted = ordered(matches);
    for obj in &sorted {
        let indices = chars.get(&obj.handle).map(Vec::as_slice).unwrap_or(&[]);
        let count = obj.text.chars().count();
        let trimmed = obj
            .text
            .trim_end_matches(jscompat::is_js_space)
            .chars()
            .count();
        let geo = if !indices.is_empty() && (indices.len() == count || indices.len() == trimmed) {
            session.with_buffer(32, |s, b| -> Result<Option<(f64, f64, f64)>, PdfiumError> {
                let mut advance = 0.0;
                for &i in indices {
                    if !fpdf!(bool s, "FPDFText_GetLooseCharBox", ptr(text_page), i, ptr(b))? {
                        return Ok(None);
                    }
                    let bytes = s.read(b, 0, 16)?;
                    advance += f32_le(&bytes, 8)? - f32_le(&bytes, 0)?;
                }
                if !advance.is_finite()
                    || !fpdf!(
                        bool s,
                        "FPDFText_GetCharOrigin",
                        ptr(text_page),
                        indices[0],
                        ptr_at(b, 16),
                        ptr_at(b, 24)
                    )?
                {
                    return Ok(None);
                }
                let bytes = s.read(b, 16, 16)?;
                Ok(Some((f64_le(&bytes, 0)?, f64_le(&bytes, 8)?, advance)))
            })?
        } else {
            None
        };
        geometry.push(geo);
        let f = fold(&obj.text, false);
        counts.push(f.units.len());
        units.extend(f.units);
    }
    let target = fold(replacement, false);
    let max = target.units.len().min(units.len());
    let mut prefix = 0;
    while prefix < max && target.units[prefix] == units[prefix] {
        prefix += 1;
    }
    let ws = whitespace_clamp(
        text(field(edit, "oldText")).unwrap_or(""),
        text(field(edit, "newText")).unwrap_or(""),
    );
    let old = fold(text(field(edit, "oldText")).unwrap_or(""), false);
    let offset = ws.and_then(|_| {
        if units.len() == old.units.len() {
            Some(0)
        } else {
            index_of(&units, &old.units)
        }
    });
    if let (Some((Some(head), _)), Some(off)) = (ws, offset) {
        prefix = prefix.min((off as isize + head).max(0) as usize);
    }
    let mut suffix = 0;
    while suffix < max - prefix
        && target.units[target.units.len() - 1 - suffix] == units[units.len() - 1 - suffix]
    {
        suffix += 1;
    }
    if let (Some((_, Some(tail))), Some(off)) = (ws, offset) {
        suffix = suffix.min(
            (units.len() as isize - off as isize - old.units.len() as isize + tail).max(0) as usize,
        );
    }
    let shift = units.len() as isize - target.units.len() as isize;
    let mut result = Vec::new();
    let mut a = 0usize;
    let mut prev_end = 0usize;
    let text_units: Vec<u16> = replacement.encode_utf16().collect();
    for (i, obj) in sorted.into_iter().enumerate() {
        let b = a + counts[i];
        let in_prefix = b <= prefix;
        let in_suffix = a >= units.len() - suffix;
        if let Some((x, y, advance)) = geometry[i].filter(|_| b > a && (in_prefix || in_suffix)) {
            let first = if in_prefix {
                a as isize
            } else {
                a as isize - shift
            };
            let last = if in_prefix {
                b as isize
            } else {
                b as isize - shift
            };
            if first >= 0 && last > first && (last as usize) <= target.end.len() {
                let start = target.start[first as usize];
                let end = target.end[last as usize - 1];
                if start >= prev_end
                    && end > start
                    && !text_units[start..end].contains(&(b'\n' as u16))
                {
                    let mut chosen = color;
                    let mut eligible = true;
                    if color.is_none()
                        && let Some(styles) = styles
                    {
                        chosen = styles
                            .get(start)
                            .and_then(|v| v.as_ref())
                            .and_then(|s| s.color);
                        for k in start..end {
                            let s = styles.get(k).and_then(|v| v.as_ref());
                            if s.is_some_and(RunStyle::beyond_color)
                                || s.and_then(|s| s.color) != chosen
                            {
                                eligible = false;
                                break;
                            }
                        }
                    }
                    if eligible {
                        result.push(Keep {
                            src: obj,
                            start,
                            end,
                            advance,
                            x,
                            y,
                            color: chosen,
                        });
                        prev_end = end;
                    }
                }
            }
        }
        a = b;
    }
    Ok((!result.is_empty()).then_some(result))
}
