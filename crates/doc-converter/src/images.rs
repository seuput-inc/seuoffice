//! PICF records referenced by picture character properties.
use crate::{Result, format::Formats, i16_at, sprms, u16_at, u32_at};
use std::fmt::Write;

/// Picture characters in field instructions are metadata, not visible images.
pub fn positions(raw: &[u16]) -> std::collections::BTreeSet<usize> {
    let mut fields = vec![];
    let mut instructions = 0usize;
    let mut positions = std::collections::BTreeSet::new();
    for (cp, unit) in raw.iter().enumerate() {
        match unit {
            19 => {
                fields.push(true);
                instructions += 1;
            }
            20 => {
                if let Some(field) = fields.last_mut()
                    && std::mem::take(field)
                {
                    instructions -= 1;
                }
            }
            21 => {
                if fields.pop() == Some(true) {
                    instructions -= 1;
                }
            }
            1 if instructions == 0 => {
                positions.insert(cp);
            }
            _ => (),
        }
    }
    positions
}

pub struct Picture {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub cx: i64,
    pub cy: i64,
    pub crop: [i64; 4],
}
fn png(b: &[u8]) -> Option<&[u8]> {
    let start = b.windows(8).position(|v| v == b"\x89PNG\r\n\x1a\n")?;
    let mut pos = start + 8;
    while let Some(chunk) = b.get(pos..).filter(|v| v.len() >= 12) {
        let len = u32::from_be_bytes(chunk[..4].try_into().ok()?) as usize;
        pos = pos.checked_add(12)?.checked_add(len)?;
        if &chunk[4..8] == b"IEND" {
            return b.get(start..pos);
        }
    }
    None
}
fn jpeg(b: &[u8]) -> Option<&[u8]> {
    let start = b.windows(3).position(|v| v == [255, 216, 255])?;
    let end = b[start..].windows(2).position(|v| v == [255, 217])?;
    b.get(start..start + end + 2)
}
pub fn inline(fmt: &Formats, cp: usize, warnings: &mut Vec<String>) -> Result<Option<Picture>> {
    if fmt.doc.data.is_empty() {
        warnings.push("the document has pictures but no Data stream; images are omitted".into());
        return Ok(None);
    }
    let Some(r) = fmt.chars.iter().find(|r| r.start <= cp && cp < r.end) else {
        return Ok(None);
    };
    let mut loc = None;
    let mut special = false;
    for (op, b) in sprms(r.grp)? {
        match op {
            0x855 => special = b[0] != 0,
            0x6a03 => loc = u32_at(b, 0),
            _ => (),
        }
    }
    let Some(loc) = loc.filter(|_| special && !fmt.doc.data.is_empty()) else {
        return Ok(None);
    };
    let b = fmt.doc.data.get(loc as usize..).ok_or("bad_picture")?;
    let size = u32_at(b, 0).ok_or("bad_picture")? as usize;
    let head = u16_at(b, 4).ok_or("bad_picture")? as usize;
    if head < 36 || head > size {
        return Err("bad_picture");
    }
    let b = b.get(..size).ok_or("bad_picture")?;
    let (bytes, ext) = if let Some(p) = b[head..]
        .windows(8)
        .enumerate()
        .filter(|(_, w)| {
            w[0] & 15 == 0 && matches!(u16_at(w, 2), Some(0xf01a..=0xf01f | 0xf029 | 0xf02a))
        })
        .find_map(|(i, _)| crate::drawings::blip(&b[head + i..], warnings))
    {
        p
    } else if let Some(p) = png(b) {
        (p.to_vec(), "png")
    } else if let Some(j) = jpeg(b) {
        (j.to_vec(), "jpeg")
    } else {
        if b.windows(3).any(|w| w == [255, 216, 255]) {
            warnings.push("a JPEG picture is truncated (no EOI marker) and was omitted".into());
        } else if b.windows(8).any(|w| w == b"\x89PNG\r\n\x1a\n") {
            warnings
                .push("a PNG picture is truncated (no complete IEND chunk) and was omitted".into());
        } else if warnings.is_empty() {
            warnings.push("an embedded picture uses an unsupported format and was omitted".into());
        }
        return Ok(None);
    };
    let signed = |i| i64::from(i16_at(b, i).unwrap_or_default());
    let mut crop = [0; 4];
    for (i, c) in crop.iter_mut().enumerate() {
        let goal = signed(28 + i % 2 * 2);
        let delta = signed(36 + i * 2);
        if delta > 0 && delta < goal {
            *c = (delta * 100000 + goal / 2) / goal;
        }
    }
    if crop[0] + crop[2] >= 100000 || crop[1] + crop[3] >= 100000 {
        crop = [0; 4]
    }
    let dim = |i: usize| {
        let goal = signed(28 + i * 2);
        let ext = signed(8 + i * 2);
        let scale = i64::from(u16_at(b, 32 + i * 2).unwrap());
        let scaled = (goal * scale * (100000 - crop[i] - crop[i + 2]) + 50000000) / 100000000;
        635 * if scaled > 0 {
            scaled
        } else if ext > 0 {
            ext
        } else if goal > 0 {
            goal
        } else {
            11
        }
    };
    Ok(Some(Picture {
        bytes,
        ext,
        cx: dim(0),
        cy: dim(1),
        crop: crate::drawings::inline_crop(&b[head..]).unwrap_or(crop),
    }))
}
impl Picture {
    pub fn xml(&self, id: usize, rid: usize) -> String {
        let (cx, cy) = (self.cx, self.cy);
        let mut crop = String::new();
        for (key, n) in ["l", "t", "r", "b"].iter().zip(self.crop) {
            if n != 0 {
                write!(crop, r#" {key}="{n}""#).unwrap();
            }
        }
        if !crop.is_empty() {
            crop = format!("<a:srcRect{crop}/>");
        }
        format!(
            concat!(
                r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/>"#,
                r#"<wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
                r#"<pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId{rid}"/>{crop}"#,
                r#"<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>"#,
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
            ),
            cx = cx,
            cy = cy,
            id = id,
            rid = rid,
            crop = crop
        )
    }
}
