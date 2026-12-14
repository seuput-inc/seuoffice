//! Section properties (PlcfSed) and header/footer story boundaries (PlcfHdd).
use crate::{Doc, Mapper, Result, sprms, u16_at, u32_at};
use std::fmt::Write;

pub struct Section {
    pub end: usize,
    pub xml: String,
    pub title: bool,
}

pub fn sections(doc: &Doc) -> Result<Vec<Section>> {
    let plc = doc.part(6).ok_or("bad_section")?;
    if plc.is_empty() {
        return Ok(vec![]);
    }
    let n = plc.len() / 16;
    if plc.len() % 16 != 4
        || n == 0
        || u32_at(plc, 0) != Some(0)
        || (u32_at(plc, n * 4).unwrap() as usize) < doc.ccp[3]
    {
        return Err("bad_section");
    }
    let mut out = vec![];
    for i in 0..n {
        let end = u32_at(plc, i * 4 + 4).unwrap();
        if end < u32_at(plc, i * 4).unwrap() {
            return Err("bad_section");
        }
        let at = u32_at(plc, 4 * n + 6 + i * 12).unwrap() as usize;
        let bytes = if at == u32::MAX as usize {
            &[][..]
        } else {
            let cb = u16_at(&doc.word, at).ok_or("bad_section")? as usize;
            doc.word.get(at + 2..at + 2 + cb).ok_or("bad_section")?
        };
        let mut s = section(bytes)?;
        s.end = end as usize;
        out.push(s);
    }
    Ok(out)
}
fn section(bytes: &[u8]) -> Result<Section> {
    let mut vals = [0u16; 56];
    vals[0x1f..0x26].copy_from_slice(&[11906, 16838, 1440, 1440, 1440, 1440, 0]);
    vals[0x17] = 708;
    vals[0x18] = 708;
    vals[9] = 2;
    vals[12] = 720;
    vals[5] = 1;
    vals[0x1c] = 1;
    let mut widths = [0; 256];
    let mut spaces = [None; 256];
    let mut chars = 0;
    let mut borders: [String; 4] = Default::default();
    for (op, b) in sprms(bytes).map_err(|_| "bad_section")? {
        let k = (op & 511) as usize;
        let Some(&v) = b.first() else { continue };
        match k {
            43..=46 | 52..=55 => {
                let wide = k >= 52;
                let i = k - if wide { 52 } else { 43 };
                let pos = if wide { 6 } else { 3 };
                if b.len() > pos {
                    borders[i] = if b[if wide { 4 } else { 0 }] == 0 {
                        String::new()
                    } else {
                        crate::tables::border(b, wide, b[pos] & 31)
                    };
                }
            }
            3 => widths[v as usize] = u16_at(b, 1).unwrap_or(0),
            4 => spaces[v as usize] = u16_at(b, 1),
            10 | 29 => {
                vals[k] = match v {
                    128 => vals[k],
                    129 => 1 - vals[k],
                    _ => u16::from(v != 0),
                }
            }
            48 => chars = u32_at(b, 0).unwrap_or_default() as i32,
            _ if k < vals.len() => vals[k] = u16_at(b, 0).unwrap_or(v as u16),
            _ => (),
        }
    }
    let mut xml = String::new();
    if let Some(kind) = [
        "continuous",
        "nextColumn",
        "nextPage",
        "evenPage",
        "oddPage",
    ]
    .get(vals[9] as usize)
    .filter(|&&k| k != "nextPage")
    {
        write!(xml, r#"<w:type w:val="{kind}"/>"#).unwrap();
    }
    let orient = if vals[29] != 0 {
        r#" w:orient="landscape""#
    } else {
        ""
    };
    write!(xml,r#"<w:pgSz w:w="{}" w:h="{}"{orient}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="{}"/>"#,vals[31],vals[32],vals[35],vals[34],vals[36],vals[33],vals[23],vals[24],vals[37]).unwrap();
    if borders.iter().any(|b| !b.is_empty()) {
        let prop = vals[47];
        write!(
            xml,
            r#"<w:pgBorders w:offsetFrom="{}""#,
            if prop & 32 != 0 { "page" } else { "text" }
        )
        .unwrap();
        if matches!(prop & 7, 1 | 2) {
            write!(
                xml,
                r#" w:display="{}""#,
                if prop & 7 == 1 {
                    "firstPage"
                } else {
                    "notFirstPage"
                }
            )
            .unwrap();
        }
        if prop & 24 == 8 {
            xml.push_str(r#" w:zOrder="back""#);
        }
        xml.push('>');
        for (k, b) in ["top", "left", "bottom", "right"].iter().zip(borders) {
            if !b.is_empty() {
                write!(xml, "<w:{k} {b}/>").unwrap();
            }
        }
        xml.push_str("</w:pgBorders>");
    }
    if vals[17] != 0 || (1..=4).contains(&vals[14]) {
        xml.push_str("<w:pgNumType");
        if let Some(kind) = ["", "upperRoman", "lowerRoman", "upperLetter", "lowerLetter"]
            .get(vals[14] as usize)
            .filter(|s| !s.is_empty())
        {
            write!(xml, r#" w:fmt="{kind}""#).unwrap();
        }
        if vals[17] != 0 {
            write!(xml, r#" w:start="{}""#, vals[28]).unwrap();
        }
        xml.push_str("/>");
    }
    let n = vals[11] as usize + 1;
    if n > 1 {
        write!(xml, r#"<w:cols w:num="{n}" w:space="{}""#, vals[12]).unwrap();
        if vals[6] != 0 {
            xml.push_str(r#" w:sep="1""#);
        }
        if vals[5] == 0 && n <= 256 && !widths[..n].contains(&0) {
            xml.push_str(r#" w:equalWidth="0">"#);
            for i in 0..n {
                write!(xml, r#"<w:col w:w="{}""#, widths[i]).unwrap();
                if i + 1 < n {
                    write!(xml, r#" w:space="{}""#, spaces[i].unwrap_or(vals[12])).unwrap();
                }
                xml.push_str("/>");
            }
            xml.push_str("</w:cols>");
        } else {
            xml.push_str("/>");
        }
    }
    let title = vals[10] != 0;
    if title {
        xml.push_str("<w:titlePg/>");
    }
    if vals[49] != 0 {
        xml.push_str("<w:docGrid");
        if let Some(kind) = ["", "linesAndChars", "lines", "snapToChars"]
            .get(vals[50] as usize)
            .filter(|s| !s.is_empty())
        {
            write!(xml, r#" w:type="{kind}""#).unwrap();
        }
        write!(xml, r#" w:linePitch="{}""#, vals[49]).unwrap();
        if chars != 0 && matches!(vals[50], 1 | 3) {
            write!(xml, r#" w:charSpace="{chars}""#).unwrap();
        }
        xml.push_str("/>");
    }
    Ok(Section { end: 0, xml, title })
}

pub struct Story {
    pub kind: &'static str,
    pub name: String,
    pub start: usize,
    pub end: usize,
}
pub fn headers(
    doc: &Doc,
    sections: &mut [Section],
    warnings: &mut Vec<String>,
) -> Result<Vec<Story>> {
    let h = doc.part(11).ok_or("bad_hdd")?;
    let length = doc.ccp[5];
    let base = doc.ccp[3].saturating_add(doc.ccp[4]);
    if h.is_empty() {
        if length > 0 {
            warnings.push("the document declares header/footer text but has no header table; headers and footers are omitted".into());
        }
    } else {
        if h.len() < 12
            || !h.len().is_multiple_of(4)
            || (4..h.len())
                .step_by(4)
                .any(|i| u32_at(h, i) < u32_at(h, i - 4))
        {
            return Err("bad_hdd");
        }
        if sections.is_empty() {
            warnings
                .push("the document has no section table; headers and footers are omitted".into());
        } else if h.len() / 4 < 8 + sections.len() * 6
            || base.saturating_add(length) > doc.raw.len()
        {
            return Err("bad_hdd");
        }
    }
    let even = doc
        .part(31)
        .and_then(|d| d.first())
        .is_none_or(|v| v & 1 != 0);
    let mut counts = [0; 2];
    let mut stories = vec![];
    for (i, s) in sections.iter_mut().enumerate() {
        let mut refs = String::new();
        for (v, variant) in [
            (1, "default"),
            (3, "default"),
            (4, "first"),
            (5, "first"),
            (0, "even"),
            (2, "even"),
        ] {
            if h.is_empty() || variant == "first" && !s.title || variant == "even" && !even {
                continue;
            }
            let at = 4 * (6 + i * 6 + v);
            let start = base + length.min(u32_at(h, at).unwrap() as usize);
            let mut end = base + length.min(u32_at(h, at + 4).unwrap() as usize);
            if end <= start {
                continue;
            }
            if doc.raw[end - 1] == 13 {
                end -= 1
            }
            let raw = &doc.raw[start..end];
            if i == 0
                && !raw.contains(&1)
                && !raw.contains(&8)
                && Mapper::default().map(raw).is_empty()
            {
                continue;
            }
            let idx = usize::from(matches!(v, 2 | 3 | 5));
            let kind = ["header", "footer"][idx];
            counts[idx] += 1;
            let name = format!("{kind}{}.xml", counts[idx]);
            write!(
                refs,
                r#"<w:{kind}Reference w:type="{variant}" r:id="rId{}"/>"#,
                stories.len() + 3
            )
            .unwrap();
            stories.push(Story {
                kind,
                name,
                start,
                end,
            });
        }
        s.xml = format!("<w:sectPr>{refs}{}</w:sectPr>", s.xml);
    }
    Ok(stories)
}
