//! Header inspection for PNG and JPEG media, shared with the slides rendering path.
use crate::wire::{Host, arg};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

/// Bound both the parity representation and the raw WASM request blob.
pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut data = bytes.get(2..)?;
    while let [255, marker, hi, lo, ..] = data {
        match *marker {
            0xff => data = data.get(1..)?,
            0xd8 | 0xd0..=0xd7 | 1 => data = data.get(2..)?,
            0xda | 0xd9 => return None,
            0xc0..=0xcf if !matches!(*marker, 0xc4 | 0xc8 | 0xcc) => {
                return Some((be16(data, 7)?.into(), be16(data, 5)?.into()));
            }
            _ => data = data.get(2 + usize::from(u16::from_be_bytes([*hi, *lo]))..)?,
        }
    }
    None
}

fn size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 {
        return None;
    }
    if b.starts_with(b"\x89PNG") && b.get(12..16)? == b"IHDR" {
        Some((be32(b, 16)?, be32(b, 20)?))
    } else if b.starts_with(b"\xff\xd8") {
        jpeg_size(b)
    } else {
        None
    }
}

pub fn from_bytes(name: &str, bytes: &[u8]) -> Value {
    if name == "imageDpiFromBytes" {
        return json!(read(bytes).map(|(x, y)| json!({"x":x,"y":y})));
    }
    let dims = if name == "jpegSize" {
        jpeg_size(bytes)
    } else {
        size(bytes)
    };
    dims.filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| json!({"w":w,"h":h}))
        .unwrap_or_default()
}

pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    if name == "imageDpiFromDataUrl" {
        let url = arg(args, 0).as_str().unwrap_or_default();
        return Some(Ok(json!(data_dpi(url).map(|(x, y)| json!({"x":x,"y":y})))));
    }
    if name == "imageCacheKey" {
        let head = arg(args, 0).as_str().unwrap_or_default();
        let len = arg(args, 1).as_u64().unwrap_or_default();
        let hash = head.encode_utf16().fold(0x811c9dc5u32, |h, c| {
            (h ^ u32::from(c)).wrapping_mul(0x01000193)
        });
        return Some(Ok(Value::String(format!("{len}:{hash:08x}"))));
    }
    if !matches!(
        name,
        "imageSizeFromBytes" | "imageDpiFromBytes" | "jpegSize"
    ) {
        return None;
    }
    let data = arg(args, 0).get("$bytes")?.as_str()?;
    if data.len() > MAX_IMAGE_BYTES {
        return Some(Err("image exceeds parity input limit".into()));
    }
    Some(
        STANDARD
            .decode(data)
            .map(|b| from_bytes(name, &b))
            .map_err(|e| e.to_string()),
    )
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn plausible(x: f64, y: f64) -> Option<(f64, f64)> {
    ((10.0..=10000.0).contains(&x) && (10.0..=10000.0).contains(&y)).then_some((x, y))
}

fn png(bytes: &[u8]) -> Option<(f64, f64)> {
    let mut at: usize = 8;
    while at.checked_add(12)? <= bytes.len() {
        let len = be32(bytes, at)? as usize;
        let kind = bytes.get(at + 4..at + 8)?;
        if kind == b"IDAT" || kind == b"IEND" {
            return None;
        }
        if kind == b"pHYs" && len >= 9 && at.checked_add(17)? <= bytes.len() {
            if *bytes.get(at + 16)? != 1 {
                return None;
            }
            return plausible(
                f64::from(be32(bytes, at + 8)?) * 0.0254,
                f64::from(be32(bytes, at + 12)?) * 0.0254,
            );
        }
        at = at.checked_add(12)?.checked_add(len)?;
    }
    None
}

fn exif(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.get(..6)? != b"Exif\0\0" {
        return None;
    }
    let tiff = bytes.get(6..)?;
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16at = |at: usize| -> Option<u16> {
        let value: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(value)
        } else {
            u16::from_be_bytes(value)
        })
    };
    let u32at = |at: usize| -> Option<u32> {
        let value: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(value)
        } else {
            u32::from_be_bytes(value)
        })
    };
    let ifd = u32at(4)? as usize;
    let count = usize::from(u16at(ifd)?);
    let mut x = None;
    let mut y = None;
    let mut unit = 2;
    for i in 0..count {
        let entry = ifd.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
        tiff.get(entry..entry.checked_add(12)?)?;
        let tag = u16at(entry)?;
        if tag == 0x011a || tag == 0x011b {
            let at = u32at(entry + 8)? as usize;
            let numerator = f64::from(u32at(at)?);
            let denominator = f64::from(u32at(at.checked_add(4)?)?);
            let value = (denominator != 0.0).then_some(numerator / denominator);
            if tag == 0x011a {
                x = value;
            } else {
                y = value;
            }
        } else if tag == 0x0128 {
            unit = u16at(entry + 8)?;
        }
    }
    let (x, y) = (x?, y?);
    match unit {
        2 => plausible(x, y),
        3 => plausible(x * 2.54, y * 2.54),
        _ => None,
    }
}

fn jpeg(bytes: &[u8]) -> Option<(f64, f64)> {
    let mut at: usize = 2;
    let mut fallback = None;
    while at.checked_add(4)? <= bytes.len() && *bytes.get(at)? == 0xff {
        let marker = *bytes.get(at + 1)?;
        if marker == 0xd8 || (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
            at += 2;
            continue;
        }
        let len = usize::from(be16(bytes, at + 2)?);
        if marker == 0xda || marker == 0xd9 {
            return fallback;
        }
        let end = at.checked_add(2)?.checked_add(len)?;
        if end <= bytes.len() {
            let body = bytes.get(at + 4..end)?;
            if marker == 0xe0 && len >= 16 && body.starts_with(b"JFIF\0") {
                let units = *body.get(7)?;
                let x = f64::from(be16(body, 8)?);
                let y = f64::from(be16(body, 10)?);
                if units == 1 {
                    return plausible(x, y);
                }
                if units == 2 {
                    return plausible(x * 2.54, y * 2.54);
                }
            }
            if marker == 0xe1 && fallback.is_none() {
                fallback = exif(body);
            }
        }
        at = end;
    }
    fallback
}

pub(super) fn read(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 16 {
        return None;
    }
    if bytes.starts_with(b"\x89PNG") {
        png(bytes)
    } else if bytes.starts_with(b"\xff\xd8") {
        jpeg(bytes)
    } else {
        None
    }
}

pub fn data_dpi(url: &str) -> Option<(f64, f64)> {
    let (header, data) = url.split_once(',')?;
    if !header
        .as_bytes()
        .windows(7)
        .any(|w| w.eq_ignore_ascii_case(b";base64"))
    {
        return None;
    }
    let bytes = data.as_bytes();
    let head = bytes.get(..bytes.len().min(96 * 1024))?;
    read(&STANDARD.decode(head).ok()?)
}
/// Bullet image width/height from a bounded PNG, GIF or JPEG header.
pub fn aspect(url: &str) -> f64 {
    fn dimensions(url: &str) -> Option<(u32, u32)> {
        let (mime, data) = url.split_once(',')?;
        if !mime
            .get(mime.len().checked_sub(7)?..)?
            .eq_ignore_ascii_case(";base64")
        {
            return None;
        }
        let end = data.len().min(87382);
        let b = STANDARD
            .decode(data.as_bytes().get(..end - end % 4)?)
            .ok()?;
        if b.starts_with(&[0x89, 0x50]) {
            Some((be32(&b, 16)?, be32(&b, 20)?))
        } else if b.starts_with(b"GI") {
            Some((
                be16(&b, 6)?.swap_bytes().into(),
                be16(&b, 8)?.swap_bytes().into(),
            ))
        } else if b.starts_with(&[255, 216]) {
            jpeg_size(&b)
        } else {
            None
        }
    }
    dimensions(url)
        .filter(|&(w, h)| w != 0 && h != 0)
        .map(|(w, h)| w as f64 / h as f64)
        .unwrap_or(1.)
}
