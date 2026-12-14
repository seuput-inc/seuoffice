//! PlfLst definitions and PlfLfo instances. Level data follows the
//! descriptor array, often beyond the advertised PlfLst length.
use crate::{Doc, escape, format::apply_ch, sprms, u16_at, u32_at};
use serde_json::{Value, json};
use std::{collections::HashMap, fmt::Write};

#[derive(Default)]
pub struct Lists {
    lists: HashMap<u32, Vec<Level>>,
    overrides: Vec<Override>,
    used: Vec<usize>,
}
#[derive(Default)]
struct Override {
    lsid: u32,
    levels: Vec<(usize, Option<u32>, Option<Level>)>,
}
struct Level {
    bullet: bool,
    indent: Value,
    xml: String,
}
impl Level {
    fn read(
        b: &mut &[u8],
        idx: usize,
        fonts: &[String],
        list: usize,
        warnings: &mut Vec<String>,
    ) -> Option<Self> {
        let header = b.get(..28)?;
        let num = header[4];
        let info = header[5];
        let kind = match num {
            0 => "decimal",
            1 => "upperRoman",
            2 => "lowerRoman",
            3 => "upperLetter",
            4 => "lowerLetter",
            5 => "ordinal",
            6 => "cardinalText",
            7 => "ordinalText",
            8 => "hex",
            9 => "chicago",
            10 => "ideographDigital",
            11 => "japaneseCounting",
            12 => "aiueo",
            13 => "iroha",
            14 => "decimalFullWidth",
            15 => "decimalHalfWidth",
            16 => "japaneseLegal",
            17 => "japaneseDigitalTenThousand",
            18 => "decimalEnclosedCircle",
            19 => "decimalFullWidth2",
            20 => "aiueoFullWidth",
            21 => "irohaFullWidth",
            22 => "decimalZero",
            23 => "bullet",
            24 => "ganada",
            25 => "chosung",
            26 => "decimalEnclosedFullstop",
            27 => "decimalEnclosedParen",
            28 => "decimalEnclosedCircleChinese",
            29 => "ideographEnclosedCircle",
            30 => "ideographTraditional",
            31 => "ideographZodiac",
            32 => "ideographZodiacTraditional",
            33 => "taiwaneseCounting",
            34 => "ideographLegalTraditional",
            35 => "taiwaneseCountingThousand",
            36 => "taiwaneseDigital",
            37 => "chineseCounting",
            38 => "chineseLegalSimplified",
            39 => "chineseCountingThousand",
            40 => "decimal",
            41 => "koreanDigital",
            42 => "koreanCounting",
            43 => "koreanLegal",
            44 => "koreanDigital2",
            45 => "hebrew1",
            46 => "arabicAlpha",
            47 => "hebrew2",
            48 => "arabicAbjad",
            49 => "hindiVowels",
            50 => "hindiConsonants",
            51 => "hindiNumbers",
            52 => "hindiCounting",
            53 => "thaiLetters",
            54 => "thaiNumbers",
            55 => "thaiCounting",
            56 => "vietnameseCounting",
            57 => "numberInDash",
            58 => "russianLower",
            59 => "russianUpper",
            255 => "none",
            _ => "decimal",
        };
        let start = u32_at(b, 0)?.max(1);
        let align = ["left", "center", "right", "left"][(info & 3) as usize];
        let legal = if info & 4 != 0 { "<w:isLgl/>" } else { "" };
        let follow = match header[15] {
            1 => "space",
            2 => "nothing",
            _ => "tab",
        };
        let end = 28 + header[25] as usize;
        let text_at = end + header[24] as usize;
        let len = u16_at(b, text_at)? as usize;
        if len > 256 {
            return None;
        }
        let units = b
            .get(text_at + 2..text_at + 2 + 2 * len)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16_at(p, 0).unwrap());
        let mut text = String::new();
        for c in char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)) {
            if c as u32 <= 8 {
                write!(text, "%{}", c as u32 + 1).unwrap();
            } else {
                text.push(c)
            }
        }
        let mut indent = json!({});
        let (props, truncated) = crate::property_prefix(&b[28..end]).ok()?;
        if let Some(msg) = truncated {
            warnings.push(format!("the paragraph properties of the level {idx} of list {list} are invalid ({msg}); the properties after that point were ignored"));
        }
        for (op, operand) in props {
            let k = match op {
                0x845e | 0x840f => "indentLeft",
                0x845d | 0x840e => "indentRight",
                0x8460 | 0x8411 => "indentFirstLine",
                _ => continue,
            };
            indent[k] = json!(u16_at(operand, 0)? as i16);
        }
        let mut ind = String::new();
        for (k, n) in [
            ("indentLeft", "left"),
            ("indentRight", "right"),
            ("indentFirstLine", "firstLine"),
        ] {
            if let Some(v) = indent[k].as_i64() {
                if n == "firstLine" && v < 0 {
                    write!(ind, r#" w:hanging="{}""#, -v).unwrap()
                } else {
                    write!(ind, r#" w:{n}="{v}""#).unwrap()
                }
            }
        }
        if !ind.is_empty() {
            ind = format!("<w:pPr><w:ind{ind}/></w:pPr>")
        }
        let mut ch = json!({});
        apply_ch(&mut ch, &b[end..text_at]).ok()?;
        let font = |k: &str| {
            ch[k]
                .as_u64()
                .and_then(|i| fonts.get(i as usize))
                .filter(|s| !s.is_empty())
                .map(|s| escape(s))
        };
        let mut r = String::new();
        let primary = font("ascii")
            .or_else(|| font("hAnsi"))
            .or_else(|| font("east"));
        if let Some(name) = &primary {
            write!(r, r#"<w:rFonts w:ascii="{name}""#).unwrap();
            if let Some(ea) = font("east") {
                write!(r, r#" w:eastAsia="{ea}""#).unwrap();
            }
            write!(r, r#" w:hAnsi="{name}""#).unwrap();
            if let Some(cs) = font("cs") {
                write!(r, r#" w:cs="{cs}""#).unwrap();
            }
            r.push_str(r#" w:hint="default"/>"#);
        }
        if ch["bold"] == true {
            r.push_str("<w:b/>")
        }
        if ch["italic"] == true {
            r.push_str("<w:i/>")
        }
        if let Some(c) = ch["color"].as_str() {
            write!(r, r#"<w:color w:val="{c}"/>"#).unwrap();
        }
        if let Some(s) = ch["sizeHalfPoints"].as_u64() {
            write!(r, r#"<w:sz w:val="{s}"/><w:szCs w:val="{s}"/>"#).unwrap();
        }
        if !r.is_empty() {
            r = format!("<w:rPr>{r}</w:rPr>");
        }
        let bullet = num == 23;
        let text = if bullet {
            let c = text.chars().next().unwrap_or('•');
            match c as u32 {
                n @ 0xf020..=0xf0ff if primary.is_some() => format!("&#x{n:X};"),
                0xf0b7 | 0..32 => "•".into(),
                0xf0a7 => "▪".into(),
                0xf0d8 => "➢".into(),
                0xf0fc => "✓".into(),
                0xf0e0 => "→".into(),
                0xf0a8 => "◆".into(),
                0xf06e => "■".into(),
                0xf06c => "●".into(),
                0xf0b8 => "○".into(),
                _ => escape(&c.to_string()),
            }
        } else {
            escape(&text)
        };
        let xml = format!(
            r#"<w:lvl w:ilvl="{idx}"><w:start w:val="{start}"/><w:numFmt w:val="{kind}"/>{legal}<w:suff w:val="{follow}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="{align}"/>{ind}{r}</w:lvl>"#
        );
        *b = &b[text_at + 2 + 2 * len..];
        Some(Self {
            bullet,
            indent,
            xml,
        })
    }
}
impl Lists {
    pub fn parse(doc: &Doc, fonts: &[String], warnings: &mut Vec<String>) -> Self {
        let mut out = Self::default();
        out.load(doc, fonts, warnings);
        out
    }
    fn load(&mut self, doc: &Doc, fonts: &[String], warnings: &mut Vec<String>) -> Option<()> {
        if doc.part(73)?.len() < 2 {
            return None;
        }
        let b = doc.table.get(doc.pair(73).0..)?;
        let n = u16_at(b, 0)? as usize;
        if n > 4096 {
            warnings.push(format!("the list definitions are invalid (the list table declares {n} lists); list formatting was omitted"));
            return None;
        }
        let mut tail = b.get(2 + 28 * n..)?;
        for (index, h) in b[2..2 + 28 * n].as_chunks::<28>().0.iter().enumerate() {
            let count = if h[26] & 1 == 0 { 9 } else { 1 };
            let mut levels = vec![];
            for i in 0..count {
                if tail.len() < 28 {
                    warnings.push(format!("the level {i} of list {index} is truncated (no LVLF); this list and the list definitions after it were dropped"));
                    return None;
                }
                levels.push(Level::read(&mut tail, i, fonts, index, warnings)?);
            }
            self.lists.insert(u32_at(h, 0)?, levels);
        }
        let b = doc.part(74)?;
        let n = u32_at(b, 0)? as usize;
        if n > 4096 {
            return None;
        }
        let mut tail = b.get(4 + 16 * n..)?;
        let entries = b[4..4 + 16 * n].as_chunks::<16>().0.iter();
        self.overrides = entries
            .clone()
            .map(|h| Override {
                lsid: u32_at(h, 0).unwrap(),
                levels: vec![],
            })
            .collect();
        for (h, o) in entries.zip(&mut self.overrides) {
            tail = tail.get(4..)?;
            for _ in 0..h[12] {
                let flags = *tail.get(4)?;
                let idx = (flags & 15) as usize;
                let start = if flags & 16 != 0 {
                    u32_at(tail, 0)
                } else {
                    None
                };
                tail = tail.get(8..)?;
                let lvl = if flags & 32 != 0 {
                    Some(Level::read(
                        &mut tail,
                        idx,
                        fonts,
                        self.lists.len(),
                        warnings,
                    )?)
                } else {
                    None
                };
                o.levels.push((idx, start, lvl));
            }
        }
        Some(())
    }
    pub fn apply(
        &mut self,
        f: &mut Value,
        grp: &[u8],
        warnings: &mut Vec<String>,
    ) -> Option<Value> {
        let id = f["listId"].as_u64()? as usize;
        let Some(item) = self.overrides.get(id.checked_sub(1)?) else {
            warnings.push(format!("a paragraph references a list (ilfo {id}) that is missing; list formatting was omitted"));
            return None;
        };
        let list = self.lists.get(&item.lsid)?;
        let idx = f["listLevel"].as_u64().unwrap_or_default().min(8) as usize;
        let level = item
            .levels
            .iter()
            .find(|e| e.0 == idx)
            .and_then(|e| e.2.as_ref())
            .or_else(|| list.get(idx));
        if let Some(level) = level {
            let direct = sprms(grp).ok()?;
            for (k, ops) in [
                ("indentLeft", [0x845e, 0x840f]),
                ("indentRight", [0x845d, 0x840e]),
                ("indentFirstLine", [0x8460, 0x8411]),
            ] {
                if !level.indent[k].is_null() && !direct.iter().any(|(op, _)| ops.contains(op)) {
                    f[k] = level.indent[k].clone();
                }
            }
        }
        if !self.used.contains(&id) {
            self.used.push(id)
        }
        let kind = if level.is_some_and(|l| l.bullet) {
            "bullet"
        } else {
            "ordered"
        };
        Some(json!({"numId":(100+id).to_string(),"ilvl":idx,"kind":kind}))
    }
    pub fn xml(&self, base: &str) -> String {
        let mut seen = HashMap::new();
        let mut defs = String::new();
        let mut nums = String::new();
        for &id in &self.used {
            let o = &self.overrides[id - 1];
            let next = seen.len() + 10;
            let num=seen.entry(o.lsid).or_insert_with(||{
 write!(defs,r#"<w:abstractNum w:abstractNumId="{next}"><w:multiLevelType w:val="hybridMultilevel"/>"#).unwrap();
 for lvl in &self.lists[&o.lsid]{defs.push_str(&lvl.xml)}
 defs.push_str("</w:abstractNum>");next
 });
            write!(
                nums,
                r#"<w:num w:numId="{}"><w:abstractNumId w:val="{num}"/>"#,
                100 + id
            )
            .unwrap();
            for (i, start, level) in &o.levels {
                write!(nums, r#"<w:lvlOverride w:ilvl="{i}">"#).unwrap();
                if let Some(n) = start {
                    write!(nums, r#"<w:startOverride w:val="{n}"/>"#).unwrap();
                }
                if let Some(l) = level {
                    nums.push_str(&l.xml);
                }
                nums.push_str("</w:lvlOverride>");
            }
            nums.push_str("</w:num>");
        }
        base.replacen("<w:num ", &format!("{defs}<w:num "), 1)
            .replace("</w:numbering>", &format!("{nums}</w:numbering>"))
    }
}
