use crate::{Converted, DECL, Doc, Mapper, Result, W, escape, format::Formats, sections, settings};
use docx_engine::{
    blank::blank_docx_package,
    generate::{
        paragraph::{GenerateContext, generate_paragraph_xml},
        rpr::merge_r_pr_model,
    },
    model::MapEntries,
    xml_tag::{TagName, find_start_tag, xml_segments},
};
use serde_json::{Value, json};
use std::fmt::Write;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TYPES: &str = "[Content_Types].xml";
const RELS: &str = "word/_rels/document.xml.rels";
const MAIN: &str = "word/document.xml";
const STYLES: &str = "word/styles.xml";
fn namespaces() -> String {
    format!(
        r#"xmlns:w="{W}" xmlns:r="{REL}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#
    )
}
#[derive(Default)]
struct Writer {
    pictures: std::collections::BTreeSet<usize>,
    shapes: Vec<crate::drawings::Drawing>,
    warnings: Vec<String>,
    drawing_id: usize,
    header: bool,
    header_rels: String,
    header_next: usize,

    marks: crate::annotations::Marks,
    note_style: Option<String>,
    fields: Vec<crate::fields::Field>,
    lists: crate::lists::Lists,
    media: Vec<(String, Vec<u8>)>,
    defaults: String,

    rels: String,
    types: String,
    languages: settings::Languages,
    has_tables: bool,
    media_budget: usize,
    remaining_paragraphs: usize,
    next: usize,
}
impl Writer {
    fn image(&mut self, pic: crate::images::Picture, id: usize) -> Result<String> {
        self.media_budget = self
            .media_budget
            .checked_sub(pic.bytes.len())
            .ok_or("limits_exceeded")?;
        let ext = pic.ext;
        let mime = match ext {
            "wmf" => "x-wmf",
            "emf" => "x-emf",
            _ => ext,
        };
        let name = format!("media/image{}.{ext}", self.media.len() + 1);
        if !self.defaults.contains(&format!("Extension=\"{ext}\"")) {
            write!(
                self.defaults,
                r#"<Default Extension="{ext}" ContentType="image/{mime}"/>"#
            )
            .unwrap();
        }

        let (rels, next) = if self.header {
            (&mut self.header_rels, &mut self.header_next)
        } else {
            (&mut self.rels, &mut self.next)
        };
        write!(
            rels,
            r#"<Relationship Id="rId{next}" Type="{REL}/image" Target="{name}"/>"#
        )
        .unwrap();
        let drawing = pic.xml(id, *next);
        *next += 1;
        self.media.push((format!("word/{name}"), pic.bytes));
        Ok(drawing)
    }

    fn part(&mut self, kind: &str, name: &str) {
        write!(self.types,r#"<Override PartName="/word/{name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#).unwrap();
        write!(
            self.rels,
            r#"<Relationship Id="rId{}" Type="{REL}/{kind}" Target="{name}"/>"#,
            self.next
        )
        .unwrap();
        self.next += 1;
    }
    fn paragraph(
        &mut self,
        fmt: &Formats,
        start: usize,
        end: usize,
        body: bool,
        section: &str,
    ) -> Result<String> {
        self.remaining_paragraphs = self
            .remaining_paragraphs
            .checked_sub(1)
            .ok_or("limits_exceeded")?;
        if start > end || end > fmt.doc.raw.len() {
            return Err("corrupt");
        }
        let pap = fmt.para_at(start);
        let f = fmt.paragraph(pap)?;
        let mut runs: Vec<Value> = vec![];
        let mut mapper = Mapper::default();
        let mut leading = String::new();
        let mut inserts = vec![];
        // Select a marker absent from the paragraph before inserting runs
        // that the general-purpose DOCX paragraph model cannot represent.
        let marker = crate::fields::marker(&fmt.doc.raw[start..end]);
        let mut anchored = vec![];
        let mut pending = vec![];
        for shape in std::mem::take(&mut self.shapes) {
            if shape.cp >= start && shape.cp <= end {
                anchored.push(shape)
            } else {
                pending.push(shape)
            }
        }
        for mut shape in anchored {
            self.drawing_id += 1;
            let id = self.drawing_id;
            let graphic = if let Some(pic) = shape.image.take() {
                let inline = self.image(pic, id)?;
                inline
                    .split_once("<wp:docPr")
                    .map(|(_, tail)| {
                        format!(
                            "<wp:docPr{}",
                            tail.trim_end_matches("</wp:inline></w:drawing></w:r>")
                        )
                    })
                    .unwrap_or_default()
            } else if let Some((a, b)) = shape.story {
                let content = if a == b {
                    "<w:p/>".into()
                } else {
                    self.story(fmt, a, b, false, &[])?
                };
                shape.textbox(id, content)
            } else {
                continue;
            };
            leading.push_str(&shape.xml(id, graphic, self.header));
        }
        self.shapes = pending;
        let mut pics = std::collections::BTreeMap::new();
        let pictures: Vec<_> = self.pictures.range(start..end).copied().collect();
        for cp in pictures {
            if let Some(pic) = crate::images::inline(fmt, cp, &mut self.warnings)? {
                self.drawing_id += 1;
                pics.insert(cp, self.image(pic, self.drawing_id)?);
            }
        }
        let mut live = vec![];
        let fields: Vec<_> = self
            .fields
            .iter()
            .filter(|f| f.start < end && f.end > start)
            .collect();
        let mut cp = start;
        loop {
            if let Some(pic) = pics.remove(&cp) {
                runs.push(json!({"text":format!("{marker}object{};",inserts.len())}));
                inserts.push(pic);
                cp += 1;
                continue;
            }
            if let Some(xml) = self.marks.get(&cp) {
                runs.push(json!({"text":format!("{marker}object{};",inserts.len())}));
                let mut event = xml.clone();
                if event.contains("noteRef")
                    && let Some(r) = fmt.chars.iter().find(|r| r.start <= cp && cp < r.end)
                {
                    let mut style = fmt.character(pap.istd, r.grp)?;
                    clean(&mut style);
                    style["text"] = json!("");
                    let props = merge_r_pr_model(
                        "",
                        &serde_json::from_value(style).map_err(|_| "corrupt")?,
                        false,
                    )
                    .map_err(|_| "corrupt")?;
                    let inner = props
                        .trim_start_matches("<w:rPr>")
                        .trim_end_matches("</w:rPr>");
                    event = event.replace("</w:rPr>", &format!("{inner}</w:rPr>"));
                }
                inserts.push(event);
                if xml.contains("noteRef") && cp < end {
                    cp += 1;
                    continue;
                }
            }
            if cp >= end {
                break;
            }
            let idx = fmt.chars.partition_point(|r| r.start <= cp);
            let run = fmt.chars[..idx].last().filter(|r| r.end > cp);
            let next = run
                .map(|r| r.end)
                .or_else(|| fmt.chars.get(idx).map(|r| r.start))
                .unwrap_or(end)
                .min(end);
            let next = fields
                .iter()
                .flat_map(|f| [f.start, f.end])
                .filter(|p| *p > cp)
                .min()
                .unwrap_or(next)
                .min(next);
            let next = pics.keys().next().copied().unwrap_or(next).min(next);
            let next = self
                .marks
                .range(cp + 1..next)
                .next()
                .map_or(next, |(k, _)| *k);
            let mut text = mapper.map(&fmt.doc.raw[cp..next]);
            let next = if fields
                .iter()
                .any(|f| f.start == cp && cp == f.end && f.live.is_some())
            {
                text.clear();
                cp + 1
            } else {
                next
            };
            if !text.is_empty()
                || fields
                    .iter()
                    .any(|f| f.start == cp && cp == f.end && f.live.is_some())
            {
                let mut ch = fmt.character(pap.istd, run.map_or(&[], |r| r.grp))?;
                if let Some(field) = fields
                    .iter()
                    .find(|f| f.start <= cp && (cp < f.end || cp == f.start && f.start == f.end))
                {
                    if body && let Some(link) = &field.link {
                        if link["plain"] == true {
                            ch = crate::format::plain_link(ch);
                        }
                        ch["link"] = link.clone();
                    }
                    if let Some(inst) = &field.live {
                        ch["live"] = json!(live.len());
                        text = format!("{marker}field{};{text}", live.len());
                        live.push(inst.clone());
                    }
                }
                if let Some(prev) = runs.last_mut().filter(|p| p["formatting"] == ch) {
                    if let Value::String(old) = &mut prev["text"] {
                        old.push_str(&text);
                    }
                } else {
                    ch["formatting"] = ch.clone();
                    ch["text"] = json!(text);
                    runs.push(ch);
                }
            }
            cp = next;
        }
        let mut block = json!({"type":"paragraph","runs":runs,"format":f});
        if let Some(style) = &self.note_style {
            block["styleId"] = json!(style);
        }
        if body
            && let Some(list) = self
                .lists
                .apply(&mut block["format"], pap.grp, &mut self.warnings)
        {
            block["type"] = json!("listItem");
            block["list"] = list;
        }
        if body {
            self.has_tables |= f["inTable"] == true || f["rowEnd"] == true;
            self.languages.record(&runs);
        }
        for r in block["runs"].as_array_mut().unwrap() {
            clean(r);
        }
        for k in ["listId", "listLevel", "inTable", "rowEnd", "logical"] {
            block["format"].as_object_mut().unwrap().remove(k);
        }
        let typed = serde_json::from_value(block.take()).map_err(|_| "corrupt")?;
        let mut link = |url: &str| {
            let id = format!("rId{}", self.next);
            self.next += 1;
            write!(self.rels,r#"<Relationship Id="{id}" Type="{REL}/hyperlink" Target="{}" TargetMode="External"/>"#,escape(url)).unwrap();
            id
        };
        let mut ctx = GenerateContext {
            heading_style_ids: &MapEntries(vec![]),
            list_paragraph_style_id: None,
            allocate_hyperlink_rel: &mut link,
            allocate_bookmark_id: None,
            allocate_revision_id: None,
            part: None,
        };
        let mut xml = generate_paragraph_xml(&typed, &mut ctx).map_err(|_| "corrupt")?;
        crate::fields::expand(&mut xml, &live, &marker);
        for (i, run) in inserts.iter().enumerate() {
            xml = xml.replacen(
                &format!(r#"<w:r><w:t xml:space="preserve">{marker}object{i};</w:t></w:r>"#),
                run,
                1,
            );
        }
        let mut props = String::new();
        if let Some(r) = fmt.chars.iter().find(|r| r.start <= end && end < r.end) {
            let mut mark = fmt.character(pap.istd, r.grp)?;
            mark["text"] = json!("");
            clean(&mut mark);
            let mark = serde_json::from_value(mark).map_err(|_| "corrupt")?;
            props = merge_r_pr_model("", &mark, false).map_err(|_| "corrupt")?;
        }
        if f["inTable"] != true {
            props.push_str(&crate::tables::position(pap.grp, false));
        }
        props.push_str(section);
        if !props.is_empty() {
            if let Some(i) = xml.find("</w:pPr>") {
                xml.insert_str(i, &props);
            } else if xml == "<w:p/>" {
                xml = format!("<w:p><w:pPr>{props}</w:pPr></w:p>");
            } else if let Some(i) = xml.find('>') {
                xml.insert_str(i + 1, &format!("<w:pPr>{props}</w:pPr>"));
            }
        }
        if !leading.is_empty() {
            insert_leading(&mut xml, &leading);
        }
        Ok(xml)
    }
    fn story(
        &mut self,
        fmt: &Formats,
        start: usize,
        end: usize,
        body: bool,
        sections: &[sections::Section],
    ) -> Result<String> {
        if start > end || end > fmt.doc.raw.len() {
            return Err("corrupt");
        }
        let mut out = String::new();
        let mut pos = start;
        loop {
            let mut table_warnings = vec![];
            let table = crate::tables::read(fmt, pos, end, &mut table_warnings, |a, b| {
                self.paragraph(fmt, a, b, body, "")
            })?;
            self.warnings.extend(table_warnings);
            if let Some((table, next)) = table {
                out.push_str(&table);
                pos = next;
                if pos >= end {
                    out.push_str("<w:p/>");
                    break;
                }
                continue;
            }
            let stop = fmt.doc.raw[pos..end]
                .iter()
                .position(|&u| u == 13)
                .map_or(end, |i| pos + i);
            let section = sections
                .iter()
                .find(|s| s.end == stop + 1)
                .map_or("", |s| &s.xml);
            out.push_str(&self.paragraph(fmt, pos, stop, body, section)?);
            if stop + 1 >= end {
                break;
            }
            pos = stop + 1;
        }
        Ok(out)
    }
}
/// Convert a binary DOC to a DOCX package. The host supplies Unix milliseconds
/// for the DOCX metadata. A ZIP passed under a DOC name is returned unchanged.
pub fn convert(bytes: &[u8], now_ms: f64) -> Result<Converted> {
    if bytes.len() > 4 && bytes.starts_with(b"PK\x03\x04") {
        return Ok(Converted {
            docx: bytes.to_vec(),
            warnings: vec!["the file is already Office Open XML; it was kept as is".into()],
        });
    }
    let doc = Doc::open(bytes)?;
    let mut warnings = vec![];
    let (fonts, font_xml) = settings::fonts(&doc, &mut warnings);
    let fmt = Formats::new(&doc, &fonts)?;
    fmt.warnings(&mut warnings)?;
    let mut sections = sections::sections(&doc)?;
    let stories = sections::headers(&doc, &mut sections, &mut warnings)?;
    let mut writer = Writer {
        pictures: crate::images::positions(&doc.raw),
        shapes: crate::drawings::parse(&doc, &mut warnings)?,
        media_budget: crate::MEDIA_BUDGET,
        remaining_paragraphs: 1 << 20,
        fields: crate::fields::parse(&doc.raw, &mut Vec::new()),
        lists: crate::lists::Lists::parse(&doc, &fonts, &mut warnings),
        next: 3,
        ..Default::default()
    };
    let _ = crate::fields::parse(&doc.raw[..doc.ccp[3]], &mut warnings);
    if doc.ccp[5] > 0 && doc.pair(11).1 == 0 {
        warnings.push("headers are not converted yet; their text is omitted".into());
    }
    for (i, name) in ["body", "header"].iter().enumerate() {
        if doc.ccp[9 + i] > 0 && doc.pair(56 + 2 * i).1 == 0 {
            warnings.push(format!("the document declares {name} text box text but has no text box table; those text boxes are omitted"));
        }
    }
    if doc.ccp[7] > 0 && (doc.pair(4).1 == 0 || doc.pair(5).1 == 0) {
        warnings.push(
            "the document declares comment text but has no comment table; comments are omitted"
                .into(),
        );
    }
    if doc.pair(1).1 == 0
        && (fmt.paras.iter().any(|r| r.istd != 0)
            || fmt.chars.iter().any(|r| {
                crate::sprms(r.grp).is_ok_and(|ops| {
                    ops.iter()
                        .any(|(op, b)| *op == 0x4a30 && crate::u16_at(b, 0) != Some(0))
                })
            }))
    {
        warnings.push("paragraph and character styles are not resolved yet (stage 3b); the text is imported with direct formatting only".into());
    }
    if doc.data.is_empty()
        && fmt.paras.iter().any(|r| {
            crate::sprms(r.grp)
                .is_ok_and(|ops| ops.iter().any(|(op, _)| matches!(*op, 0x6645 | 0x6646)))
        })
    {
        warnings.push("a paragraph stores extra properties in the Data stream, which this file does not have; they were ignored".into());
    }
    let mut parts = crate::annotations::notes(&doc, &mut writer.marks, &mut warnings)?;
    let kinds = parts.iter().map(|p| p.kind).collect::<Vec<_>>();
    let note_styles = parts.iter().map(|p| p.style.as_str()).collect::<String>();
    parts.extend(crate::annotations::comments(
        &doc,
        &mut writer.marks,
        &mut warnings,
    )?);
    let even = sections.iter().any(|s| s.xml.contains("w:type=\"even\""));
    let mut zip = blank_docx_package(&Default::default(), now_ms).map_err(|_| "corrupt")?;
    let read = |name: &str| {
        zip.text(name)
            .ok()
            .flatten()
            .map(String::from)
            .ok_or("corrupt")
    };
    let mut main = read(MAIN)?;
    let styles = read(STYLES)?;
    let numbering = read("word/numbering.xml")?;
    let types = read(TYPES)?;
    let rels = read(RELS)?;
    for story in &stories {
        writer.part(story.kind, &story.name);
    }
    if let Some(last) = sections.pop() {
        let at = main.rfind("<w:sectPr>").ok_or("corrupt")?;
        let end = main.find("</w:sectPr>").ok_or("corrupt")? + 11;
        main.replace_range(at..end, &last.xml);
    }
    let comment_id = parts.iter().any(|p| p.kind == "comment").then(|| {
        let id = writer.next;
        writer.next += 1;
        id
    });
    let body = writer.story(&fmt, 0, doc.ccp[3], true, &sections)?;
    if body.contains("<wps:") {
        main = main.replacen(
            "<w:document ",
            &format!(r#"<w:document xmlns:wps="{}" "#, crate::drawings::WPS),
            1,
        );
    }
    if !body.contains("<w:tbl>") && writer.has_tables {
        warnings.push(
            "tables are flattened to paragraphs (stage 3a); cell structure is not preserved".into(),
        );
    }
    zip.set_file(MAIN, main.replacen("<w:p/>", &body, 1).into_bytes());
    for story in stories {
        let tag = if story.kind == "header" { "hdr" } else { "ftr" };
        writer.header = true;
        writer.header_next = 1;
        let xml = writer.story(&fmt, story.start, story.end, false, &[])?;
        writer.header = false;
        if !writer.header_rels.is_empty() {
            let rels = std::mem::take(&mut writer.header_rels);
            zip.set_file(format!("word/_rels/{}.rels",story.name),format!(r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#).into_bytes());
        }
        zip.set_file(
            format!("word/{}", story.name),
            format!("{DECL}<w:{tag} {}>{xml}</w:{tag}>", namespaces()).into_bytes(),
        );
    }
    for part in parts {
        let kind = part.kind;
        let name = format!("{kind}s.xml");
        let next = writer.next;
        if kind == "comment" {
            writer.next = comment_id.unwrap();
        }
        writer.part(&format!("{kind}s"), &name);
        if kind == "comment" {
            writer.next = next;
        }
        writer.note_style = match kind {
            "footnote" => Some("FootnoteText".into()),
            "endnote" => Some("EndnoteText".into()),
            _ => None,
        };
        let mut content = format!("{DECL}<w:{kind}s {}>{}", namespaces(), part.separators);
        for entry in part.entries {
            let mut xml = writer.story(&fmt, entry.start, entry.end, false, &[])?;
            if !entry.prefix.is_empty() {
                insert_leading(&mut xml, &entry.prefix);
            }
            write!(content, "<w:{kind} {}>{xml}</w:{kind}>", entry.attrs).unwrap();
        }
        write!(content, "</w:{kind}s>").unwrap();
        zip.set_file(format!("word/{name}"), content.into_bytes());
    }
    zip.set_file(
        STYLES,
        settings::styles(styles, &writer.languages, &note_styles).into_bytes(),
    );
    zip.set_file(
        "word/numbering.xml",
        writer.lists.xml(&numbering).into_bytes(),
    );
    writer.part("settings", "settings.xml");
    zip.set_file(
        "word/settings.xml",
        settings::settings(&doc, even, &kinds).into_bytes(),
    );
    if !font_xml.is_empty() {
        writer.part("fontTable", "fontTable.xml");
        zip.set_file("word/fontTable.xml", font_xml.into_bytes());
    }
    for (name, bytes) in writer.media {
        zip.set_file(name, bytes);
    }
    if let Some(at) = writer
        .types
        .find("<Override PartName=\"/word/comments.xml\"")
        && let Some(n) = writer.types[at..].find("/>")
    {
        let last = writer.types.drain(at..at + n + 2).collect::<String>();
        writer.types.push_str(&last);
    }
    let types = types.replacen("<Override", &format!("{}<Override", writer.defaults), 1);
    zip.set_file(
        TYPES,
        types
            .replace("</Types>", &format!("{}</Types>", writer.types))
            .into_bytes(),
    );
    zip.set_file(
        RELS,
        rels.replace(
            "</Relationships>",
            &format!("{}</Relationships>", writer.rels),
        )
        .into_bytes(),
    );
    warnings.extend(writer.warnings);
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|s| seen.insert(s.clone()));
    Ok(Converted {
        docx: ooxml_pkg::write::generate(&zip, now_ms).map_err(|_| "corrupt")?,
        warnings,
    })
}
fn clean(v: &mut Value) {
    for k in [
        "live",
        "formatting",
        "languageId",
        "eastAsianLanguageId",
        "ascii",
        "east",
        "cs",
        "hAnsi",
        "rgb",
        "smallCaps",
        "capsAll",
        "shadow",
        "outline",
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
}
fn insert_leading(xml: &mut String, run: &str) {
    let Some(p) = find_start_tag(xml, TagName::Exact("w:p"), 0).filter(|p| p.start == 0) else {
        xml.insert_str(0, &format!("<w:p>{run}</w:p>"));
        return;
    };
    if p.self_closing {
        xml.replace_range(p.end - "/>".len()..p.end, &format!(">{run}</w:p>"));
        return;
    }
    // Only the first child of this paragraph can be its properties.
    let mut at = p.end;
    let content = &xml[at..];
    if content.starts_with("<w:pPr") {
        let first = content
            .split_once("</w:p>")
            .map_or(content, |(first, _)| first);
        if let Some(props) = xml_segments(first, "w:pPr", 0, first.len()).first()
            && props.start == 0
        {
            at += props.end;
        }
    }
    xml.insert_str(at, run);
}

#[cfg(test)]
mod tests {
    use super::*;
    use docx_engine::parse::{drawings::host::NoHost, parse_docx};

    const TABLE: &str = "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    const RUN: &str = "<w:r><w:annotationRef/></w:r>";
    const PROPS: &str = "<w:pPr><w:keepNext/></w:pPr>";

    #[test]
    fn table_first_notes_and_comments_round_trip() {
        let mut zip = blank_docx_package(&Default::default(), 0.0).unwrap();
        for (kind, mark) in [
            ("footnote", "footnoteRef"),
            ("endnote", "endnoteRef"),
            ("comment", "annotationRef"),
        ] {
            let run = format!("<w:r><w:{mark}/></w:r>");
            let mut story = format!("{TABLE}<w:p><w:r><w:t>tail</w:t></w:r></w:p>");
            let original = story.clone();
            insert_leading(&mut story, &run);
            assert_eq!(story, format!("<w:p>{run}</w:p>{original}"));
            let author = if kind == "comment" {
                r#" w:author="Editor""#
            } else {
                ""
            };
            let xml = format!(
                r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:id="1"{author}>{story}</w:{kind}></w:{kind}s>"#
            );
            zip.set_file(format!("word/{kind}s.xml"), xml.into_bytes());
        }
        let bytes = ooxml_pkg::write::generate(&zip, 0.0).unwrap();
        let doc = parse_docx(&bytes, &NoHost).unwrap();
        for notes in [&doc.footnotes, &doc.endnotes] {
            assert_eq!(notes.len(), 1);
            assert!(notes[0].no_ref_mark.is_none());
            assert!(notes[0].text.ends_with("tail"));
        }
        assert_eq!(doc.comments.len(), 1);
        assert!(doc.comments[0].text.ends_with("tail"));
    }

    #[test]
    fn leading_run_preserves_paragraph_attributes_and_properties() {
        let open = r#"<w:p w:rsidR="12345678">"#;
        for props in ["", PROPS, "<w:pPr/>"] {
            let mut story = format!("{open}{props}<w:r/></w:p>");
            insert_leading(&mut story, RUN);
            assert_eq!(story, format!("{open}{props}{RUN}<w:r/></w:p>"));
        }
    }

    #[test]
    fn leading_run_ignores_properties_in_later_blocks() {
        let table = TABLE.replace("<w:p>", &format!("<w:p>{PROPS}"));
        let mut story = table.clone();
        insert_leading(&mut story, RUN);
        assert_eq!(story, format!("<w:p>{RUN}</w:p>{table}"));

        for tail in [table, format!("<w:p>{PROPS}</w:p>")] {
            let mut story = format!("<w:p><w:r/></w:p>{tail}");
            insert_leading(&mut story, RUN);
            assert_eq!(story, format!("<w:p>{RUN}<w:r/></w:p>{tail}"));
        }
    }

    #[test]
    fn leading_run_handles_empty_stories_and_paragraphs() {
        for first in ["", "<w:p/>"] {
            let mut story = first.to_owned();
            insert_leading(&mut story, RUN);
            assert_eq!(story, format!("<w:p>{RUN}</w:p>"));
        }
        let mut story = format!(r#"<w:p w:rsidR="12345678"/>{TABLE}"#);
        insert_leading(&mut story, RUN);
        assert_eq!(
            story,
            format!(r#"<w:p w:rsidR="12345678">{RUN}</w:p>{TABLE}"#)
        );
    }
}
