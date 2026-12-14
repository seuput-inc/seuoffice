//! Bounded PDF bitmap conversion and lossless indexed PNG packing.
use super::art::{Crop, Mirror};
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::{collections::HashMap, io::Write};
const MAX_PIXELS: usize = 24_000_000;
fn length(w: usize, h: usize) -> Result<usize, String> {
    let n = w.saturating_mul(h);
    if n == 0 || n > MAX_PIXELS {
        return Err("Invalid PDF bitmap dimensions".into());
    }
    Ok(n * 4)
}
fn check(p: &[u8], w: usize, h: usize) -> Result<(), String> {
    let n = length(w, h)?;
    if p.len() != n {
        return Err(format!("rgba buffer is {} bytes, expected {n}", p.len()));
    }
    Ok(())
}
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    out.extend(crc.sum().to_be_bytes());
}
pub fn png(p: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    check(p, w, h)?;
    let mut grey = true;
    let mut opaque = true;
    let mut palette = Vec::new();
    let mut index = HashMap::new();
    for px in p.as_chunks::<4>().0 {
        let [r, g, b, a] = *px;
        opaque &= a == 255;
        grey &= r == g && g == b;
        if palette.len() <= 256 && !index.contains_key(px) {
            index.insert(*px, palette.len() as u8);
            palette.push(*px);
        }
        if !grey && !opaque && palette.len() > 256 {
            break;
        }
    }
    let indexed = palette.len() <= 16 || (palette.len() <= 256 && !(grey && opaque));
    let (depth, color) = if indexed {
        (
            match palette.len() {
                0..=2 => 1,
                3..=4 => 2,
                5..=16 => 4,
                _ => 8,
            },
            3,
        )
    } else {
        (8, if grey { 0 } else { 2 } + if opaque { 0 } else { 4 })
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = (w as u32).to_be_bytes().to_vec();
    header.extend((h as u32).to_be_bytes());
    header.extend([depth, color, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    if indexed {
        let mut plte = Vec::new();
        let mut alpha = Vec::new();
        for [r, g, b, a] in palette {
            plte.extend([r, g, b]);
            alpha.push(a)
        }
        chunk(&mut out, b"PLTE", &plte);
        while alpha.last() == Some(&255) {
            alpha.pop();
        }
        if !alpha.is_empty() {
            chunk(&mut out, b"tRNS", &alpha)
        }
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::new(6));
    let mut row = Vec::new();
    for bytes in p.chunks_exact(w * 4) {
        row.clear();
        row.push(0);
        let mut bits = 0;
        let mut packed = 0;
        for px in bytes.as_chunks::<4>().0 {
            let [r, g, b, a] = *px;
            if indexed {
                bits += depth;
                packed |= index.get(px).ok_or("Missing palette entry")? << (8 - bits);
                if bits == 8 {
                    row.push(packed);
                    bits = 0;
                    packed = 0
                }
            } else {
                row.push(r);
                if !grey {
                    row.extend([g, b])
                }
                if !opaque {
                    row.push(a)
                }
            }
        }
        if bits > 0 {
            row.push(packed)
        }
        z.write_all(&row).map_err(|e| e.to_string())?;
    }
    chunk(&mut out, b"IDAT", &z.finish().map_err(|e| e.to_string())?);
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
pub fn rgba(p: &[u8], w: usize, h: usize, stride: usize, format: u8) -> Option<Vec<u8>> {
    let n = length(w, h).ok()?;
    let step = match format {
        1 => 1,
        2 => 3,
        3 | 4 => 4,
        _ => return None,
    };
    if stride < w * step || p.len() < h.saturating_mul(stride) {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for row in p.chunks_exact(stride).take(h) {
        for pixel in row.chunks_exact(step).take(w) {
            out.extend(match *pixel {
                [g] => [g, g, g, 255],
                [b, g, r] => [r, g, b, 255],
                [b, g, r, a] => [r, g, b, if format == 4 { a } else { 255 }],
                _ => return None,
            });
        }
    }
    Some(out)
}
pub fn jpeg(p: &[u8]) -> u8 {
    let Some(mut data) = p.strip_prefix(&[255, 216]) else {
        return 0;
    };
    while let [255, marker, hi, lo, ..] = data {
        let n = u16::from_be_bytes([*hi, *lo]) as usize;
        let skip = match *marker {
            255 => 1,
            1 | 208..=216 => 2,
            217 | 218 => return 0,
            _ if n < 2 => return 0,
            196 | 200 | 204 => n + 2,
            192..=207 => return data.get(9).copied().unwrap_or_default(),
            _ => n + 2,
        };
        data = data.get(skip..).unwrap_or_default();
    }
    0
}
pub fn probe(p: &[u8], channel: u8) -> &'static str {
    let mut covered = 0;
    let mut off = false;
    for &[r, g, b, a] in p.as_chunks::<4>().0 {
        if a < 8 {
            continue;
        }
        covered += 1;
        off |= [r, g, b].iter().any(|v| v.abs_diff(channel) > 24);
    }
    if covered == 0 || covered * 20 < p.len() / 4 {
        "invisible"
    } else if off {
        "pattern"
    } else {
        "flat"
    }
}
pub fn white(p: &[u8]) -> bool {
    p.as_chunks::<4>()
        .0
        .iter()
        .step_by(4)
        .all(|&[r, g, b, _]| r.min(g).min(b) >= 242)
}
pub fn transparent(p: &[u8], step: usize) -> f64 {
    let pixels = p.as_chunks::<4>().0;
    if pixels.is_empty() {
        return 0.;
    }
    pixels
        .iter()
        .step_by(step.max(1))
        .filter(|[_, _, _, a]| *a < 250)
        .count() as f64
        / pixels.len().div_ceil(step.max(1)) as f64
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transform {
    Rotate(i32),
    Mirror(Mirror),
    Crop(Crop),
}
pub type Raster = (Vec<u8>, usize, usize);
pub fn transform(p: &[u8], w: usize, h: usize, op: Transform) -> Result<Option<Raster>, String> {
    check(p, w, h)?;
    let (left, top, right, bottom, turn, flip_x, flip_y) = match op {
        Transform::Rotate(n) => (0, 0, w, h, n.rem_euclid(4), false, false),
        Transform::Mirror(Mirror { x, y }) => (0, 0, w, h, 0, x, y),
        Transform::Crop(c) => {
            let (l, t, r, b) = c.window(w, h);
            (l, t, r, b, 0, false, false)
        }
    };
    if right <= left || bottom <= top {
        return Ok(None);
    }
    let (ow, oh) = if turn % 2 == 1 {
        (h, w)
    } else {
        (right - left, bottom - top)
    };
    let mut result = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = match turn {
                1 => (y, h - x - 1),
                2 => (w - x - 1, h - y - 1),
                3 => (w - y - 1, x),
                _ => (
                    if flip_x { w - x - 1 } else { x + left },
                    if flip_y { h - y - 1 } else { y + top },
                ),
            };
            let start = (sy * w + sx) * 4;
            result.extend(p.get(start..start + 4).ok_or("Invalid pixel index")?);
        }
    }
    Ok(Some((result, ow, oh)))
}

#[derive(serde::Deserialize)]
pub struct Image {
    crop: Option<Crop>,
    mirror: Mirror,
    alpha: u8,
    rotation: i32,
}
pub fn image(p: &[u8], mut w: usize, mut h: usize, opts: Image) -> Result<Option<Raster>, String> {
    check(p, w, h)?;
    let mut data = std::borrow::Cow::Borrowed(p);
    let mut ops = Vec::new();
    if opts.mirror.x || opts.mirror.y {
        ops.push(Transform::Mirror(opts.mirror))
    }
    if let Some(c) = opts.crop {
        ops.push(Transform::Crop(c))
    }
    if opts.rotation != 0 {
        ops.push(Transform::Rotate(opts.rotation))
    }
    for op in ops {
        let Some((result, width, height)) = transform(&data, w, h, op)? else {
            return Ok(None);
        };
        data = std::borrow::Cow::Owned(result);
        w = width;
        h = height;
    }
    if opts.alpha < 250 {
        for [_, _, _, a] in data.to_mut().as_chunks_mut::<4>().0 {
            *a = ((u16::from(*a) * u16::from(opts.alpha) + 127) >> 8) as u8;
        }
    }
    Ok(Some((png(&data, w, h)?, w, h)))
}
