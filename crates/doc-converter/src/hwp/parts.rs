use super::*;
use crate::W;
use std::collections::BTreeSet;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

pub(super) fn font(name: &str) -> V {
    let s = name.trim().to_ascii_lowercase();
    let compact = s.split_whitespace().collect::<String>();
    let family = ["hci ", "hy-", "hy", "hancom "]
        .iter()
        .find_map(|p| s.strip_prefix(p))
        .unwrap_or(&s);
    let word = |keys: &str| {
        keys.split('|').any(|key| {
            family.strip_prefix(key).is_some_and(|tail| {
                !tail.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        })
    };
    let starts = |keys: &str| keys.split('|').any(|key| s.starts_with(key));
    let has = |keys: &str| keys.split('|').any(|key| compact.contains(key));
    let (cls, hangul) = if word("tulip|morning glory|hollyhock|centaurea")
        || starts("times new roman|cambria|georgia|garamond|book antiqua|palatino")
    {
        ("serif", false)
    } else if starts("courier new|consolas|lucida console") {
        ("mono", false)
    } else if word("poppy|acacia")
        || starts("arial|calibri|tahoma|verdana|helvetica|segoe ui|symbol|wingdings")
    {
        ("sans", false)
    } else if matches!(
        compact.as_str(),
        "돋움체"
            | "굴림체"
            | "바탕체"
            | "궁서체"
            | "새굴림체"
            | "dotumche"
            | "gulimche"
            | "batangche"
            | "gungsuhche"
    ) || has("코딩|coding|mono")
    {
        ("mono", true)
    } else if has(
        "고딕|돋움|굴림|헤드라인|그래픽|맑은|나눔스퀘어|나눔바른|페이퍼로지|프리텐다드|pretendard|gothic|dotum|gulim|malgun|sans|헤드|견출|엽서|목각|둥근|모음|체크|spoqa|돋음|튼튼",
    ) {
        ("sans", true)
    } else {
        (
            "serif",
            has("serif|myeongjo|myungjo|batang|mincho|gungsuh")
                || name.chars().any(|c| matches!(c,'가'..='힣'|'ㄱ'..='ㆎ')),
        )
    };
    json!({"name":name,"cls":cls,"hangul":hangul})
}

fn font_table(xml: &str) -> String {
    let mut names = BTreeSet::new();
    for slot in ["ascii", "hAnsi", "eastAsia"] {
        for s in xml.split(&format!("w:{slot}=\"")).skip(1) {
            if let Some((name, _)) = s.split_once('"')
                && !name.is_empty()
            {
                names.insert(name.replace("&amp;", "&").replace("&quot;", "\""));
            }
        }
    }
    let mut out = String::new();
    for name in names {
        let f = font(&name);
        let (family, pitch, panose) = match f["cls"].as_str() {
            Some("mono") => ("modern", "fixed", "020B0609000101010101"),
            Some("sans") => ("swiss", "variable", "020B0600000101010101"),
            _ => ("roman", "variable", "02030600000101010101"),
        };
        let charset = if f["hangul"] == true { "81" } else { "00" };
        out += &format!(
            r#"<w:font w:name="{}"><w:panose1 w:val="{panose}"/><w:charset w:val="{charset}"/><w:family w:val="{family}"/><w:pitch w:val="{pitch}"/></w:font>"#,
            escape(&name)
        )
    }
    out
}
fn add(zip: &mut Package, kind: &str, name: &str, xml: String) -> Result<String, String> {
    let rels_path = "word/_rels/document.xml.rels";
    let types_path = "[Content_Types].xml";
    let rels = zip.text(rels_path).ok().flatten().ok_or(BAD)?;
    let mut n = rels.matches("Id=\"rId").count() + 1;
    while rels.contains(&format!("Id=\"rId{n}\"")) {
        n += 1
    }
    let id = format!("rId{n}");
    let rels = rels.replace(
        "</Relationships>",
        &format!(
            r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{name}"/></Relationships>"#
        ),
    );
    let types=zip.text(types_path).ok().flatten().ok_or(BAD)?.replace("</Types>",&format!(r#"<Override PartName="/word/{name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/></Types>"#));
    zip.set_file(format!("word/{name}"), xml.into_bytes());
    zip.set_file(rels_path, rels.into_bytes());
    zip.set_file(types_path, types.into_bytes());
    Ok(id)
}

#[derive(Default)]
pub(super) struct Bands {
    pub first_done: bool,
    pub y: Option<i64>,
    blocks: [Option<(bool, String)>; 2],
    number: Option<(String, String, String)>,
    hide: bool,
    start: Option<i64>,
}
impl Context<'_> {
    pub(super) fn controls(&mut self, ctrl: &XNode) -> Result<(), String> {
        for n in ctrl.children() {
            match n.tag() {
                "hp:header" | "hp:footer" => {
                    let i = usize::from(n.tag() == "hp:footer");
                    let both = matches!(n.a("applyPageType"), "" | "BOTH");
                    if self.hf.blocks[i]
                        .as_ref()
                        .is_some_and(|(all, _)| *all || !both)
                    {
                        continue;
                    }
                    let cell = self.cell.take();
                    let xml = self.sublist(n, false)?.concat();
                    self.cell = cell;
                    let mut remaining = xml.as_str();
                    let mut body = String::new();
                    while let Some((before, after)) = remaining.split_once("<w:drawing>") {
                        let Some((start, _)) = before.rsplit_once("<w:r>") else {
                            break;
                        };
                        let Some((_, rest)) = after.split_once("</w:drawing></w:r>") else {
                            break;
                        };
                        body += start;
                        remaining = rest;
                    }
                    body += remaining;
                    self.hf.blocks[i] = Some((both, body))
                }
                "hp:pageNum" if self.hf.number.is_none() => {
                    self.hf.number = Some((
                        n.a("pos").into(),
                        n.a("formatType").into(),
                        n.a("sideChar").into(),
                    ))
                }
                "hp:pageHiding" if n.a("hidePageNum") == "1" && !self.hf.first_done => {
                    self.hf.hide = true
                }
                "hp:newNum" if n.a("numType") == "PAGE" && !self.hf.first_done => {
                    self.hf.start = Some(n.num("num", 1))
                }
                "hp:footNote" => self.dropped("footnotes"),
                "hp:endNote" => self.dropped("endnotes"),
                _ => (),
            }
        }
        Ok(())
    }
}

fn page(pos: &str, fmt: &str, side: &str, header: &header::Header<'_>) -> String {
    let align = if pos.contains("LEFT") {
        "left"
    } else if pos.contains("RIGHT") {
        "right"
    } else {
        "center"
    };
    let format = match fmt {
        "ROMAN_CAPITAL" => " \\* ROMAN",
        "ROMAN_SMALL" => " \\* roman",
        "LATIN_CAPITAL" => " \\* ALPHABETIC",
        "LATIN_SMALL" => " \\* alphabetic",
        _ => "",
    };
    let c = header.chars.get("0").unwrap_or(&V::Null);
    let size = c["sizeHalfPoints"].as_i64().unwrap_or(20);
    let fonts = c["font"]
        .as_str()
        .map(|face| {
            format!(
                r#"<w:rFonts w:ascii="{0}" w:eastAsia="{1}" w:hAnsi="{0}"/>"#,
                escape(c["fontAscii"].as_str().unwrap_or(face)),
                escape(face)
            )
        })
        .unwrap_or_default();
    let pr = format!(r#"<w:rPr>{fonts}<w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr>"#);
    let text = |s: &str| format!(r#"<w:r>{pr}<w:t xml:space="preserve">{s}</w:t></w:r>"#);
    let field = |kind: &str| format!(r#"<w:r>{pr}<w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let mut xml = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/><w:jc w:val="{align}"/></w:pPr>"#
    );
    let side = escape(side).replace("&quot;", "\"");
    if !side.is_empty() {
        xml += &text(&format!("{side} "))
    }
    xml += &field("begin");
    xml += &format!(
        r#"<w:r>{pr}<w:instrText xml:space="preserve"> PAGE{format} </w:instrText></w:r>"#
    );
    xml += &field("separate");
    xml += &text("1");
    xml += &field("end");
    if !side.is_empty() {
        xml += &text(&format!(" {side}"))
    }
    xml + "</w:p>"
}

impl Bands {
    pub fn write(&self, zip: &mut Package, header: &header::Header<'_>) -> Result<(), String> {
        let mut doc = zip
            .text("word/document.xml")
            .ok()
            .flatten()
            .ok_or(BAD)?
            .to_owned();
        let mut refs = String::new();
        let number = self.number.as_ref().filter(|(pos, _, _)| pos != "NONE");
        let first = self.hide && number.is_some();
        let mut present = [false; 2];
        for (part, typ) in [(1, "default"), (2, "first")] {
            if part == 2 && !first {
                break;
            }
            for (i, (kind, root)) in [("header", "hdr"), ("footer", "ftr")]
                .into_iter()
                .enumerate()
            {
                let mut body = self.blocks[i]
                    .as_ref()
                    .map_or_else(String::new, |(_, s)| s.clone());
                if part == 1
                    && let Some((pos, fmt, side)) = number
                    && pos.starts_with("TOP") == (i == 0)
                {
                    body += &page(pos, fmt, side, header)
                }
                if body.is_empty() {
                    if part == 1 || (!present[i] && i == 0) {
                        continue;
                    }
                    body += "<w:p/>"
                }
                present[i] = true;
                let xml =
                    format!(r#"{DECL}<w:{root} xmlns:w="{W}" xmlns:r="{REL}">{body}</w:{root}>"#);
                let id = add(zip, kind, &format!("{kind}{part}.xml"), xml)?;
                refs += &format!(r#"<w:{kind}Reference w:type="{typ}" r:id="{id}"/>"#)
            }
        }
        if let Some(at) = doc.find("<w:sectPr")
            && let Some(i) = doc[at..].find('>')
        {
            doc.insert_str(at + i + 1, &refs);
            if let Some(num) = self.start
                && let Some(m) = doc[at..].find("<w:pgMar ")
                && let Some(end) = doc[at + m..].find("/>")
            {
                doc.insert_str(
                    at + m + end + 2,
                    &format!(r#"<w:pgNumType w:start="{num}"/>"#),
                )
            }
            if first && let Some(end) = doc[at..].find("</w:sectPr>") {
                let i = ["textDirection", "bidi", "rtlGutter", "docGrid"]
                    .iter()
                    .filter_map(|s| doc[at..at + end].find(&format!("<w:{s}")))
                    .min()
                    .unwrap_or(end);
                doc.insert_str(at + i, "<w:titlePg/>")
            }
        }
        let entries = font_table(&doc);
        zip.set_file("word/document.xml", doc.into_bytes());
        if !entries.is_empty() {
            add(
                zip,
                "fontTable",
                "fontTable.xml",
                format!(r#"{DECL}<w:fonts xmlns:w="{W}">{entries}</w:fonts>"#),
            )?;
        }
        if let Some(styles) = zip.text("word/styles.xml").ok().flatten() {
            let next = styles.replacen(
                "</w:rPr></w:rPrDefault>",
                r#"<w:lang w:val="ko-KR" w:eastAsia="ko-KR"/></w:rPr></w:rPrDefault>"#,
                1,
            );
            zip.set_file("word/styles.xml", next.into_bytes())
        }
        add(
            zip,
            "settings",
            "settings.xml",
            format!(
                r#"{DECL}<w:settings xmlns:w="{W}"><w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/></w:compat></w:settings>"#
            ),
        )?;
        Ok(())
    }
}
