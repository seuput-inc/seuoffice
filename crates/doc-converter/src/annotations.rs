//! Notes and comments. The reference tables use main-story CPs while each
//! text table is relative to its own story.
use crate::{Doc, Result, escape, u16_at, u32_at};
use std::{collections::BTreeMap, fmt::Write};
pub struct Entry {
    pub attrs: String,
    pub start: usize,
    pub end: usize,
    pub prefix: String,
}
pub struct Part {
    pub kind: &'static str,
    pub entries: Vec<Entry>,
    pub style: String,
    pub separators: String,
}
pub type Marks = BTreeMap<usize, String>;
fn cp(b: &[u8], i: usize) -> usize {
    u32_at(b, i * 4).unwrap_or_default() as usize
}
fn range(d: &Doc, b: &[u8], i: usize, base: usize, length: usize) -> (usize, usize) {
    let start = base + cp(b, i).min(length);
    let mut end = base + cp(b, i + 1).min(length);
    if end > start && d.raw[end - 1] == 13 {
        end -= 1
    }
    (start, end)
}
pub fn notes(doc: &Doc, marks: &mut Marks, warnings: &mut Vec<String>) -> Result<Vec<Part>> {
    let mut out = vec![];
    for (kind, name, index, len) in [
        ("footnote", "Footnote", 2, 4),
        ("endnote", "Endnote", 46, 8),
    ] {
        let refs = doc.part(index).ok_or("bad_note")?;
        let txt = doc.part(index + 1).ok_or("bad_note")?;
        let length = doc.ccp[len];
        if refs.is_empty() || txt.is_empty() {
            if length > 0 {
                let missing = if txt.is_empty() { "text" } else { "reference" };
                warnings.push(format!("the document declares {kind} text but has no {kind} {missing} table; {kind}s are omitted"));
            }
            continue;
        }
        let n = refs.len() / 6;
        let base = [3, 4, 5, 7]
            .into_iter()
            .filter(|&i| i < len)
            .fold(0usize, |a, i| a.saturating_add(doc.ccp[i]));
        if n == 0
            || refs.len() % 6 != 4
            || txt.len() != 4 * (n + 2)
            || base.saturating_add(length) > doc.raw.len()
            || (0..n).any(|i| cp(refs, i) > cp(refs, i + 1))
            || (0..=n).any(|i| cp(txt, i) > cp(txt, i + 1))
        {
            return Err("bad_note");
        }
        let mut entries = vec![];
        for i in 0..n {
            let id = i + 1;
            let pos = cp(refs, i);
            let custom = u16_at(refs, 4 * (n + 1) + 2 * i) == Some(0);
            let (start, end) = range(doc, txt, i, base, length);
            let rpr = format!(r#"<w:rPr><w:rStyle w:val="{name}Reference"/></w:rPr>"#);
            if pos < doc.ccp[3] {
                let xml = if custom {
                    let ch = escape(&String::from_utf16_lossy(&doc.raw[pos..=pos]));
                    format!(
                        r#"<w:r><w:{kind}Reference w:customMarkFollows="1" w:id="{id}"/><w:t xml:space="preserve">{ch}</w:t></w:r>"#
                    )
                } else {
                    format!(r#"<w:r>{rpr}<w:{kind}Reference w:id="{id}"/></w:r>"#)
                };
                marks.insert(pos, xml);
            } else {
                warnings.push(format!("{kind} {id} is referenced outside the main document; the reference mark was omitted"));
            }
            let mut prefix = String::new();
            if !custom {
                let xml = format!("<w:r>{rpr}<w:{kind}Ref/></w:r>");
                if let Some(j) = doc.raw[start..end].iter().position(|&u| u == 2) {
                    marks.insert(start + j, xml);
                } else {
                    prefix = xml;
                }
            }
            entries.push(Entry {
                attrs: format!(r#"w:id="{id}""#),
                start,
                end,
                prefix,
            });
        }
        let mut separators = String::new();
        for (id, tag) in [(-1, "separator"), (0, "continuationSeparator")] {
            write!(separators,r#"<w:{kind} w:type="{tag}" w:id="{id}"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:{tag}/></w:r></w:p></w:{kind}>"#).unwrap();
        }
        let style = format!(
            r#"<w:style w:type="paragraph" w:styleId="{name}Text"><w:name w:val="{kind} text"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:style><w:style w:type="character" w:styleId="{name}Reference"><w:name w:val="{kind} reference"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>"#
        );
        out.push(Part {
            kind,
            entries,
            style,
            separators,
        });
    }
    Ok(out)
}
fn utf(b: &[u8]) -> String {
    String::from_utf16_lossy(
        &b.as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16_at(c, 0).unwrap())
            .collect::<Vec<_>>(),
    )
}
fn strings(b: &[u8]) -> Vec<(String, Option<u32>)> {
    let ext = u16_at(b, 0) == Some(65535);
    let mut i = if ext { 2 } else { 0 };
    let count = u16_at(b, i).unwrap_or_default();
    let extra = u16_at(b, i + 2).unwrap_or_default() as usize;
    i += 4;
    let mut out = vec![];
    for _ in 0..count {
        let Some(n) = b.get(i) else { break };
        let size = if ext {
            u16_at(b, i).unwrap_or_default() as usize * 2
        } else {
            *n as usize
        };
        i += if ext { 2 } else { 1 };
        let Some(bytes) = b.get(i..i + size) else {
            break;
        };
        i += size;
        let tag = if extra >= 6 { u32_at(b, i + 2) } else { None };
        i += extra;
        out.push((
            if ext {
                utf(bytes)
            } else {
                bytes.iter().map(|&x| char::from(x)).collect()
            },
            tag,
        ));
    }
    out
}
pub fn comments(doc: &Doc, marks: &mut Marks, warnings: &mut Vec<String>) -> Result<Option<Part>> {
    let part = |i| doc.part(i).ok_or("bad_atn");
    let refs = part(4)?;
    let txt = part(5)?;
    if refs.is_empty() || txt.is_empty() {
        return Ok(None);
    }
    let n = refs.len() / 34;
    let base = doc.ccp[3]
        .saturating_add(doc.ccp[4])
        .saturating_add(doc.ccp[5]);
    if refs.len() % 34 != 4
        || txt.len() != 4 * (n + 2)
        || base.saturating_add(doc.ccp[7]) > doc.raw.len()
        || (0..=n).any(|i| cp(txt, i) > cp(txt, i + 1))
    {
        return Err("bad_atn");
    }
    let authors = strings(part(51)?);
    let tags = strings(part(37)?);
    let begin = part(42)?;
    let finish = part(43)?;
    let dates = part(112)?;
    let mut entries = vec![];
    for i in 0..n {
        let pos = cp(refs, i);
        if pos >= doc.ccp[3] {
            continue;
        }
        let b = &refs[4 * (n + 1) + 30 * i..];
        let tag = u32_at(b, 26).unwrap();
        let initials = escape(&utf(
            &b[2..2 + 2 * usize::from(u16_at(b, 0).unwrap().min(9))]
        ));
        let author = authors
            .get(u16_at(b, 20).unwrap() as usize)
            .map_or(String::new(), |a| escape(&a.0));
        let mut attrs = format!(r#"w:id="{i}" w:author="{author}""#);
        if dates.len() == 18 * n
            && let Some(dt) = u32_at(dates, i * 18)
        {
            let (min, hour, day, month, year) = (
                dt & 63,
                dt >> 6 & 31,
                dt >> 11 & 31,
                dt >> 16 & 15,
                1900 + (dt >> 20 & 511),
            );
            if min < 60 && hour < 24 && day > 0 && (1..=12).contains(&month) {
                write!(
                    attrs,
                    r#" w:date="{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:00Z""#
                )
                .unwrap();
            }
        }
        write!(attrs, r#" w:initials="{initials}""#).unwrap();
        let mut at = pos + 1;
        let index = if tags.is_empty() {
            Some(i)
        } else {
            tags.iter().position(|v| v.1 == Some(tag))
        };
        if tag != u32::MAX
            && let Some(j) = index
            && j < begin.len() / 8
            && let Some(k) = u16_at(begin, 4 * (begin.len() / 8 + 1 + j))
        {
            let a = cp(begin, j);
            let z = cp(finish, k as usize);
            if a < z && z <= doc.ccp[3] {
                write!(
                    marks.entry(a).or_default(),
                    r#"<w:commentRangeStart w:id="{i}"/>"#
                )
                .unwrap();
                write!(
                    marks.entry(z).or_default(),
                    r#"<w:commentRangeEnd w:id="{i}"/>"#
                )
                .unwrap();
                at = at.max(z);
            }
        }
        write!(marks.entry(at).or_default(),r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="{i}"/></w:r>"#).unwrap();
        let (start, end) = range(doc, txt, i, base, doc.ccp[7]);
        entries.push(Entry{attrs,start,end,prefix:r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/></w:r>"#.into()});
    }
    if entries.len() < n {
        warnings.push(format!("{} comment(s) anchored in headers, footers or footnotes are not converted yet; they were omitted",n-entries.len()));
    }
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(Part {
        kind: "comment",
        entries,
        style: String::new(),
        separators: String::new(),
    }))
}
