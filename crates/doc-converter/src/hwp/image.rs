use super::*;
use docx_engine::{
    generate::drawing_build::{
        DocPrId, InlinePictureXmlOptions, NEW_PICTURE_TOKEN_PREFIX, inline_picture_drawing_xml,
    },
    save::save::xml_number_usable::{usable_number, usable_picture_size},
};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

fn chunk(out: &mut Vec<u8>, tag: &[u8], bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    let mut crc = flate2::Crc::new();
    crc.update(tag);
    crc.update(bytes);
    out.extend(tag);
    out.extend(bytes);
    out.extend(crc.sum().to_be_bytes())
}

/// Read uncompressed Windows DIBs one row at a time. Validate the entire
/// pixel area before indexing any row, including on the 32-bit WASM target.
pub(super) fn bmp(b: &[u8]) -> Option<Vec<u8>> {
    if !b.starts_with(b"BM") || b.len() < 54 {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let offset = u32_at(10) as usize;
    let header = u32_at(14) as usize;
    let w = u32_at(18) as usize;
    let height = u32_at(22) as i32;
    let h = height.unsigned_abs() as usize;
    let bits = u16::from_le_bytes([b[28], b[29]]) as usize;
    if header < 40
        || w == 0
        || h == 0
        || w.checked_mul(h)? > 40_000_000
        || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32)
        || !(u32_at(30) == 0 || u32_at(30) == 3 && matches!(bits, 16 | 32))
    {
        return None;
    }
    let stride = (bits * w).div_ceil(32) * 4;
    let pixels = b.get(offset..)?.get(..stride * h)?;
    let alpha = bits == 32 && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    let mut palette = [[0u8; 3]; 256];
    if bits <= 8 {
        let used = u32_at(46) as usize;
        let count = if used == 0 {
            1 << bits
        } else {
            used.min(1 << bits)
        };
        let colors = b.get(header.checked_add(14)?..).unwrap_or_default();
        for (dest, src) in palette
            .iter_mut()
            .take(count)
            .zip(colors.chunks(4).filter(|c| c.len() >= 3))
        {
            *dest = [src[2], src[1], src[0]]
        }
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::new(6));
    let mut line = Vec::with_capacity(w.min(16384) * 4 + 1);
    for y in 0..h {
        let pos = if height < 0 { y } else { h - 1 - y } * stride;
        let row = &pixels[pos..pos + stride];
        line.clear();
        line.push(0);
        for x in 0..w {
            if bits >= 24 {
                let at = x * (bits / 8);
                line.extend([row[at + 2], row[at + 1], row[at]]);
                if alpha {
                    line.push(row[at + 3])
                }
            } else if bits == 16 {
                let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]);
                line.extend([
                    ((v >> 10) & 31) as u8 * 8,
                    ((v >> 5) & 31) as u8 * 8,
                    (v & 31) as u8 * 8,
                ])
            } else {
                let at = x * bits;
                let i = (row[at / 8] as usize >> (8 - bits - at % 8)) & ((1 << bits) - 1);
                line.extend(palette[i])
            }
            if line.len() >= 65536 {
                z.write_all(&line).ok()?;
                line.clear()
            }
        }
        z.write_all(&line).ok()?;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = (w as u32).to_be_bytes().to_vec();
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, if alpha { 6 } else { 2 }, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z.finish().ok()?);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

pub(super) struct Picture {
    image: V,
    size: (f64, f64),
}
fn intrinsic(b: &[u8]) -> Option<(f64, f64)> {
    let pair = |i| b.get(i..)?.get(..2)?.try_into().ok();
    if b.starts_with(b"\x89PNG") && b.len() >= 24 {
        return Some((
            u32::from_be_bytes(b[16..20].try_into().ok()?) as f64,
            u32::from_be_bytes(b[20..24].try_into().ok()?) as f64,
        ));
    }
    if b.starts_with(b"GIF") {
        return Some((
            u16::from_le_bytes(pair(6)?) as f64,
            u16::from_le_bytes(pair(8)?) as f64,
        ));
    }
    if b.starts_with(b"\xff\xd8\xff") {
        let mut i = 2;
        while i + 9 < b.len() && b[i] == 255 {
            if matches!(b[i+1],0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
                return Some((
                    u16::from_be_bytes(pair(i + 7)?) as f64,
                    u16::from_be_bytes(pair(i + 5)?) as f64,
                ));
            }
            i += 2 + u16::from_be_bytes(pair(i + 2)?) as usize;
        }
    }
    None
}
fn signed(n: i64) -> i64 {
    if n > 0x7fffffff { n - 0x100000000 } else { n }
}
fn dimension(n: &XNode, k: &str) -> i64 {
    let v = n.n(k);
    if usable_number(signed(v) as f64, 127.).is_some() {
        v
    } else {
        0
    }
}
impl Context<'_> {
    fn resolve(&mut self, id: &str) -> Option<Picture> {
        let b = *self.media.get(id)?;
        if b.is_empty() {
            return None;
        }
        let png;
        let b = if b.starts_with(b"BM") {
            png = bmp(b)?;
            png.as_slice()
        } else {
            b
        };
        let kind = if b.starts_with(b"\x89PNG") {
            "png"
        } else if b.starts_with(b"\xff\xd8\xff") {
            "jpeg"
        } else if b.starts_with(b"GIF") {
            "gif"
        } else {
            self.dropped(
                if b.starts_with(b"\xd7\xcd\xc6\x9a")
                    || b.starts_with(&[1, 0, 0, 0]) && b.get(40..44) == Some(b" EMF")
                {
                    "vector-images"
                } else {
                    "unknown-images"
                },
            );
            return None;
        };
        Some(Picture {
            size: intrinsic(b).unwrap_or((400., 300.)),
            image: json!({"mime":format!("image/{kind}"),"base64":jscompat::base64(b)}),
        })
    }
    pub(super) fn picture(&mut self, n: &XNode, group: bool) -> Result<Option<Drawing>, String> {
        let id = n
            .descendants("hc:img")
            .first()
            .map_or("", |img| img.a("binaryItemIDRef"));
        if !self.cache.contains_key(id) {
            let pic = self.resolve(id);
            self.cache.insert(id.into(), pic);
        }
        let Some(pic) = self.cache.get(id).and_then(Option::as_ref) else {
            self.dropped("images");
            return Ok(None);
        };
        self.budget = self
            .budget
            .checked_sub(pic.image["base64"].as_str().map_or(0, str::len) + 2048)
            .ok_or(LIMIT)?;
        let token = format!("{NEW_PICTURE_TOKEN_PREFIX}{}", self.pictures.len() + 1);
        self.pictures.insert(token.clone(), pic.image.clone());
        let size = n.find_child("hp:sz").unwrap_or_else(|| n.child("hp:curSz"));
        let px = |k: &str, d: f64| {
            let h = dimension(size, k);
            if h > 0 {
                math_round(h as f64 / 75.).max(1.)
            } else {
                d
            }
        };
        let (width_px, height_px) =
            usable_picture_size(px("width", pic.size.0), px("height", pic.size.1));
        let mut xml = inline_picture_drawing_xml(&InlinePictureXmlOptions {
            r_id: token.clone(),
            doc_pr_id: DocPrId::Text(token),
            width_px,
            height_px,
            alt_text: None,
            rot_deg: None,
            flip_h: None,
            flip_v: None,
        })?;
        let pos = n.child("hp:pos");
        let inline = pos.a("treatAsChar") == "1";
        if !pos.tag().is_empty() && !inline {
            xml = anchor(&xml, n, pos)
        }
        let height = dimension(n.child("hp:sz"), "height");
        let mut over = false;
        if !group && let Some(cell) = self.cell.as_mut() {
            over = inline && height > cell.height;
            if over || !inline {
                cell.over = cell.over.max(height + cell.margins)
            }
        }
        Ok(Some(Drawing {
            xml: format!("<w:r>{xml}</w:r>"),
            over,
            floating: !inline && !group,
            height,
        }))
    }
}

pub(super) struct Drawing {
    xml: String,
    pub over: bool,
    pub floating: bool,
    height: i64,
}
fn anchored(xml: &str, start: &str, wrap: &str) -> String {
    let mut s = xml
        .replace(
            r#"<wp:inline distT="0" distB="0" distL="0" distR="0">"#,
            start,
        )
        .replace("</wp:inline>", "</wp:anchor>");
    if let Some(i) = s.find("<wp:effectExtent ")
        && let Some(j) = s[i..].find("/>")
    {
        s.insert_str(i + j + 2, wrap)
    }
    s
}
impl Drawing {
    pub fn layout(
        self,
        f: &V,
        cell: Option<&table::CellLayout>,
        over: bool,
        textless: bool,
    ) -> String {
        let Some(cell) = cell else { return self.xml };
        if !over && !(textless && self.floating && self.height != 0) {
            return self.xml;
        }
        let diff = (val(&f["lineRawTwips"]) as f64 - tw(self.height) as f64) * 635.;
        let offset = round(match cell.align {
            "top" => 0.,
            "bottom" => diff,
            _ => diff / 2.,
        });
        let vertical = format!(
            r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>{offset}</wp:posOffset></wp:positionV>"#
        );
        if over {
            let align = match f["align"].as_str() {
                Some("right") => "right",
                Some("left") => "left",
                _ => "center",
            };
            let start = format!(
                r#"<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="251659264" behindDoc="1" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:align>{align}</wp:align></wp:positionH>{vertical}"#
            );
            return anchored(&self.xml, &start, "<wp:wrapNone/>");
        }
        let mut xml = self
            .xml
            .replace("<wp:wrapTopAndBottom/>", "<wp:wrapNone/>")
            .replace(r#"<wp:wrapSquare wrapText="bothSides"/>"#, "<wp:wrapNone/>");
        if let Some(a) = xml.find("<wp:positionV ")
            && let Some(b) = xml[a..].find("</wp:positionV>")
        {
            xml.replace_range(a..a + b + "</wp:positionV>".len(), &vertical)
        }
        xml
    }
}
fn anchor(xml: &str, n: &XNode, p: &XNode) -> String {
    let axis = |k: &str, tag: &str| {
        let align = p.a(&format!("{k}Align"));
        let value = if matches!(align, "CENTER" | "INSIDE" | "OUTSIDE")
            || matches!((k, align), ("horz", "RIGHT") | ("vert", "BOTTOM"))
        {
            format!("<wp:align>{}</wp:align>", align.to_lowercase())
        } else {
            format!(
                "<wp:posOffset>{}</wp:posOffset>",
                signed(dimension(p, &format!("{k}Offset"))) * 127
            )
        };
        let rel = match p.a(&format!("{k}RelTo")) {
            "PAPER" => "page",
            "PAGE" => "margin",
            _ if k == "horz" => "column",
            _ => "paragraph",
        };
        format!(r#"<wp:position{tag} relativeFrom="{rel}">{value}</wp:position{tag}>"#)
    };
    let mode = n.a("textWrap");
    let wrap = match mode {
        "" | "TOP_AND_BOTTOM" => "<wp:wrapTopAndBottom/>",
        "BEHIND_TEXT" | "IN_FRONT_OF_TEXT" => "<wp:wrapNone/>",
        _ => r#"<wp:wrapSquare wrapText="bothSides"/>"#,
    };
    let z = 251659264u32
        .checked_add(u32::try_from(n.n("zOrder")).unwrap_or(0))
        .unwrap_or(251659264);
    let dist = |k: &str| dimension(n.child("hp:outMargin"), k) * 127;
    let start = format!(
        r#"<wp:anchor distT="{}" distB="{}" distL="{}" distR="{}" simplePos="0" relativeHeight="{z}" behindDoc="{}" locked="0" layoutInCell="1" allowOverlap="{}"><wp:simplePos x="0" y="0"/>{}{}"#,
        dist("top"),
        dist("bottom"),
        dist("left"),
        dist("right"),
        u8::from(mode == "BEHIND_TEXT"),
        u8::from(p.a("allowOverlap") == "1"),
        axis("horz", "H"),
        axis("vert", "V")
    );
    anchored(xml, &start, wrap)
}
