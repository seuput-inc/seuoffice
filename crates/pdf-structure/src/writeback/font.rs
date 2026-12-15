//! TrueType advance widths and vertical metrics. Offsets are resolved
//! against bounded slices, including offsets nested inside cmap tables.
use super::*;

struct Bytes<'a>(&'a [u8]);
impl Bytes<'_> {
    fn sub(&self, at: usize) -> Option<Bytes<'_>> {
        self.0.get(at..).map(Bytes)
    }
    fn word<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..)?.first_chunk().copied()
    }
    fn short(&self, at: usize) -> Option<usize> {
        Some(u16::from_be_bytes(self.word(at)?) as usize)
    }
    fn long(&self, at: usize) -> Option<usize> {
        Some(u32::from_be_bytes(self.word(at)?) as usize)
    }
    fn table(&self, tag: [u8; 4]) -> Option<Bytes<'_>> {
        for i in 0..self.short(4)? {
            let rec = 12 + i * 16;
            if self.word(rec)? == tag {
                return self.sub(self.long(rec + 8)?);
            }
        }
        None
    }
    fn unicode(&self) -> Option<Bytes<'_>> {
        let mut best = None;
        for i in 0..self.short(2)? {
            let rec = 4 + i * 8;
            if !matches!(
                (self.short(rec)?, self.short(rec + 2)?),
                (0, _) | (3, 1 | 10)
            ) {
                continue;
            }
            if let Some(sub) = self.sub(self.long(rec + 4)?) {
                match sub.short(0) {
                    Some(12) => return Some(sub),
                    Some(4) if best.is_none() => best = Some(sub),
                    _ => {}
                }
            }
        }
        best
    }
    fn glyph(&self, cp: usize) -> Option<usize> {
        // Groups and segments are sorted by their final codepoint.
        let wide = self.short(0)? == 12;
        let n = if wide {
            self.long(12)?.min(self.0.len() / 12)
        } else {
            self.short(6)? / 2
        };
        let (mut low, mut high) = (0, n);
        while low < high {
            let mid = (low + high) / 2;
            let end = if wide {
                self.long(20 + 12 * mid)?
            } else {
                self.short(14 + 2 * mid)?
            };
            if end < cp { low = mid + 1 } else { high = mid }
        }
        if low >= n {
            return None;
        }
        if wide {
            let group = 16 + low * 12;
            return self
                .long(group + 8)?
                .checked_add(cp.checked_sub(self.long(group)?)?);
        }
        let start = 16 + n * 2 + low * 2;
        let diff = cp.checked_sub(self.short(start)?)?;
        let delta = self.short(start + n * 2)?;
        let range = start + n * 4;
        let offset = self.short(range)?;
        let glyph = if offset == 0 {
            cp
        } else {
            let id = self.short(range + offset + diff * 2)?;
            if id == 0 {
                return None;
            }
            id
        };
        Some((glyph + delta) & 0xffff)
    }
}
fn metrics(bytes: Bytes, chars: &str) -> Option<layout::Font> {
    let head = bytes.table(*b"head")?;
    let hhea = bytes.table(*b"hhea")?;
    let hmtx = bytes.table(*b"hmtx")?;
    let units = head.short(18).filter(|&n| n > 0).unwrap_or(1000) as f64;
    let last = hhea.short(34)?.saturating_sub(1);
    let os2 = bytes.table(*b"OS/2");
    let (vertical, at) = os2.as_ref().map_or((&hhea, 4), |s| (s, 68));
    let ascent = (f64::from(i16::from_be_bytes(vertical.word(at)?)) / units).clamp(0.6, 1.1);
    let descent = (-f64::from(i16::from_be_bytes(vertical.word(at + 2)?)) / units).clamp(0.1, 0.4);
    let cmap = bytes.table(*b"cmap");
    let sub = cmap.as_ref().and_then(Bytes::unicode);
    let widths = chars
        .chars()
        .chain([' '])
        .map(|c| {
            let gid = sub
                .as_ref()
                .and_then(|s| s.glyph(c as usize))
                .unwrap_or_default();
            (
                c,
                hmtx.short(gid.min(last) * 4).unwrap_or_default() as f64 / units,
            )
        })
        .collect();
    Some(layout::Font {
        ascent,
        descent,
        widths,
    })
}
pub(super) fn read(args: &Value) -> Result<Value, String> {
    let data = args["bytes"].as_str().ok_or("missing font bytes")?;
    let chars = args["text"].as_str().ok_or("missing font text")?;
    if data.len() > 48 << 20 || chars.len() > 1 << 20 {
        return Err("font data too large".into());
    }
    let raw = jscompat::buffer_from_base64(data);
    let metrics = metrics(Bytes(&raw), chars).ok_or("font lacks head/hhea/hmtx")?;
    encode(metrics)
}
