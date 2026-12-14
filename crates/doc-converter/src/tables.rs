//! Reconstruct table rows from paragraph end marks and TDefTable.
use crate::{
    Result,
    format::{COLORS, Formats, rgb},
    i16_at, sprms, u16_at,
};
use std::fmt::Write;
const SIDES: [&str; 6] = ["top", "left", "bottom", "right", "insideH", "insideV"];
pub fn border(b: &[u8], wide: bool, space: u8) -> String {
    let i = if wide { 4 } else { 0 };
    if b.len() < i + 4 || matches!(b[i + 1], 0 | 255) {
        return String::new();
    }
    let style = match b[i + 1] {
        1 => "single",
        2 => "thick",
        3 => "double",
        5 => "hairline",
        6 => "dotted",
        7 => "dashed",
        8 => "dotDash",
        9 => "dotDotDash",
        10 => "triple",
        11 => "thinThickSmallGap",
        12 => "thickThinSmallGap",
        13 => "thinThickThinSmallGap",
        14 => "thinThickMediumGap",
        15 => "thickThinMediumGap",
        16 => "thinThickThinMediumGap",
        17 => "thinThickLargeGap",
        18 => "thickThinLargeGap",
        19 => "thinThickThinLargeGap",
        20 => "wave",
        21 => "doubleWave",
        22 => "dashSmallGap",
        23 => "dashDotStroked",
        24 => "threeDEmboss",
        25 => "threeDEngrave",
        26 => "outset",
        27 => "inset",
        _ => "single",
    };
    let color = if wide {
        rgb(b)
    } else {
        COLORS.get(b[2] as usize).unwrap_or(&"auto").to_string()
    };
    let width = match b[i] {
        0 => 4,
        n => n as u16 * if b[i + 1] == 2 { 2 } else { 1 },
    };
    format!(r#"w:val="{style}" w:sz="{width}" w:space="{space}" w:color="{color}""#)
}
#[derive(Default, Clone)]
struct Cell {
    shading: String,
    flags: u16,
    lines: [String; 4],
    pad: [Option<u16>; 4],
    align: u16,
    xml: String,
}
#[derive(Default, Clone)]
struct Row {
    edges: Vec<i32>,
    cells: Vec<Cell>,
    cant: bool,
    header: bool,
    height: Option<i16>,
}
#[derive(Default)]
struct Table {
    position: String,
    rows: Vec<Row>,
    align: Option<&'static str>,
    lines: [String; 6],
    pad: [Option<u16>; 4],
}
fn padding(p: &mut [Option<u16>; 4], b: &[u8]) {
    if b.len() >= 6 && b[3] == 3 {
        for (i, v) in p.iter_mut().enumerate() {
            if b[2] & (1 << i) != 0 {
                *v = u16_at(b, 4)
            }
        }
    }
}
fn margins(tag: &str, p: &[Option<u16>; 4]) -> String {
    let mut xml = String::new();
    for (side, v) in SIDES.iter().zip(p) {
        if let Some(v) = v {
            write!(xml, r#"<w:{side} w:w="{v}" w:type="dxa"/>"#).unwrap();
        }
    }
    if xml.is_empty() {
        return xml;
    }
    format!("<w:{tag}>{xml}</w:{tag}>")
}
impl Table {
    fn row(&mut self, grp: &[u8], cells: Vec<String>) -> Result<()> {
        let mut row = Row::default();
        let pos = position(grp, true);
        if !pos.is_empty() {
            self.position = pos;
        }
        for (op, b) in crate::property_prefix(grp)?.0 {
            if (op >> 10) & 7 != 5 {
                continue;
            }
            let k = op & 511;
            if matches!(k, 3 | 4) && b.is_empty() {
                return Err("bad_table");
            }
            match k {
                0 => {
                    self.align = u16_at(b, 0)
                        .and_then(|i| ["left", "center", "right"].get(i as usize).copied())
                }
                2 => {
                    if let Some(v @ 0..) = i16_at(b, 0) {
                        self.pad[1] = Some(v as u16);
                        self.pad[3] = Some(v as u16)
                    }
                }
                3 => row.cant = b[0] != 0,
                4 => row.header = b[0] != 0,
                5 | 19 => {
                    for (i, line) in b
                        .chunks_exact(if k == 5 { 4 } else { 8 })
                        .take(6)
                        .enumerate()
                    {
                        self.lines[i] = border(line, k == 19, 0);
                    }
                }
                7 => row.height = i16_at(b, 0),
                8 => {
                    if !row.cells.is_empty() {
                        return Err("bad_table");
                    }
                    let n = *b.first().ok_or("bad_table")? as usize;
                    if !(1..=63).contains(&n) || b.len() < 3 + n * 2 {
                        return Err("bad_table");
                    }
                    let origin = i32::from(i16_at(b, 1).unwrap());
                    row.edges = (0..=n)
                        .map(|i| i32::from(i16_at(b, 1 + i * 2).unwrap()) - origin)
                        .collect();
                    if row.edges.windows(2).any(|v| v[0] >= v[1]) {
                        return Err("bad_table");
                    }
                    for i in 0..n {
                        let mut cell = Cell::default();
                        let p = 3 + n * 2 + i * 20;
                        if let Some(tc) = b.get(p..p + 20) {
                            cell.flags = u16_at(tc, 0).unwrap();
                            cell.align = cell.flags >> 7 & 3;
                            for (l, brc) in
                                cell.lines.iter_mut().zip(tc[4..].as_chunks::<4>().0.iter())
                            {
                                *l = border(brc, false, 0);
                            }
                        }
                        row.cells.push(cell);
                    }
                }
                0x09 => {
                    for (cell, raw) in row.cells.iter_mut().zip(b.as_chunks::<2>().0) {
                        let value = u16::from_le_bytes(*raw);
                        let fg = COLORS.get((value & 31) as usize).unwrap_or(&"auto");
                        let bg = COLORS.get(((value >> 5) & 31) as usize).unwrap_or(&"auto");
                        if value != 0 && cell.shading.is_empty() {
                            cell.shading =
                                format!(r#"<w:shd w:val="clear" w:color="{fg}" w:fill="{bg}"/>"#);
                        }
                    }
                }
                0x2d | 0x2e if b.len() >= 12 => {
                    let fg = rgb(&b[2..]);
                    let bg = rgb(&b[6..]);
                    let pattern = if u16_at(b, 10) == Some(1) {
                        "solid"
                    } else {
                        "clear"
                    };
                    for cell in row
                        .cells
                        .iter_mut()
                        .take(b[1] as usize)
                        .skip(b[0] as usize)
                        .step_by(if k == 0x2e { 2 } else { 1 })
                    {
                        cell.shading =
                            format!(r#"<w:shd w:val="{pattern}" w:color="{fg}" w:fill="{bg}"/>"#);
                    }
                }
                0x12 | 0x16 | 0x0c => {
                    let first = match k {
                        0x16 => 22,
                        0x0c => 44,
                        _ => 0,
                    };
                    for (cell, sh) in row
                        .cells
                        .iter_mut()
                        .skip(first)
                        .zip(b.as_chunks::<10>().0.iter())
                    {
                        let fg = rgb(sh);
                        let bg = rgb(&sh[4..]);
                        let pattern = u16_at(sh, 8).unwrap();
                        if fg != "auto" || bg != "auto" || pattern != 0 {
                            cell.shading = format!(
                                r#"<w:shd w:val="{}" w:color="{fg}" w:fill="{bg}"/>"#,
                                if pattern == 1 { "solid" } else { "clear" }
                            );
                        }
                    }
                }
                0x34 => padding(&mut self.pad, b),
                0x20 | 0x2f | 0x2c | 0x32 if b.len() >= 3 => {
                    for c in row.cells.iter_mut().take(b[1] as usize).skip(b[0] as usize) {
                        match k {
                            0x2c => c.align = b[2] as u16,
                            0x32 => padding(&mut c.pad, b),
                            _ => {
                                for (i, line) in c.lines.iter_mut().enumerate() {
                                    if b[2] & (1 << i) != 0 {
                                        *line = border(&b[3..], k == 0x2f, 0);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => (),
            }
        }
        if cells.len() != row.cells.len() || cells.is_empty() {
            return Err("bad_table");
        }
        for (c, xml) in row.cells.iter_mut().zip(cells) {
            c.xml = xml;
        }
        self.rows.push(row);
        Ok(())
    }
    fn xml(self) -> String {
        let mut grid = vec![];
        let mut lines = self.lines;
        for r in &self.rows {
            grid.extend_from_slice(&r.edges);
            for cell in &r.cells {
                for (i, brc) in cell.lines.iter().enumerate() {
                    if !brc.is_empty() {
                        for j in [i, 4 + i % 2] {
                            if lines[j].is_empty() {
                                lines[j] = border(&[4, 1, 0, 0], false, 0);
                            }
                        }
                    }
                }
            }
        }
        grid.sort_unstable();
        grid.dedup();
        let mut out = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/>"#.to_owned();
        out.insert_str("<w:tbl><w:tblPr>".len(), &self.position);
        if let Some(a) = self.align {
            write!(out, r#"<w:jc w:val="{a}"/>"#).unwrap();
        }
        if lines.iter().any(|s| !s.is_empty()) {
            out.push_str("<w:tblBorders>");
            for (k, l) in SIDES.iter().zip(&lines) {
                if !l.is_empty() {
                    write!(out, "<w:{k} {l}/>").unwrap();
                }
            }
            out.push_str("</w:tblBorders>");
        }
        write!(
            out,
            r#"<w:tblLayout w:type="fixed"/>{}</w:tblPr><w:tblGrid>"#,
            margins("tblCellMar", &self.pad)
        )
        .unwrap();
        for pair in grid.windows(2) {
            write!(out, r#"<w:gridCol w:w="{}"/>"#, pair[1] - pair[0]).unwrap();
        }
        out.push_str("</w:tblGrid>");
        for (ri, r) in self.rows.iter().enumerate() {
            out.push_str("<w:tr>");
            if r.cant || r.height.is_some() || r.header {
                out.push_str("<w:trPr>");
                if r.cant {
                    out.push_str("<w:cantSplit/>");
                }
                if let Some(h) = r.height {
                    write!(
                        out,
                        r#"<w:trHeight w:val="{}" w:hRule="{}"/>"#,
                        h.unsigned_abs(),
                        if h < 0 { "exact" } else { "atLeast" }
                    )
                    .unwrap();
                }
                if r.header {
                    out.push_str("<w:tblHeader/>");
                }
                out.push_str("</w:trPr>");
            }
            let mut i = 0;
            while i < r.cells.len() {
                let c = &r.cells[i];
                let mut end = i + 1;
                while end < r.cells.len() && r.cells[end].flags & 2 != 0 {
                    end += 1;
                }
                let w = r.edges[end] - r.edges[i];
                let span = grid.binary_search(&r.edges[end]).unwrap()
                    - grid.binary_search(&r.edges[i]).unwrap();
                write!(out, r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>"#).unwrap();
                if span > 1 {
                    write!(out, r#"<w:gridSpan w:val="{span}"/>"#).unwrap();
                }
                if c.flags & 64 != 0 {
                    out.push_str(r#"<w:vMerge w:val="restart"/>"#)
                } else if c.flags & 32 != 0 {
                    out.push_str("<w:vMerge/>")
                }
                if c.lines.iter().any(|s| !s.is_empty()) {
                    out.push_str("<w:tcBorders>");
                    for (j, l) in c.lines.iter().enumerate() {
                        let side = SIDES[j];
                        let outer = [
                            ri == 0,
                            i == 0,
                            ri + 1 == self.rows.len(),
                            end == r.cells.len(),
                        ][j];
                        if !l.is_empty() {
                            write!(out, "<w:{side} {l}/>").unwrap();
                        } else if !lines[if outer { j } else { 4 + j % 2 }].is_empty() {
                            write!(out, r#"<w:{side} w:val="nil"/>"#).unwrap();
                        }
                    }
                    out.push_str("</w:tcBorders>");
                }
                out.push_str(&c.shading);
                out.push_str(&margins("tcMar", &c.pad));
                if matches!(c.align, 1 | 2) {
                    write!(
                        out,
                        r#"<w:vAlign w:val="{}"/>"#,
                        if c.align == 1 { "center" } else { "bottom" }
                    )
                    .unwrap();
                }
                out.push_str("</w:tcPr>");
                out.push_str(&c.xml);
                out.push_str("</w:tc>");
                i = end;
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        out
    }
}
fn table_error(def: Option<&[u8]>, row: usize, count: usize) -> Option<String> {
    let Some(b) = def else {
        return Some(format!("the row end of row {row} has no TDefTable"));
    };
    let n = usize::from(*b.first().unwrap_or(&0));
    let need = 3 + 2 * n;
    if b.len() < need {
        return Some(format!(
            "the TDefTable of row {row} needs {need} bytes for {n} cell boundaries but has {}",
            b.len()
        ));
    }
    for i in 0..n {
        let a = i16_at(b, 1 + i * 2)?;
        let z = i16_at(b, 3 + i * 2)?;
        if a >= z {
            return Some(format!(
                "the TDefTable of row {row} has unordered cell boundaries ({a} >= {z})"
            ));
        }
    }
    if n != count {
        return Some(format!(
            "row {row} has {count} cells but its TDefTable declares {n}"
        ));
    }
    None
}

pub fn read(
    fmt: &Formats,
    mut pos: usize,
    end: usize,
    warnings: &mut Vec<String>,
    mut paragraph: impl FnMut(usize, usize) -> Result<String>,
) -> Result<Option<(String, usize)>> {
    let mut t = Table {
        pad: [None, Some(108), None, Some(108)],
        ..Default::default()
    };
    let mut cells = vec![];
    let mut xml = String::new();
    let mut fallback = String::new();
    while pos < end {
        let pap = fmt.para_at(pos);
        let f = fmt.paragraph(pap)?;
        if t.position.is_empty() {
            t.position = position(pap.grp, true);
        }
        let (properties, truncated) = crate::property_prefix(pap.grp)?;
        let nested_level = properties
            .iter()
            .any(|(op, b)| *op == 0x6649 && b.first() == Some(&2));
        let terminator = fmt.doc.raw[pos..end].iter().find(|&&u| matches!(u, 7 | 13));
        if nested_level && terminator == Some(&7) {
            warnings.push("a nested table could not be reconstructed (a nested table row has no row-end mark); its text was imported as cell paragraphs".into());
        }
        if nested_level && terminator != Some(&7) {
            let mut nested = Table {
                pad: [None, Some(108), None, Some(108)],
                ..Default::default()
            };
            let mut row = vec![];
            while pos < end {
                let para = fmt.para_at(pos);
                let props = sprms(para.grp)?;
                if !props
                    .iter()
                    .any(|(op, b)| *op == 0x6649 && b.first() == Some(&2))
                {
                    break;
                }
                let stop = fmt.doc.raw[pos..end]
                    .iter()
                    .position(|&c| c == 13)
                    .map_or(end, |i| pos + i);
                if props.iter().any(|(op, _)| *op == 0x244c) {
                    nested.row(para.grp, std::mem::take(&mut row))?;
                } else {
                    row.push(paragraph(pos, stop)?);
                }
                pos = (stop + 1).min(end);
            }
            if !nested.rows.is_empty() {
                xml.push_str(&nested.xml());
            }
            continue;
        }
        if f["inTable"] != true && xml.is_empty() {
            break;
        }
        let stop = fmt.doc.raw[pos..end]
            .iter()
            .position(|&c| matches!(c, 7 | 13))
            .map_or(end, |i| pos + i);
        if f["rowEnd"] == true && fmt.doc.raw.get(stop) == Some(&7) {
            let row = t.rows.len();
            if let Some(msg) = truncated {
                warnings.push(format!("the table properties of row {row} are truncated ({msg}); the properties after that point were ignored"));
            }
            let tap = properties
                .iter()
                .find_map(|(op, b)| {
                    if !matches!(*op, 0x6645 | 0x6646) {
                        return None;
                    }
                    let at = crate::u32_at(b, 0)? as usize;
                    let len = usize::try_from(i16_at(&fmt.doc.data, at)?).ok()?;
                    fmt.doc.data.get(at + 2..at + 2 + len)
                })
                .unwrap_or(pap.grp);
            let def = crate::property_prefix(tap)?
                .0
                .into_iter()
                .find(|(op, _)| *op == 0xd608)
                .map(|(_, b)| b);
            if let Some(message) = table_error(def, row, cells.len()) {
                warnings.push(format!("a table row could not be reconstructed ({message}); its text was imported as plain paragraphs"));
                if row == 0 {
                    return Ok(None);
                }
                fallback = cells.join("");
                fallback.push_str(&paragraph(pos, stop)?);
                pos = (stop + 1).min(end);
                break;
            }
            t.row(tap, std::mem::take(&mut cells))?;
        } else {
            xml.push_str(&paragraph(pos, stop)?);
            if fmt.doc.raw.get(stop) == Some(&7) {
                cells.push(std::mem::take(&mut xml));
            }
        }
        pos = (stop + 1).min(end);
    }
    Ok((!t.rows.is_empty() || !fallback.is_empty()).then(|| {
        (
            if t.rows.is_empty() {
                fallback
            } else {
                t.xml() + &fallback
            },
            pos,
        )
    }))
}
pub fn position(grp: &[u8], table: bool) -> String {
    let mut attr = String::new();
    let (mut x, mut y, mut anchor, mut gap, mut right, mut top, mut bottom, mut overlap) =
        (None, None, 0, None, None, None, None, false);
    let (mut width, mut height, mut wrap) = (0, 0, "auto");
    for (op, b) in sprms(grp).unwrap_or_default() {
        let v = i16_at(b, 0);
        match op {
            0x841a => width = v.unwrap_or(0),
            0x442b => height = u16_at(b, 0).unwrap_or(0),
            0x2423 => {
                wrap = ["auto", "notBeside", "around", "none", "tight", "through"]
                    .get(b[0] as usize)
                    .copied()
                    .unwrap_or("auto")
            }
            0x8418 | 0x940e => x = v,
            0x8419 | 0x940f => y = v,
            0x261b | 0x360d => anchor = b[0] as usize,
            0x842f | 0x9410 => gap = v,
            0x842e | 0x9411 => top = v,
            0x941e => right = v,
            0x941f => bottom = v,
            0x3465 => overlap = b[0] != 0,
            _ => (),
        }
    }
    if x.is_none() && y.is_none() {
        return attr;
    }
    let va = ["margin", "page", "text", "margin"][anchor >> 4 & 3];
    let ha = ["text", "margin", "page", "text"][anchor >> 6 & 3];
    let (x, y) = (x.unwrap_or(0), y.unwrap_or(0));
    if table {
        for (k, n) in [
            ("left", gap),
            ("right", right.or(gap)),
            ("top", top),
            ("bottom", bottom.or(top)),
        ] {
            if let Some(n) = n.filter(|n| *n != 0) {
                write!(attr, r#" w:{k}FromText="{n}""#).unwrap();
            }
        }
        write!(attr, r#" w:vertAnchor="{va}" w:horzAnchor="{ha}""#).unwrap();
    } else {
        if width > 0 {
            write!(attr, r#" w:w="{width}""#).unwrap();
        }
        if height & 32767 != 0 {
            write!(
                attr,
                r#" w:h="{}" w:hRule="{}""#,
                height & 32767,
                if height > 32767 { "exact" } else { "atLeast" }
            )
            .unwrap();
        }
        if let Some(n) = gap {
            write!(attr, r#" w:hSpace="{n}""#).unwrap();
        }
        if let Some(n) = top {
            write!(attr, r#" w:vSpace="{n}""#).unwrap();
        }
        write!(
            attr,
            r#" w:wrap="{wrap}" w:vAnchor="{va}" w:hAnchor="{ha}""#
        )
        .unwrap();
    }
    for (v, key, align) in [
        (
            x,
            if table { "tblpX" } else { "x" },
            ["center", "right", "inside", "outside", ""],
        ),
        (
            y,
            if table { "tblpY" } else { "y" },
            ["top", "center", "bottom", "inside", "outside"],
        ),
    ] {
        if (-20..0).contains(&v)
            && v % 4 == 0
            && let name = align[(-v / 4 - 1) as usize]
            && !name.is_empty()
        {
            let suffix = if table { "Spec" } else { "Align" };
            write!(attr, r#" w:{key}{suffix}="{name}""#).unwrap();
        } else {
            write!(attr, r#" w:{key}="{v}""#).unwrap();
        }
    }
    if table {
        format!(
            "<w:tblpPr{attr}/>{}",
            if overlap {
                r#"<w:tblOverlap w:val="never"/>"#
            } else {
                ""
            }
        )
    } else {
        format!("<w:framePr{attr}/>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_table_flag_operand_is_an_error() {
        assert_eq!(
            Table::default().row(&[3, 0xd4, 0], vec![]),
            Err("bad_table")
        );
    }
}
