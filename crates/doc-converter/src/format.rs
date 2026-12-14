//! Resolve style chains before direct CHPX/PAPX properties.
use crate::{Doc, Result, Run, i16_at, sprms, u16_at, u32_at};
use serde_json::{Value, json};

#[derive(Default)]
struct Style<'a> {
    parent: Option<usize>,
    pap: &'a [u8],
    ch: &'a [u8],
}
pub struct Formats<'a> {
    pub doc: &'a Doc,
    pub chars: Vec<Run<'a>>,
    pub paras: Vec<Run<'a>>,
    styles: Vec<Style<'a>>,
    pub fonts: &'a [String],
    defaults: [Option<u16>; 3],
}
fn word(b: &[u8], i: usize) -> Result<usize> {
    u16_at(b, i).map(usize::from).ok_or("bad_stsh")
}
impl<'a> Formats<'a> {
    pub fn new(doc: &'a Doc, fonts: &'a [String]) -> Result<Self> {
        let mut result = Self {
            doc,
            chars: doc.runs(false)?,
            paras: doc.runs(true)?,
            styles: vec![],
            fonts,
            defaults: [None; 3],
        };
        let b = doc.part(1).ok_or("bad_stsh")?;
        if b.is_empty() {
            return Ok(result);
        }
        let size = word(b, 0)?;
        let head = b.get(2..2 + size).ok_or("bad_stsh")?;
        let count = word(head, 0)?;
        let base = word(head, 2)?;
        if size < 18 || count > 4096 || !matches!(base, 10 | 18) {
            return Err("bad_stsh");
        }
        result.defaults = [12, 14, 18].map(|i| u16_at(head, i));
        let mut at = size + 2;
        for _ in 0..count {
            let len = word(b, at)?;
            at += 2;
            let s = b.get(at..at + len).ok_or("bad_stsh")?;
            at = (at + len).next_multiple_of(2);
            if len == 0 {
                result.styles.push(Style::default());
                continue;
            }
            let flags = word(s, 2)?;
            let kind = flags & 15;
            let mut pos = base + 4 + word(s, base)? * 2;
            if pos > len || !(1..=4).contains(&kind) {
                return Err("bad_stsh");
            }
            let mut style = Style {
                parent: (flags >> 4 != 4095).then_some(flags >> 4),
                ..Default::default()
            };
            for i in 0..(word(s, 4)? & 15) {
                let cb = word(s, pos)?;
                pos += 2;
                let upx = s.get(pos..pos + cb).ok_or("bad_stsh")?;
                match (kind, i) {
                    (1, 0) => style.pap = upx.get(2..).ok_or("bad_stsh")?,
                    (1, 1) | (2, 0) => style.ch = upx,
                    _ => (),
                }
                pos = (pos + cb).next_multiple_of(2);
            }
            result.styles.push(style);
        }
        Ok(result)
    }
    fn chain(&self, mut id: usize) -> impl Iterator<Item = &Style<'a>> {
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        while let Some(s) = self.styles.get(id) {
            if !seen.insert(id) {
                break;
            }
            out.push(s);
            let Some(next) = s.parent else { break };
            id = next;
        }
        out.into_iter().rev()
    }
    pub fn warnings(&self, warnings: &mut Vec<String>) -> Result<()> {
        let mut checked = std::collections::HashSet::new();
        // The writer resolves the default paragraph style for document
        // defaults even when every paragraph has an explicit style.
        for run in self.paras.iter().copied().chain([Run::default()]) {
            if run.start > 0
                && run.start < self.doc.ccp[3]
                && !matches!(self.doc.raw[run.start - 1], 7 | 13)
            {
                warnings.push(format!("a paragraph formatting record starts at CP {}, which is not a paragraph start; it was ignored",run.start));
            }
            let (ops, truncated) = crate::property_prefix(run.grp)?;
            if let Some(msg) = truncated {
                warnings.push(format!("a paragraph property record is truncated ({msg}); the properties after that point were ignored"));
            }
            for (op, b) in ops {
                if matches!(op, 0x6645 | 0x6646)
                    && !self.doc.data.is_empty()
                    && i16_at(&self.doc.data, u32_at(b, 0).unwrap_or_default() as usize).is_none()
                {
                    warnings.push("sprmPHugePapx points outside the Data stream; the extra paragraph properties were ignored".into());
                }
            }
            if !self.styles.is_empty() && checked.insert(run.istd) {
                let mut seen = std::collections::HashSet::new();
                let mut current = run.istd;
                let name = format!("the paragraph style (index {})", run.istd);
                loop {
                    let Some(style) = self.styles.get(current) else {
                        warnings.push(format!("{name} refers to style index {current}, which is not in the stylesheet; it was ignored"));
                        break;
                    };
                    if !seen.insert(current) {
                        warnings.push(format!("{name} style chain contains a cycle at style index {current}; the remaining base styles were ignored"));
                        break;
                    }
                    let Some(parent) = style.parent else { break };
                    current = parent;
                }
            }
        }
        if !self.styles.is_empty() {
            for run in &self.chars {
                for (op, b) in sprms(run.grp)? {
                    if op == 0x4a30
                        && let Some(id) = u16_at(b, 0)
                        && usize::from(id) >= self.styles.len()
                    {
                        warnings.push(format!("a run character style refers to style index {id}, which is not in the stylesheet; it was ignored"));
                    }
                }
            }
        }
        Ok(())
    }
    pub fn para_at(&self, cp: usize) -> Run<'a> {
        let i = self.paras.partition_point(|r| r.start <= cp);
        self.paras[..i]
            .last()
            .filter(|r| r.start == cp)
            .copied()
            .unwrap_or_default()
    }
    pub fn paragraph(&self, p: Run<'_>) -> Result<Value> {
        let mut f = json!({});
        let mut budget = 1 << 20;
        for s in self.chain(p.istd) {
            apply_pap(&mut f, s.pap, &self.doc.data, 0, &mut budget)?;
        }
        apply_pap(&mut f, p.grp, &self.doc.data, 0, &mut budget)?;
        if f["bidi"] == true && f["logical"] == true {
            if f["align"] == "left" {
                f["align"] = json!("right")
            } else if f["align"] == "right" {
                f["align"] = json!("left")
            }
        }
        Ok(f)
    }
    pub fn character(&self, istd: usize, grp: &[u8]) -> Result<Value> {
        let mut f = json!({});
        let style = sprms(grp)?
            .into_iter()
            .rev()
            .find(|(op, _)| *op == 0x4a30)
            .and_then(|(_, b)| u16_at(b, 0));
        for s in self
            .chain(istd)
            .chain(self.chain(10))
            .chain(self.chain(style.unwrap_or(65535) as usize))
        {
            apply_ch(&mut f, s.ch)?;
        }
        apply_ch(&mut f, grp)?;
        if self.styles.is_empty() {
            for (op, b) in sprms(grp)? {
                if (0x835..=0x83c).contains(&op) {
                    let key = [
                        "bold",
                        "italic",
                        "strike",
                        "outline",
                        "shadow",
                        "smallCaps",
                        "capsAll",
                        "vanishOwn",
                    ][(op - 0x835) as usize];
                    if b[0] >= 128 {
                        f.as_object_mut().unwrap().remove(key);
                    } else if b[0] == 0 {
                        f[key] = json!(false);
                    }
                }
            }
        }
        if !self.styles.is_empty() {
            for (i, (key, dest)) in [
                ("ascii", "fontAscii"),
                ("east", "eastAsiaFont"),
                ("cs", "fontCs"),
            ]
            .iter()
            .enumerate()
            {
                let id = f[*key]
                    .as_u64()
                    .or_else(|| if i == 0 { f["hAnsi"].as_u64() } else { None })
                    .or(self.defaults[i].map(u64::from));
                if let Some(name) = id
                    .and_then(|v| self.fonts.get(v as usize))
                    .filter(|s| !s.is_empty())
                {
                    f[*dest] = json!(name);
                    if i < 2 {
                        f["font"] = json!(name);
                    }
                }
            }
        }
        if f["capsAll"] == true {
            f["caps"] = json!("all")
        } else if f["smallCaps"] == true {
            f["caps"] = json!("small")
        }
        Ok(f)
    }
}

pub const COLORS: [&str; 17] = [
    "auto", "000000", "0000FF", "00FFFF", "00FF00", "FF00FF", "FF0000", "FFFF00", "FFFFFF",
    "000080", "008080", "008000", "800080", "800000", "808000", "808080", "C0C0C0",
];
const HIGHLIGHT: [&str; 17] = [
    "",
    "black",
    "blue",
    "cyan",
    "green",
    "magenta",
    "red",
    "yellow",
    "white",
    "darkBlue",
    "darkCyan",
    "darkGreen",
    "darkMagenta",
    "darkRed",
    "darkYellow",
    "darkGray",
    "lightGray",
];
fn toggle(f: &mut Value, key: &str, byte: u8) {
    let set = match byte {
        128 => return,
        129 => f[key] != true,
        _ => byte != 0,
    };
    if set {
        f[key] = json!(true)
    } else {
        f.as_object_mut().unwrap().remove(key);
    }
}
pub fn rgb(b: &[u8]) -> String {
    if b.len() < 4 || b[3] == 255 {
        "auto".into()
    } else {
        format!("{:02X}{:02X}{:02X}", b[0], b[1], b[2])
    }
}
pub fn apply_ch(f: &mut Value, grp: &[u8]) -> Result<()> {
    for (op, b) in sprms(grp)? {
        let Some(&byte) = b.first() else { continue };
        let v = u16_at(b, 0).unwrap_or(0);
        match op {
            0x835..=0x83c => toggle(
                f,
                [
                    "bold",
                    "italic",
                    "strike",
                    "outline",
                    "shadow",
                    "smallCaps",
                    "capsAll",
                    "vanishOwn",
                ][(op - 0x835) as usize],
                byte,
            ),
            0x85a => toggle(f, "rtl", byte),
            0x2a3e => toggle(f, "underline", u8::from(matches!(byte,1..=4|6|7|9..=11))),
            0x2a42 if byte > 0 && byte <= 16 && f["rgb"].is_null() => {
                f["color"] = json!(COLORS[byte as usize])
            }
            0x6870 => {
                f["color"] = json!(rgb(b));
                f["rgb"] = json!(true);
            }
            0x4a43 => f["sizeHalfPoints"] = json!(v),
            0x2a48 if matches!(byte, 1 | 2) => {
                f["vertAlign"] = json!(if byte == 1 {
                    "superscript"
                } else {
                    "subscript"
                })
            }
            0x2a0c if byte > 0 && byte <= 16 => f["highlight"] = json!(HIGHLIGHT[byte as usize]),
            0x4a4f..=0x4a51 => f[["ascii", "east", "hAnsi"][(op - 0x4a4f) as usize]] = json!(v),
            0x4a5e => f["cs"] = json!(v),
            0x4845 if v != 0 => f["positionHalfPoints"] = json!(v as i16),
            0x484b => f["kernHalfPoints"] = json!(v),
            0x8840 if v != 0 => f["charSpacingTwips"] = json!(v as i16),
            0x4852 if v > 0 && v != 100 => f["charScalePct"] = json!(v),
            0x486d | 0x4873 => f["languageId"] = json!(v),
            0x486e | 0x4874 => f["eastAsianLanguageId"] = json!(v),
            _ => (),
        }
    }
    Ok(())
}
fn apply_pap(
    f: &mut Value,
    grp: &[u8],
    data: &[u8],
    depth: usize,
    budget: &mut usize,
) -> Result<()> {
    // Multiple huge PAPX records may refer back to the same Data stream range.
    *budget = budget.checked_sub(grp.len()).ok_or("limits_exceeded")?;
    for (op, b) in crate::property_prefix(grp)?.0 {
        let Some(&byte) = b.first() else { continue };
        let v = u16_at(b, 0).unwrap_or(0);
        match op {
            0x2403 | 0x2461 if byte < 5 => {
                f["align"] =
                    json!(["left", "center", "right", "justify", "distribute"][byte as usize]);
                f["logical"] = json!(op == 0x2461);
            }
            0x2441 => toggle(f, "bidi", byte),
            0x2405..=0x2407 => toggle(
                f,
                ["keepLines", "keepNext", "pageBreakBefore"][(op - 0x2405) as usize],
                byte,
            ),
            0x2416 => toggle(f, "inTable", byte),
            0x2417 => toggle(f, "rowEnd", byte),
            0x260a => f["listLevel"] = json!(byte),
            0x460b => f["listId"] = json!(v),
            0x845d | 0x840e => f["indentRight"] = json!(v as i16),
            0x845e | 0x840f => f["indentLeft"] = json!(v as i16),
            0x8460 | 0x8411 => f["indentFirstLine"] = json!(v as i16),
            0x6412 => {
                if u16_at(b, 2) != Some(0) {
                    f["lineSpacing"] = json!((v as i16) as f64 / 240.)
                } else {
                    f["lineRule"] = json!(if (v as i16) < 0 { "exact" } else { "atLeast" });
                    f["lineRawTwips"] = json!((v as i16).unsigned_abs());
                }
            }
            0xa413 => f["spaceBefore"] = json!(v),
            0xa414 => f["spaceAfter"] = json!(v),
            0x4457 if v as i16 > 0 => f["charIndents"] = json!({"firstLine":v}),
            0xc64d if b.len() >= 10 => {
                let color = if u16_at(b, 8) == Some(1) {
                    rgb(b)
                } else {
                    rgb(&b[4..])
                };
                if color != "auto" {
                    f["shadingFill"] = json!(color);
                }
            }
            0xc60d | 0xc615 => tabs(f, b, op == 0xc615),
            0x6424..=0x6427 | 0xc64e..=0xc651 => border(f, op, b),
            0x6645 | 0x6646 if depth < 4 => {
                if let Some(at) = u32_at(b, 0).map(|v| v as usize)
                    && let Some(n @ 1..) = i16_at(data, at)
                    && let Some(extra) = data.get(at + 2..at + 2 + n as usize)
                {
                    apply_pap(f, extra, data, depth + 1, budget)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}
fn tabs(f: &mut Value, b: &[u8], close: bool) {
    let n = b[0] as usize;
    let at = 1 + n * if close { 4 } else { 2 };
    let Some(&count) = b.get(at) else { return };
    let count = count as usize;
    if b.len() < at + 1 + count * 3 {
        return;
    }
    let mut stops = f["tabStops"].as_array().cloned().unwrap_or_default();
    stops.retain(|s| !(0..n).any(|i| s["pos"] == i16_at(b, 1 + i * 2).unwrap()));
    for i in 0..count {
        let pos = i16_at(b, at + 1 + i * 2).unwrap();
        let flags = b[at + 1 + 2 * count + i];
        let val = ["left", "center", "right", "decimal", "bar"]
            .get((flags & 7) as usize)
            .unwrap_or(&"left");
        let mut stop = json!({"val":val,"pos":pos});
        if let Some(leader) = ["", "dot", "hyphen", "underscore", "heavy", "middleDot"]
            .get(((flags >> 3) & 7) as usize)
            .filter(|s| !s.is_empty())
        {
            stop["leader"] = json!(leader);
        }
        stops.retain(|s| s["pos"] != pos);
        stops.push(stop);
    }
    stops.sort_by_key(|s| s["pos"].as_i64());
    if stops.is_empty() {
        f.as_object_mut().unwrap().remove("tabStops");
    } else {
        f["tabStops"] = json!(stops);
    }
}
fn border(f: &mut Value, op: u16, b: &[u8]) {
    let wide = op >= 0xc64e;
    let at = if wide { 4 } else { 0 };
    if b.len() < at + 4 {
        return;
    }
    let side = ["t", "l", "b", "r"][(op - if wide { 0xc64e } else { 0x6424 }) as usize];
    if b[at] == 0 || matches!(b[at + 1], 0 | 255) {
        if let Some(lines) = f["borderLines"].as_object_mut() {
            lines.remove(side);
        }
    } else {
        let color = if wide {
            rgb(b)
        } else {
            COLORS.get(b[2] as usize).unwrap_or(&"auto").to_string()
        };
        let mut line = json!({"szPt":b[at]as f64/8.,"spacePt":b[if wide{6}else{3}]&31});
        if color != "auto" {
            line["color"] = json!(color)
        }
        f["borderLines"][side] = line;
    }
    let borders = ["t", "l", "b", "r"]
        .into_iter()
        .filter(|s| !f["borderLines"][*s].is_null())
        .collect::<String>();
    if borders.is_empty() {
        f.as_object_mut().unwrap().remove("borders");
        f.as_object_mut().unwrap().remove("borderLines");
    } else {
        f["borders"] = json!(borders);
    }
}
pub fn plain_link(mut ch: Value) -> Value {
    for key in ["color", "underline"] {
        ch.as_object_mut().unwrap().remove(key);
    }
    ch
}
