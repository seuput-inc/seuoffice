//! Character-level PDFium extraction. Pointers never leave the vendor session.
use super::fontname::{self, Weight};
use super::geometry::Rect;
use super::ir::PdfChar;
use super::script::script_of;
use crate::host::d2::pdf::pdfium_session::{
    PdfiumError, PdfiumSession, f32_le_at as f32_at, f64_le, fpdf, parse_f64 as number,
    parse_handle as pointer, ptr, ptr_at as reference, u32_le_at as u32_at,
};
use serde_json::json;
use std::collections::HashMap;

#[derive(Clone, Default)]
struct FontInfo {
    family: String,
    italic: bool,
    weight: Option<Weight>,
}
fn text_name(s: &mut PdfiumSession, method: &str, handle: u64) -> Result<String, PdfiumError> {
    let size = fpdf!(f64 s, method, ptr(handle), 0, 0)? as usize;
    if size <= 1 {
        return Ok(String::new());
    }
    s.with_buffer(size, |s, buf| {
        fpdf!(f64 s, method, ptr(handle), ptr(buf), size)?;
        Ok(String::from_utf8_lossy(&s.read(buf, 0, size - 1)?).into_owned())
    })
}
fn font_info(
    s: &mut PdfiumSession,
    text_page: u64,
    index: usize,
    object: Option<u64>,
) -> Result<Option<FontInfo>, PdfiumError> {
    s.with_buffer(4, |s, flags| {
        let size =
            fpdf!(f64 s, "FPDFText_GetFontInfo", ptr(text_page), index, 0, 0, ptr(flags))? as usize;
        if size == 0 {
            return Ok(None);
        }
        let ps = s.with_buffer(size, |s, buf| {
            fpdf!(f64 s, "FPDFText_GetFontInfo", ptr(text_page), index, ptr(buf), size, ptr(flags))?;
            Ok(String::from_utf8_lossy(&s.read(buf, 0, size.saturating_sub(1))?).into_owned())
        })?;
        let flag = u32_at(&s.read(flags, 0, 4)?, 0);
        let mut family = String::new();
        if let Some(obj) = object
            && let Some(font) = fpdf!(handle s, "FPDFTextObj_GetFont", ptr(obj))?
        {
            family = text_name(s, "FPDFFont_GetFamilyName", font)?;
        }
        if family.is_empty() {
            family = ps.clone();
        }
        Ok(Some(FontInfo {
            family: fontname::family(&family),
            italic: flag & 64 != 0
                || jscompat::js_regex!(r"italic|oblique", "i").test(&ps)
                || fontname::is_italic(&ps),
            weight: fontname::weight(&ps),
        }))
    })
}

pub(super) fn read_chars(
    s: &mut PdfiumSession,
    text_page: u64,
) -> Result<Vec<PdfChar>, PdfiumError> {
    let count = fpdf!(f64 s, "FPDFText_CountChars", ptr(text_page))?;
    if count <= 0.0 {
        return Ok(Vec::new());
    }
    s.with_buffer(104, |s, buf| {
        let mut fonts: HashMap<u64, Option<FontInfo>> = HashMap::new();
        let mut modes: HashMap<u64, f64> = HashMap::new();
        let mut serials: HashMap<u64, usize> = HashMap::new();
        let mut last_font = FontInfo::default();
        let mut chars = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            let req = |name, offs: &[usize]| {
                let mut args = vec![reference(text_page, 0), json!(i)];
                args.extend(offs.iter().map(|&o| reference(buf, o)));
                (name, args)
            };
            let requests = [
                req("FPDFText_GetUnicode", &[]),
                req("FPDFText_GetCharBox", &[0, 8, 16, 24]),
                req("FPDFText_GetLooseCharBox", &[64]),
                req("FPDFText_GetCharOrigin", &[32, 40]),
                req("FPDFText_GetTextObject", &[]),
                req("FPDFText_GetFillColor", &[48, 52, 56, 60]),
                req("FPDFText_GetMatrix", &[80]),
                req("FPDFText_GetFontWeight", &[]),
                req("FPDFText_GetCharAngle", &[]),
                req("FPDFText_GetFontSize", &[]),
                req("FPDFText_IsGenerated", &[]),
                req("FPDFText_IsHyphen", &[]),
            ];
            let values = s.batch(&requests)?;
            if values.len() != requests.len() {
                return Err(PdfiumError::from(
                    "PDFium glyph result count mismatch".to_owned(),
                ));
            }
            let code = number(&values[0])? as u32;
            if number(&values[1])? == 0.0 {
                continue;
            }
            let b = s.read(buf, 0, 32)?;
            let bounds = Rect::new(
                f64_le(&b, 0)?,
                f64_le(&b, 16)?,
                f64_le(&b, 8)?,
                f64_le(&b, 24)?,
            );
            let loose = if number(&values[2])? != 0.0 {
                let b = s.read(buf, 64, 16)?;
                Rect::new(f32_at(&b, 0), f32_at(&b, 12), f32_at(&b, 8), f32_at(&b, 4))
            } else {
                bounds
            };
            let (x, y) = if number(&values[3])? != 0.0 {
                let b = s.read(buf, 32, 16)?;
                (f64_le(&b, 0)?, f64_le(&b, 8)?)
            } else {
                (bounds.x0, bounds.y0)
            };
            let object = pointer(&values[4])?;
            let key = object.unwrap_or(0);
            let next = serials.len();
            let serial = *serials.entry(key).or_insert(next);
            if let std::collections::hash_map::Entry::Vacant(slot) = fonts.entry(key) {
                slot.insert(font_info(s, text_page, i, object)?);
            }
            if let Some(Some(info)) = fonts.get(&key) {
                last_font = info.clone();
            }
            let info = fonts
                .get(&key)
                .and_then(|v| v.as_ref())
                .unwrap_or(&last_font);
            let mode = match modes.get(&key) {
                Some(&m) => m,
                None => {
                    let v = match object {
                        Some(obj) => fpdf!(f64 s, "FPDFTextObj_GetTextRenderMode", ptr(obj))?,
                        None => -1.0,
                    };
                    modes.insert(key, v);
                    v
                }
            };
            let color = if number(&values[5])? != 0.0 {
                let b = s.read(buf, 48, 16)?;
                format!(
                    "{:02X}{:02X}{:02X}",
                    u32_at(&b, 0),
                    u32_at(&b, 4),
                    u32_at(&b, 8)
                )
            } else {
                "000000".into()
            };
            let (mut hs, mut vs) = (1.0, 1.0);
            if number(&values[6])? != 0.0 {
                let b = s.read(buf, 80, 24)?;
                let sx = f32_at(&b, 0).hypot(f32_at(&b, 4));
                let sy = f32_at(&b, 8).hypot(f32_at(&b, 12));
                if sx > 0.0 && sy > 0.0 {
                    hs = sx / sy;
                    vs = sy;
                }
            }
            let weight = number(&values[7])?;
            let weight = match info.weight {
                Some(Weight::Bold) => weight.max(700.0),
                Some(Weight::Regular) => 400.0,
                None if weight > 0.0 => weight,
                None => 400.0,
            };
            let angle = number(&values[8])?;
            let angle = angle
                - 2.0
                    * std::f64::consts::PI
                    * jscompat::math_round(angle / (2.0 * std::f64::consts::PI));
            let text = if code == 0 {
                String::new()
            } else {
                char::from_u32(code)
                    .ok_or_else(|| {
                        PdfiumError::from(format!("invalid PDFium Unicode code point {code}"))
                    })?
                    .to_string()
            };
            chars.push(PdfChar {
                code,
                text,
                bounds,
                loose_box: loose,
                origin_x: x,
                origin_y: y,
                angle,
                font_size: number(&values[9])? * vs,
                font_weight: weight,
                font_family: info.family.clone(),
                italic: info.italic,
                color,
                hscale: Some(hs),
                invisible: mode == 3.0 || mode == 7.0,
                is_generated: number(&values[10])? == 1.0,
                pdf_char_index: Some(i),
                text_object_id: Some(serial),
                is_hyphen: number(&values[11])? == 1.0,
                script: script_of(code),
                ..Default::default()
            });
        }
        Ok(chars)
    })
}
