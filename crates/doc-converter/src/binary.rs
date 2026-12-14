use crate::Result;
use file_parse::{
    compound::{IndexReadError, read_index_with_stream_limit},
    compound_gate::{GateError, assert_compound_file},
};

pub fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..)?.first_chunk().copied()?))
}
pub fn i16_at(b: &[u8], i: usize) -> Option<i16> {
    u16_at(b, i).map(|x| x as i16)
}
pub fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..)?.first_chunk().copied()?))
}

#[derive(Default, Debug)]
pub struct Doc {
    pub word: Vec<u8>,
    pub table: Vec<u8>,
    pub data: Vec<u8>,
    pub raw: Vec<u16>,
    pub pieces: Vec<Piece>,
    pub flags: u16,
    pub ccp: [usize; 11],
    pub pairs: Vec<(usize, usize)>,
}
#[derive(Debug, Clone, Copy)]
pub struct Piece {
    pub start: usize,
    pub end: usize,
    pub fc: usize,
    pub width: usize,
}

impl Doc {
    pub fn pair(&self, index: usize) -> (usize, usize) {
        self.pairs.get(index).copied().unwrap_or_default()
    }
    pub fn part(&self, index: usize) -> Option<&[u8]> {
        let (fc, len) = self.pair(index);
        if len == 0 {
            return Some(&[]);
        }
        self.table.get(fc..)?.get(..len)
    }
    pub fn open(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 256 << 20 {
            return Err("limits_exceeded");
        }
        assert_compound_file(bytes).map_err(|e| match e {
            GateError::Compound(c) => c.code.as_str(),
            GateError::Range(_) => "corrupt",
        })?;
        let mut entries = read_index_with_stream_limit(bytes, 128 << 20).map_err(|e| match e {
            IndexReadError::StreamLimit { .. } => "limits_exceeded",
            _ => "corrupt",
        })?;
        let mut take = |name: &str| {
            entries
                .iter_mut()
                .find(|e| {
                    e.kind == Some(2)
                        && e.full_path
                            .strip_prefix("Root Entry/")
                            .unwrap_or_else(|| e.full_path.trim_start_matches('/'))
                            == name
                })
                .map(|e| e.content.take().unwrap_or_default())
        };
        let word = take("WordDocument").ok_or("missing_stream")?;
        let mut doc = Self {
            word,
            ..Self::default()
        };
        doc.fib()?;
        doc.table = take(if doc.flags & 512 != 0 {
            "1Table"
        } else {
            "0Table"
        })
        .ok_or("missing_stream")?;
        doc.data = take("Data").unwrap_or_default();
        for i in [1, 2, 3, 6, 11, 12, 13, 15, 31, 46, 47, 73, 74] {
            doc.part(i).ok_or("bad_fib")?;
        }
        doc.decode()?;
        Ok(doc)
    }
    fn fib(&mut self) -> Result<()> {
        let w = &self.word;
        if w.len() < 32 || u16_at(w, 0) != Some(0xa5ec) {
            return Err("bad_fib");
        }
        if !matches!(u16_at(w, 2), Some(0xc1..=0x112)) {
            return Err("unsupported_version");
        }
        self.flags = u16_at(w, 10).unwrap();
        if self.flags & 256 != 0 {
            return Err("encrypted");
        }
        let lw = 34 + usize::from(u16_at(w, 32).ok_or("bad_fib")?) * 2;
        let n = usize::from(u16_at(w, lw).ok_or("bad_fib")?);
        if n < 4 {
            return Err("bad_fib");
        }
        for (i, ccp) in self.ccp.iter_mut().enumerate().take(n).skip(3) {
            *ccp = u32_at(w, lw + 2 + i * 4).ok_or("bad_fib")? as usize;
        }
        let p = lw + 2 + 4 * n;
        let count = u16_at(w, p).ok_or("bad_fib")? as usize;
        if count < 34 || p + 2 + count * 8 > w.len() {
            return Err("bad_fib");
        }
        for pair in w[p + 2..].as_chunks::<8>().0.iter().take(count) {
            self.pairs.push((
                u32_at(pair, 0).unwrap() as usize,
                u32_at(pair, 4).unwrap() as usize,
            ));
        }
        if self.pair(33).1 == 0 {
            return Err("bad_fib");
        }
        Ok(())
    }
    fn decode(&mut self) -> Result<()> {
        let mut clx = self.part(33).ok_or("bad_clx")?;
        while clx.first() == Some(&1) {
            clx = clx
                .get(3 + u16_at(clx, 1).ok_or("bad_clx")? as usize..)
                .ok_or("bad_clx")?;
        }
        if clx.first() != Some(&2) {
            return Err("bad_clx");
        }
        let len = u32_at(clx, 1).ok_or("bad_clx")? as usize;
        let plc = clx[5..].get(..len).ok_or("bad_clx")?;
        if len % 12 != 4 {
            return Err("bad_clx");
        }
        let n = len / 12;
        if (n > 0 && u32_at(plc, 0) != Some(0))
            || (u32_at(plc, 4 * n).unwrap() as usize) < self.ccp[3]
            || (n == 0 && self.ccp[3] > 0)
        {
            return Err("bad_piece_table");
        }
        let mut raw = Vec::new();
        let mut pieces = Vec::new();
        for i in 0..n {
            let start = raw.len();
            let end = u32_at(plc, 4 * i + 4).unwrap() as usize;
            let code = u32_at(plc, 4 * n + 6 + 8 * i).unwrap();
            if end <= start || code >> 31 != 0 || code & 0x40000001 == 0x40000001 {
                return Err("bad_piece_table");
            }
            if end > 64 << 20 || i >= 1 << 20 {
                return Err("limits_exceeded");
            }
            let width = if code & 0x40000000 != 0 { 1 } else { 2 };
            let fc = (code as usize & 0x3fffffff) * width / 2;
            let buf = self
                .word
                .get(fc..fc + (end - start) * width)
                .ok_or("bad_piece_table")?;
            if width == 1 {
                raw.extend(buf.iter().map(|&b| cp1252(b)))
            } else {
                raw.extend(
                    buf.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| u16::from_le_bytes([p[0], p[1]])),
                )
            }
            pieces.push(Piece {
                start,
                end,
                fc,
                width,
            });
        }
        if let Some(s) = self.part(6).filter(|s| s.len() % 16 == 4) {
            for i in 1..s.len() / 16 {
                let cp = u32_at(s, i * 4).unwrap() as usize;
                if cp > 0 && cp <= self.ccp[3] && raw[cp - 1] == 12 {
                    raw[cp - 1] = 13;
                }
            }
        }
        self.raw = raw;
        self.pieces = pieces;
        Ok(())
    }
}

fn cp1252(b: u8) -> u16 {
    const HIGH: [u16; 32] = [
        0x20ac, 0xfffd, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160,
        0x2039, 0x152, 0xfffd, 0x17d, 0xfffd, 0xfffd, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022,
        0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0xfffd, 0x17e, 0x178,
    ];
    if (128..160).contains(&b) {
        HIGH[b as usize - 128]
    } else {
        b.into()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Run<'a> {
    pub start: usize,
    pub end: usize,
    pub istd: usize,
    pub grp: &'a [u8],
}
impl Doc {
    pub fn cp(&self, fc: usize) -> Result<usize> {
        if fc == u32::MAX as usize {
            return Ok(self.raw.len());
        }
        for p in &self.pieces {
            if fc >= p.fc && fc <= p.fc + (p.end - p.start) * p.width {
                let delta = fc - p.fc;
                if !delta.is_multiple_of(p.width) {
                    return Err("bad_fkp");
                }
                return Ok(p.start + delta / p.width);
            }
        }
        if self.pieces.first().is_some_and(|p| fc < p.fc) {
            return Ok(0);
        }
        if self
            .pieces
            .last()
            .is_some_and(|p| fc >= p.fc + (p.end - p.start) * p.width)
        {
            return Ok(self.raw.len());
        }
        Err("bad_fkp")
    }
    pub fn runs(&self, pap: bool) -> Result<Vec<Run<'_>>> {
        let plc = self.part(if pap { 13 } else { 12 }).ok_or("bad_fkp")?;
        let mut out = Vec::new();
        if plc.is_empty() {
            return Ok(out);
        }
        if plc.len() < 12 || plc.len() % 8 != 4 {
            return Err("bad_fkp");
        }
        let stride = if pap { 13 } else { 1 };
        for chunk in plc[(plc.len() / 8 + 1) * 4..].as_chunks::<4>().0.iter() {
            let offset = (u32_at(chunk, 0).unwrap() as usize & 0x3fffff) * 512;
            let page = self.word.get(offset..offset + 512).ok_or("bad_fkp")?;
            let n = page[511] as usize;
            let base = 4 * (n + 1);
            if base + stride * n > 511 {
                return Err("bad_fkp");
            }
            for i in 0..n {
                let a = u32_at(page, 4 * i).unwrap() as usize;
                let b = u32_at(page, 4 * i + 4).unwrap() as usize;
                if b < a {
                    return Err("bad_fkp");
                }
                let pos = page[base + stride * i] as usize * 2;
                let (mut istd, mut grp) = (0, &page[..0]);
                if pos != 0 {
                    if pos < base + stride * n || pos >= 511 {
                        return Err("bad_fkp");
                    }
                    let cb = page[pos] as usize;
                    let (start, len) = match (pap, cb) {
                        (false, _) => (pos + 1, cb),
                        (true, 0) => (pos + 2, 2 * page[pos + 1] as usize),
                        _ => (pos + 1, 2 * cb - 1),
                    };
                    grp = page[..511].get(start..start + len).ok_or("bad_fkp")?;
                    if pap {
                        istd = u16_at(grp, 0).ok_or("bad_fkp")? as usize;
                        grp = &grp[2..];
                    }
                }
                if b == a {
                    continue;
                }
                let start = self.cp(a)?;
                let end = self.cp(b)?;
                if end <= start {
                    continue;
                }
                if out.len() >= 1 << 20 {
                    return Err("limits_exceeded");
                }
                out.push(Run {
                    start,
                    end,
                    istd,
                    grp,
                });
            }
        }
        out.sort_by_key(|r| r.start);
        Ok(out)
    }
}

type Properties<'a> = Vec<(u16, &'a [u8])>;

pub fn sprms(b: &[u8]) -> Result<Properties<'_>> {
    let (ops, truncated) = property_prefix(b)?;
    if truncated.is_some() {
        Err("bad_sprm")
    } else {
        Ok(ops)
    }
}

/// Word can preserve the complete properties before a truncated operand.
pub fn property_prefix(mut b: &[u8]) -> Result<(Properties<'_>, Option<String>)> {
    let mut result = vec![];
    while !b.is_empty() {
        let op = u16_at(b, 0).ok_or("bad_sprm")?;
        b = &b[2..];
        let len = match op >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ if matches!(op, 0xd608 | 0xc615) => {
                let len = u16_at(b, 0)
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("bad_sprm")?;
                b = &b[2..];
                len as usize
            }
            _ => {
                let (&len, tail) = b.split_first().ok_or("bad_sprm")?;
                b = tail;
                len as usize
            }
        };
        let Some((operand, tail)) = b.split_at_checked(len) else {
            return Ok((
                result,
                Some(format!(
                    "sprm 0x{op:04x} needs {len} operand byte(s) but the grpprl ends after {}",
                    b.len()
                )),
            ));
        };
        result.push((op, operand));
        b = tail;
    }
    Ok((result, None))
}

#[derive(Default)]
pub struct Mapper {
    stack: Vec<bool>,
    hidden: usize,
}
impl Mapper {
    pub fn map(&mut self, raw: &[u16]) -> String {
        let mut out = Vec::new();
        for &u in raw {
            match u {
                19 => {
                    self.stack.push(true);
                    self.hidden += 1;
                }
                20 => {
                    if let Some(v) = self.stack.last_mut() {
                        self.hidden -= usize::from(*v);
                        *v = false;
                    }
                }
                21 => {
                    if self.stack.pop() == Some(true) {
                        self.hidden -= 1;
                    }
                }
                _ if self.hidden != 0 => (),
                7 => out.push(9),
                11 => out.push(10),
                30 => out.push(45),
                9 | 10 | 12 | 32.. => out.push(u),
                _ => (),
            }
        }
        String::from_utf16_lossy(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp_counts_utf16_units_across_compressed_and_uncompressed_pieces() {
        let doc = Doc {
            pieces: vec![
                Piece {
                    start: 0,
                    end: 3,
                    fc: 1024,
                    width: 1,
                },
                Piece {
                    start: 3,
                    end: 6,
                    fc: 2048,
                    width: 2,
                },
            ],
            ..Default::default()
        };
        assert_eq!(doc.cp(1025), Ok(1));
        assert_eq!(doc.cp(2048), Ok(3));
        assert_eq!(doc.cp(2049), Err("bad_fkp"));
        assert_eq!(doc.cp(2054), Ok(6));
        assert_eq!(doc.cp(1500), Err("bad_fkp"));
    }

    #[test]
    fn compressed_text_decodes_windows_punctuation() {
        let units = [0x93, 0xe9, 0x94, 0x97, 0x85].map(cp1252);
        assert_eq!(String::from_utf16_lossy(&units), "“é”—…");
    }

    #[test]
    fn controls_map_to_text_without_object_anchors() {
        let raw = [1, 2, 5, 8, 7, 11, 12, 30, 31, 9, 10];
        assert_eq!(Mapper::default().map(&raw), "\t\n\x0c-\t\n");
    }

    #[test]
    fn nested_field_state_survives_character_run_boundaries() {
        let mut mapper = Mapper::default();
        assert_eq!(mapper.map(&[65, 19, 66, 19, 67, 20, 68]), "A");
        assert_eq!(mapper.map(&[21, 69, 20, 70, 21, 71]), "FG");
    }

    #[test]
    fn invalid_sprm_operand_lengths_fail_without_partial_results() {
        for b in [
            &[0x35][..],
            &[0x35, 8],
            &[8, 0xd6, 0, 0],
            &[8, 0xd6, 2, 0],
            &[0x0d, 0xc6, 2, 0],
        ] {
            assert_eq!(sprms(b), Err("bad_sprm"));
        }
    }

    #[test]
    fn table_definition_length_includes_one_byte_of_its_length_field() {
        let ops = sprms(&[8, 0xd6, 3, 0, 4, 5, 0x35, 8, 1]).unwrap();
        assert_eq!(ops, vec![(0xd608, &[4, 5][..]), (0x835, &[1][..])]);
    }

    #[test]
    fn truncated_word_headers_fail_cleanly() {
        for n in 0..32 {
            let mut d = Doc {
                word: vec![0; n],
                ..Default::default()
            };
            assert_eq!(d.fib(), Err("bad_fib"));
        }
    }

    #[test]
    fn fixture_text_matches_exported_body_stories() {
        for name in [
            "text-basic",
            "text-long",
            "word97-sample",
            "formatting",
            "styles",
            "page-setup",
            "header-footer",
        ] {
            let path = format!("../../packages/doc2docx/tests/fixtures/{name}");
            let doc = Doc::open(&std::fs::read(format!("{path}.doc")).unwrap()).unwrap();
            let raw = String::from_utf16_lossy(&doc.raw[..doc.ccp[3]]).replace('\r', "\n");
            let escaped = std::fs::read_to_string(format!("{path}.txt"))
                .unwrap()
                .replace("\r\n", "\n");
            let mut expected = String::new();
            let mut segments = escaped.trim_start_matches('\u{feff}').split("\\u");
            expected.push_str(segments.next().unwrap());
            for segment in segments {
                expected
                    .push(char::from_u32(u32::from_str_radix(&segment[..4], 16).unwrap()).unwrap());
                expected.push_str(&segment[4..]);
            }
            assert_eq!(raw, expected, "{name}");
        }
    }
}
