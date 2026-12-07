//! Request-scoped PDFium primitives for writeback reading and editing.
use super::super::super::super::pdfium_session::{
    PdfiumSession, f32_le, f64_le, fpdf, ptr, ptr_at, wire_number,
};
use super::analyze::{self, FormChar, TextObject};
use super::frame::PageFrame;
use super::layout::Rect;
use std::collections::HashMap;

fn rect_at(session: &mut PdfiumSession, name: &str, object: u64) -> Result<Option<Rect>, String> {
    Ok(session
        .call_rect_4ptr(name, object)?
        .map(|[x0, y0, x1, y1]| Rect { x0, y0, x1, y1 }))
}
pub(super) fn frame(session: &mut PdfiumSession, page: u64) -> Result<PageFrame, String> {
    let width = fpdf!(f64 session, "FPDF_GetPageWidthF", ptr(page))?;
    let height = fpdf!(f64 session, "FPDF_GetPageHeightF", ptr(page))?;
    let rotation = fpdf!(i64 session, "FPDFPage_GetRotation", ptr(page))?;
    let origin = match rect_at(session, "FPDFPage_GetCropBox", page)? {
        Some(origin) => Some(origin),
        None => rect_at(session, "FPDFPage_GetMediaBox", page)?,
    };
    Ok(PageFrame::new(
        width,
        height,
        i32::try_from(rotation).map_err(|_| "invalid page rotation")?,
        origin,
    ))
}
fn fill_color(session: &mut PdfiumSession, object: u64) -> Result<Option<[u8; 3]>, String> {
    let Some(c) = session.obj_rgba("FPDFPageObj_GetFillColor", object)? else {
        return Ok(None);
    };
    Ok(Some([
        u8::try_from(c[0]).map_err(|_| "invalid PDF color")?,
        u8::try_from(c[1]).map_err(|_| "invalid PDF color")?,
        u8::try_from(c[2]).map_err(|_| "invalid PDF color")?,
    ]))
}
struct Accumulator {
    handle: u64,
    chars: String,
    sizes: Vec<f64>,
    origins: Vec<(f64, f64)>,
    turned: usize,
}
pub(super) struct PageObjects {
    pub text: Vec<TextObject>,
    pub form_chars: Vec<FormChar>,
    pub shapes: Vec<Rect>,
}

pub(super) fn read_page(
    session: &mut PdfiumSession,
    page: u64,
    frame: PageFrame,
) -> Result<PageObjects, String> {
    let count = fpdf!(i64 session, "FPDFPage_CountObjects", ptr(page))?;
    let mut objects = HashMap::new();
    let mut shapes = Vec::new();
    for index in 0..count {
        let Some(object) = fpdf!(handle session, "FPDFPage_GetObject", ptr(page), index)? else {
            continue;
        };
        let kind = fpdf!(i64 session, "FPDFPageObj_GetType", ptr(object))?;
        if kind == 1 {
            objects.insert(
                object,
                usize::try_from(index).map_err(|_| "invalid object index")?,
            );
        } else if let Some(bounds) = rect_at(session, "FPDFPageObj_GetBounds", object)? {
            shapes.push(frame.rect_to_display(bounds));
        }
    }
    let Some(text_page) = fpdf!(handle session, "FPDFText_LoadPage", ptr(page))? else {
        return Ok(PageObjects {
            text: Vec::new(),
            form_chars: Vec::new(),
            shapes,
        });
    };
    let result = (|| {
        let count = fpdf!(i64 session, "FPDFText_CountChars", ptr(text_page))?;
        let mut accumulators: HashMap<usize, Accumulator> = HashMap::new();
        let mut form_chars = Vec::new();
        session.with_buffer_str(40, |session, scratch| {
            for index in 0..count {
                let Some(object) =
                    fpdf!(handle session, "FPDFText_GetTextObject", ptr(text_page), index)?
                else {
                    continue;
                };
                let cp = fpdf!(i64 session, "FPDFText_GetUnicode", ptr(text_page), index)?;
                let ink = cp > 0x20 || cp == 2;
                fpdf!(
                    session,
                    "FPDFText_GetCharOrigin",
                    ptr(text_page),
                    index,
                    ptr_at(scratch, 0),
                    ptr_at(scratch, 8)
                )?;
                let bytes = session.read(scratch, 0, 16)?;
                let origin = frame.to_display(f64_le(&bytes, 0)?, f64_le(&bytes, 8)?);
                let size = if ink {
                    let nominal =
                        fpdf!(f64 session, "FPDFText_GetFontSize", ptr(text_page), index)?;
                    let has_matrix = fpdf!(
                        bool session,
                        "FPDFText_GetMatrix",
                        ptr(text_page),
                        index,
                        ptr_at(scratch, 16)
                    )?;
                    let scale = if has_matrix {
                        let matrix = session.read(scratch, 16, 24)?;
                        f32_le(&matrix, 8)?.hypot(f32_le(&matrix, 12)?)
                    } else {
                        1.0
                    };
                    nominal * if scale > 0.0 { scale } else { 1.0 }
                } else {
                    0.0
                };
                let Some(object_index) = objects.get(&object).copied() else {
                    if ink {
                        form_chars.push(FormChar { at: origin, size });
                    }
                    continue;
                };
                let acc = accumulators
                    .entry(object_index)
                    .or_insert_with(|| Accumulator {
                        handle: object,
                        chars: String::new(),
                        sizes: Vec::new(),
                        origins: Vec::new(),
                        turned: 0,
                    });
                let ch = if cp == 2 {
                    '-'
                } else {
                    char::from_u32(u32::try_from(cp).map_err(|_| "invalid PDF character")?)
                        .ok_or("invalid PDF character")?
                };
                acc.chars.push(ch);
                if ink {
                    acc.sizes.push(size);
                    acc.origins.push(origin);
                    let angle = fpdf!(f64 session, "FPDFText_GetCharAngle", ptr(text_page), index)?
                        + frame.angle_delta();
                    let angle = angle
                        - 2.0
                            * std::f64::consts::PI
                            * jscompat::math_round(angle / (2.0 * std::f64::consts::PI));
                    if angle.abs() > 0.15 {
                        acc.turned += 1;
                    }
                }
            }
            Ok(())
        })?;
        let mut text = Vec::new();
        for (index, acc) in accumulators {
            if acc.origins.is_empty() {
                continue;
            }
            let Some(bounds) = rect_at(session, "FPDFPageObj_GetBounds", acc.handle)? else {
                continue;
            };
            let size = match analyze::median(&acc.sizes) {
                x if x != 0.0 => x,
                _ => 1.0,
            };
            let first = acc.origins[0];
            let last = acc.origins[acc.origins.len() - 1];
            let dx = (last.0 - first.0).abs();
            let dy = (last.1 - first.1).abs();
            let mode = fpdf!(i64 session, "FPDFTextObj_GetTextRenderMode", ptr(acc.handle))?;
            text.push(TextObject {
                index,
                bounds: frame.rect_to_display(bounds),
                text: acc.chars,
                size,
                baselines: acc.origins.iter().map(|p| p.1).collect(),
                color: fill_color(session, acc.handle)?.unwrap_or([0, 0, 0]),
                invisible: matches!(mode, 3 | 7),
                vertical: acc.turned * 2 > acc.origins.len() || (dy > dx && dy > size * 0.5),
            });
        }
        text.sort_by_key(|item| item.index);
        Ok(PageObjects {
            text,
            form_chars,
            shapes,
        })
    })();
    let closed = fpdf!(session, "FPDFText_ClosePage", ptr(text_page));
    match result {
        Err(e) => Err(e),
        Ok(result) => {
            closed?;
            Ok(result)
        }
    }
}

pub(super) fn page_count(session: &mut PdfiumSession) -> Result<usize, String> {
    let document = session.document();
    let count = fpdf!(i64 session, "FPDF_GetPageCount", ptr(document))?;
    usize::try_from(count).map_err(|_| "invalid PDF page count".into())
}
pub(super) fn encrypted(session: &mut PdfiumSession) -> Result<bool, String> {
    let document = session.document();
    Ok(fpdf!(i64 session, "FPDF_GetSecurityHandlerRevision", ptr(document))? != -1)
}
pub(super) fn load_page(session: &mut PdfiumSession, page: usize) -> Result<u64, String> {
    let document = session.document();
    let index = page.checked_sub(1).ok_or("invalid PDF page number")?;
    fpdf!(handle session, "FPDF_LoadPage", ptr(document), index)?
        .ok_or_else(|| format!("could not load page {page}"))
}
pub(super) fn close_page(session: &mut PdfiumSession, page: u64) -> Result<(), String> {
    fpdf!(session, "FPDF_ClosePage", ptr(page))?;
    Ok(())
}
pub(super) struct DrawLine {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub color: [u8; 3],
    pub bold: bool,
    pub face: usize,
}
#[derive(Default)]
pub(super) struct PageOps {
    pub remove: std::collections::BTreeSet<usize>,
    pub paints: Vec<(Rect, [u8; 3])>,
    pub lines: Vec<DrawLine>,
}

pub(super) fn load_font(session: &mut PdfiumSession, bytes: &[u8]) -> Result<u64, String> {
    let document = session.document();
    session.with_buffer_str(bytes.len(), |session, buffer| {
        session.write(buffer, 0, bytes)?;
        fpdf!(
            handle session,
            "FPDFText_LoadFont",
            ptr(document),
            ptr(buffer),
            bytes.len(),
            2,
            1
        )?
        .ok_or_else(|| "PDFium could not load the embedded font".into())
    })
}

pub(super) fn write_page(
    session: &mut PdfiumSession,
    page_number: usize,
    ops: &PageOps,
    fonts: &[u64],
) -> Result<(), String> {
    let page = load_page(session, page_number)?;
    let result = (|| {
        let frame = frame(session, page)?;
        let count = fpdf!(i64 session, "FPDFPage_CountObjects", ptr(page))?;
        let mut objects = Vec::new();
        for index in 0..count {
            objects.push(fpdf!(handle session, "FPDFPage_GetObject", ptr(page), index)?);
        }
        for index in &ops.remove {
            let Some(Some(object)) = objects.get(*index) else {
                continue;
            };
            if fpdf!(bool session, "FPDFPage_RemoveObject", ptr(page), ptr(*object))? {
                fpdf!(session, "FPDFPageObj_Destroy", ptr(*object))?;
            }
        }
        for (rect, color) in &ops.paints {
            let rect = frame.rect_to_user(*rect);
            let Some(path) = fpdf!(
                handle session,
                "FPDFPageObj_CreateNewRect",
                wire_number(rect.x0),
                wire_number(rect.y0),
                wire_number(rect.x1 - rect.x0),
                wire_number(rect.y1 - rect.y0)
            )?
            else {
                continue;
            };
            fpdf!(
                session,
                "FPDFPageObj_SetFillColor",
                ptr(path),
                color[0],
                color[1],
                color[2],
                255
            )?;
            fpdf!(session, "FPDFPath_SetDrawMode", ptr(path), 1, 0)?;
            fpdf!(session, "FPDFPage_InsertObject", ptr(page), ptr(path))?;
        }
        let document = session.document();
        let axes = frame.text_axes();
        session.with_buffer_str(24, |session, matrix| {
            for line in &ops.lines {
                let font = *fonts.get(line.face).ok_or("translated line has no font")?;
                let object = fpdf!(
                    handle session,
                    "FPDFPageObj_CreateTextObj",
                    ptr(document),
                    ptr(font),
                    wire_number(line.size)
                )?
                .ok_or("PDFium could not create a text object")?;
                let set = session.set_text(object, &line.text);
                if !matches!(&set, Ok(true)) {
                    let _ = fpdf!(session, "FPDFPageObj_Destroy", ptr(object));
                    return match set {
                        Err(error) => Err(error.into()),
                        _ => Err("PDFium could not set the translated text".into()),
                    };
                }
                let (x, y) = frame.to_user(line.x, line.y);
                session.set_obj_matrix_in(
                    object,
                    [axes[0], axes[1], axes[2], axes[3], x, y],
                    matrix,
                )?;
                fpdf!(
                    session,
                    "FPDFPageObj_SetFillColor",
                    ptr(object),
                    line.color[0],
                    line.color[1],
                    line.color[2],
                    255
                )?;
                if line.bold {
                    fpdf!(session, "FPDFTextObj_SetTextRenderMode", ptr(object), 2)?;
                    fpdf!(
                        session,
                        "FPDFPageObj_SetStrokeColor",
                        ptr(object),
                        line.color[0],
                        line.color[1],
                        line.color[2],
                        255
                    )?;
                    fpdf!(
                        session,
                        "FPDFPageObj_SetStrokeWidth",
                        ptr(object),
                        wire_number(line.size * 0.03)
                    )?;
                }
                fpdf!(session, "FPDFPage_InsertObject", ptr(page), ptr(object))?;
            }
            Ok(())
        })?;
        if !fpdf!(bool session, "FPDFPage_GenerateContent", ptr(page))? {
            return Err(format!("could not rewrite page {page_number}"));
        }
        Ok(())
    })();
    let closed = close_page(session, page);
    match result {
        Err(error) => Err(error),
        Ok(()) => closed,
    }
}
pub(super) fn save(session: &mut PdfiumSession) -> Result<Vec<u8>, String> {
    Ok(session.save_as_copy()?)
}

fn shown_size(
    session: &mut PdfiumSession,
    document: u64,
    index: usize,
) -> Result<(f64, f64), String> {
    let page = fpdf!(handle session, "FPDF_LoadPage", ptr(document), index)?
        .ok_or_else(|| format!("could not load page {}", index + 1))?;
    let result = frame(session, page).map(|frame| (frame.width, frame.height));
    let closed = close_page(session, page);
    match result {
        Err(error) => Err(error),
        Ok(size) => {
            closed?;
            Ok(size)
        }
    }
}
fn place_xobject(
    session: &mut PdfiumSession,
    dest: u64,
    sheet: u64,
    source: u64,
    index: usize,
    dx: f64,
    dy: f64,
) -> Result<(), String> {
    let object = fpdf!(handle session, "FPDF_NewXObjectFromPage", ptr(dest), ptr(source), index)?
        .ok_or_else(|| format!("could not take page {}", index + 1))?;
    let result = (|| {
        let form = fpdf!(handle session, "FPDF_NewFormObjectFromXObject", ptr(object))?
            .ok_or_else(|| format!("could not place page {}", index + 1))?;
        fpdf!(
            session,
            "FPDFPageObj_Transform",
            ptr(form),
            1,
            0,
            0,
            1,
            wire_number(dx),
            wire_number(dy)
        )?;
        fpdf!(session, "FPDFPage_InsertObject", ptr(sheet), ptr(form))?;
        Ok(())
    })();
    let closed = fpdf!(session, "FPDF_CloseXObject", ptr(object));
    match result {
        Err(error) => Err(error),
        Ok(()) => {
            closed?;
            Ok(())
        }
    }
}
pub(super) fn bilingual(session: &mut PdfiumSession, original: &[u8]) -> Result<Vec<u8>, String> {
    let translated = session.document();
    session.with_buffer_str(original.len(), |session, buffer| {
        session.write(buffer, 0, original)?;
        let source = fpdf!(handle session, "FPDF_LoadMemDocument", ptr(buffer), original.len(), 0)?
            .ok_or("could not reopen original PDF")?;
        let result = (|| {
            let left = fpdf!(i64 session, "FPDF_GetPageCount", ptr(source))?;
            let right = fpdf!(i64 session, "FPDF_GetPageCount", ptr(translated))?;
            let count = usize::try_from(left.min(right)).map_err(|_| "invalid PDF page count")?;
            let output = fpdf!(handle session, "FPDF_CreateNewDocument")?
                .ok_or("PDFium could not create a document")?;
            let output_result = (|| -> Result<Vec<u8>, String> {
                for index in 0..count {
                    let left = shown_size(session, source, index)?;
                    let right = shown_size(session, translated, index)?;
                    let height = left.1.max(right.1);
                    let sheet = fpdf!(
                        handle session,
                        "FPDFPage_New",
                        ptr(output),
                        index,
                        wire_number(left.0 + right.0),
                        wire_number(height)
                    )?
                    .ok_or_else(|| format!("could not add sheet {}", index + 1))?;
                    let written = (|| {
                        place_xobject(session, output, sheet, source, index, 0.0, height - left.1)?;
                        place_xobject(
                            session,
                            output,
                            sheet,
                            translated,
                            index,
                            left.0,
                            height - right.1,
                        )?;
                        if !fpdf!(bool session, "FPDFPage_GenerateContent", ptr(sheet))? {
                            return Err(format!("could not write sheet {}", index + 1));
                        }
                        Ok(())
                    })();
                    let closed = close_page(session, sheet);
                    match written {
                        Err(error) => return Err(error),
                        Ok(()) => closed?,
                    }
                }
                Ok(session.save_doc_as_copy(output)?)
            })();
            let closed = fpdf!(session, "FPDF_CloseDocument", ptr(output));
            match output_result {
                Err(error) => Err(error),
                Ok(bytes) => {
                    closed?;
                    Ok(bytes)
                }
            }
        })();
        let closed = fpdf!(session, "FPDF_CloseDocument", ptr(source));
        match result {
            Err(error) => Err(error),
            Ok(bytes) => {
                closed?;
                Ok(bytes)
            }
        }
    })
}

pub(super) fn render_bitmap(
    session: &mut PdfiumSession,
    page: u64,
    frame: PageFrame,
    scale: f64,
) -> Result<Option<super::bitmap::PageBitmap>, String> {
    let width = jscompat::math_round(frame.width * scale).max(1.0);
    let height = jscompat::math_round(frame.height * scale).max(1.0);
    if !width.is_finite()
        || !height.is_finite()
        || width > f64::from(i32::MAX)
        || height > f64::from(i32::MAX)
    {
        return Err("invalid PDF bitmap dimensions".into());
    }
    let width = width as usize;
    let height = height as usize;
    let Some(bitmap) = fpdf!(handle session, "FPDFBitmap_Create", width, height, 0)? else {
        return Ok(None);
    };
    let result = (|| -> Result<Option<super::bitmap::PageBitmap>, String> {
        fpdf!(
            session,
            "FPDFBitmap_FillRect",
            ptr(bitmap),
            0,
            0,
            width,
            height,
            0xffff_ffffu32
        )?;
        fpdf!(
            session,
            "FPDF_RenderPageBitmap",
            ptr(bitmap),
            ptr(page),
            0,
            0,
            width,
            height,
            0,
            0
        )?;
        let stride = usize::try_from(fpdf!(i64 session, "FPDFBitmap_GetStride", ptr(bitmap))?)
            .map_err(|_| "invalid PDF bitmap stride")?;
        let format = fpdf!(i64 session, "FPDFBitmap_GetFormat", ptr(bitmap))?;
        let Some(buffer) = fpdf!(handle session, "FPDFBitmap_GetBuffer", ptr(bitmap))? else {
            return Ok(None);
        };
        let bpp = match format {
            3 | 4 => 4usize,
            2 => 3,
            1 => 1,
            _ => return Ok(None),
        };
        let input_len = stride.checked_mul(height).ok_or("PDF bitmap too large")?;
        let output_len = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or("PDF bitmap too large")?;
        if stride < width.checked_mul(bpp).ok_or("PDF bitmap too large")? {
            return Err("invalid PDF bitmap stride".into());
        }
        let input = session.read(buffer, 0, input_len)?;
        let mut rgba = vec![0; output_len];
        for y in 0..height {
            for x in 0..width {
                let src = y * stride + x * bpp;
                let dst = (y * width + x) * 4;
                if bpp == 1 {
                    rgba[dst] = input[src];
                    rgba[dst + 1] = input[src];
                    rgba[dst + 2] = input[src];
                } else {
                    rgba[dst] = input[src + 2];
                    rgba[dst + 1] = input[src + 1];
                    rgba[dst + 2] = input[src];
                }
                rgba[dst + 3] = 255;
            }
        }
        Ok(Some(super::bitmap::PageBitmap {
            rgba,
            width,
            height,
            scale,
            height_pt: frame.height,
        }))
    })();
    let closed = fpdf!(session, "FPDFBitmap_Destroy", ptr(bitmap));
    match result {
        Err(error) => Err(error),
        Ok(value) => {
            closed?;
            Ok(value)
        }
    }
}
