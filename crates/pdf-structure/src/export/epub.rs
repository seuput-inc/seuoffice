//! Assemble ordered EPUB entries. Binary entries reference host-owned buffers.
use super::*;
use sha2::{Digest, Sha256};
use std::fmt::Write;

const STYLE: &str = r#"body { margin: 0 4%; line-height: 1.5; }
figure { margin: 1em 0; text-align: center; }
figure img { max-width: 100%; height: auto; }
figure.page-image img { width: 100%; }
figcaption { font-size: 0.9em; }
table { border-collapse: collapse; margin: 1em 0; }
th, td { border: 1px solid; padding: 0.2em 0.4em; vertical-align: top; }
table.caption-below caption { caption-side: bottom; }
.math { margin: 1em 0; text-align: center; }
.translation { margin-top: 0.25em; }
aside.footnote { font-size: 0.9em; }
section.cover { text-align: center; }
section.cover img { max-width: 100%; max-height: 100vh; }
"#;
const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
<rootfiles>
<rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
</rootfiles>
</container>
"#;
const XHTML: &str = "application/xhtml+xml";
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c,'\t'|'\n'|'\r'|' '..='\u{fffd}'|'\u{10000}'..))
        .collect()
}
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in clean(text).chars() {
        if space(c) {
            gap = !out.is_empty();
        } else {
            if gap {
                out.push(' ')
            }
            out.push(c);
            gap = false;
        }
    }
    out
}
fn xml(text: &str) -> String {
    clean(text)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn attr(text: &str) -> String {
    xml(text)
        .replace('"', "&quot;")
        .replace('\t', "&#9;")
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
}
fn attrs(b: &V, extra: &str) -> String {
    let mut out = String::new();
    if let Some(tag) = b["lang"].as_str() {
        let l = attr(tag);
        out.push_str(&format!(r#" lang="{l}" xml:lang="{l}""#))
    }
    let mut classes = extra.to_string();
    if !s(b, "translationOf").is_empty() {
        if !classes.is_empty() {
            classes.push(' ')
        }
        classes.push_str("translation")
    }
    if !classes.is_empty() {
        out.push_str(&format!(r#" class="{classes}""#))
    }
    out
}
fn xhtml(title: &str, lang: &str, body: &str) -> String {
    let l = attr(lang);
    let title = xml(&plain(title));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{l}" xml:lang="{l}">
<head>
<meta charset="UTF-8"/>
<title>{title}</title>
<link rel="stylesheet" type="text/css" href="style.css"/>
</head>
<body>
{body}</body>
</html>
"#
    )
}

fn identifier(tree: &V, title: &str) -> Result<String, String> {
    let mut h = Sha256::new();
    h.update(format!(
        "{title}\n{}\n{}",
        s(tree, "variant"),
        s(tree, "rawTargetLanguage")
    ));
    for page in items(&tree["pages"]) {
        h.update(format!("\n{}:{}", page["page"], s(page, "fingerprint")))
    }
    let bytes = h.finalize();
    let mut id = "urn:uuid:".to_string();
    for (i, &b) in bytes.iter().take(16).enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            id.push('-')
        }
        let b = match i {
            6 => b & 15 | 80,
            8 => b & 63 | 128,
            _ => b,
        };
        write!(&mut id, "{b:02x}").map_err(|e| e.to_string())?;
    }
    Ok(id)
}

fn paired(b: &V, prev: Option<&V>) -> bool {
    b.get("translationOf").is_some() && prev.is_some_and(|p| p["id"] == b["translationOf"])
}

// A heading carries preceding page markers into the new chapter. With page
// splitting, consecutive markers still travel together to the next content.
struct Section<'a> {
    blocks: &'a [V],
    heading: Option<&'a V>,
}

fn chapters(blocks: &[V], pages: bool) -> Vec<Section<'_>> {
    let mut prev = None;
    let mut level = 3;
    for b in blocks {
        if b["kind"] == "pageBreak" {
            continue;
        }
        if b["kind"] == "heading" && !paired(b, prev) {
            level = level.min(number(b, "level"))
        }
        prev = Some(b)
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut after_content = 0;
    let mut opening = None;
    prev = None;
    for (i, b) in blocks.iter().enumerate() {
        if b["kind"] == "pageBreak" {
            continue;
        }
        let heading =
            level <= 2 && b["kind"] == "heading" && number(b, "level") == level && !paired(b, prev);
        if (heading || pages && after_content < i) && after_content > start {
            if let Some(ch) = blocks.get(start..after_content) {
                out.push(Section {
                    blocks: ch,
                    heading: opening.take(),
                })
            }
            start = after_content;
        }
        if heading {
            opening = Some(b)
        }
        prev = Some(b);
        after_content = i + 1;
    }
    if pages && after_content < blocks.len() && after_content > start {
        if let Some(ch) = blocks.get(start..after_content) {
            out.push(Section {
                blocks: ch,
                heading: opening.take(),
            })
        }
        start = after_content;
    }
    out.push(Section {
        blocks: blocks.get(start..).unwrap_or_default(),
        heading: opening,
    });
    out
}
fn chapter_id(i: usize) -> String {
    format!("chapter-{:03}", i + 1)
}

#[derive(Default)]
struct Book<'a> {
    pages: HashMap<usize, String>,
    page_list: Vec<usize>,
    markers: HashMap<usize, usize>,
    notes: HashMap<&'a str, &'a V>,
    images: Vec<(String, String, String, V)>,
    names: HashSet<String>,
    headings: Vec<(usize, String, String)>,
    sequence: usize,
}
impl Book<'_> {
    fn register(&mut self, chapters: &[Section]) {
        for (i, ch) in chapters.iter().enumerate() {
            for b in ch.blocks {
                if b["kind"] != "pageBreak" {
                    continue;
                }
                let page = number(b, "page");
                self.pages.entry(page).or_insert_with(|| {
                    self.page_list.push(page);
                    format!("{}.xhtml#page-{page}", chapter_id(i))
                });
            }
        }
    }
    fn marker(&mut self, b: &V) -> String {
        let page = number(b, "page");
        let count = self.markers.entry(page).or_default();
        *count += 1;
        let suffix = if *count > 1 {
            format!("-{count}")
        } else {
            String::new()
        };
        format!(
            r#"<span id="page-{page}{suffix}" epub:type="pagebreak" role="doc-pagebreak" aria-label="{page}"></span>"#
        )
    }
    fn image(&mut self, b: &V) -> Result<String, String> {
        let ext = extension(b);
        let digest = hash(b)?.get(..24).ok_or("invalid image digest")?;
        let path = format!("images/{digest}.{ext}");
        if self.names.insert(path.clone()) {
            self.images.push((
                format!("img-{digest}-{ext}"),
                path.clone(),
                s(b, "mime").into(),
                b["data"].clone(),
            ))
        }
        Ok(path)
    }
    fn link(&self, r: &V) -> Option<&str> {
        let page = s(r, "href").strip_prefix("#page=")?.parse().ok()?;
        self.pages.get(&page).map(String::as_str)
    }
    fn nav(&mut self, title: &str) -> String {
        if self.headings.is_empty() {
            self.headings
                .push((1, "chapter-001.xhtml".into(), title.into()))
        }
        let mut out = format!(
            "<nav epub:type=\"toc\" id=\"toc\" role=\"doc-toc\">\n<h1>{}</h1>\n<ol>\n",
            xml(title)
        );
        let mut stack = Vec::new();
        for (level, href, label) in &self.headings {
            if stack.last().is_some_and(|v| v < level) {
                out.push_str("\n<ol>\n")
            }
            while stack.last().is_some_and(|v| v >= level) {
                stack.pop();
                out.push_str("</li>\n");
                if stack.last().is_some_and(|v| v >= level) {
                    out.push_str("</ol>\n")
                }
            }
            out.push_str(&format!(
                "<li><a href=\"{}\">{}</a>",
                attr(href),
                xml(label)
            ));
            stack.push(*level)
        }
        for _ in stack {
            out.push_str("</li>\n</ol>\n")
        }
        out.push_str("</nav>\n");
        if !self.page_list.is_empty() {
            out.push_str("<nav epub:type=\"page-list\" id=\"page-list\" role=\"doc-pagelist\" hidden=\"hidden\">\n<ol>\n");
            for page in &self.page_list {
                if let Some(href) = self.pages.get(page) {
                    out.push_str(&format!("<li><a href=\"{href}\">{page}</a></li>\n"))
                }
            }
            out.push_str("</ol>\n</nav>\n")
        }
        out
    }
}
struct Chapter<'a, 'b> {
    book: &'a mut Book<'b>,
    file: &'a str,
    notes: Vec<&'b V>,
    refs: HashMap<String, (usize, usize)>,
    math: bool,
    lists: Vec<(usize, &'static str)>,
    markers: String,
    title: String,
    body: String,
}
impl Chapter<'_, '_> {
    fn formula(&mut self, r: &V, block: bool) -> String {
        if let Some(m) = r["mathml"].as_str() {
            self.math = true;
            if block {
                format!("<div class=\"math\">{m}</div>\n")
            } else {
                m.to_owned()
            }
        } else {
            let latex = xml(s(r, "latex"));
            if block {
                format!("<pre class=\"math-tex\"><code>{latex}</code></pre>\n")
            } else {
                format!("<code class=\"math-tex\">{latex}</code>")
            }
        }
    }
    fn inline(&mut self, b: &V) -> Result<String, String> {
        self.runs(items(&b["runs"]), true)
    }
    fn runs(&mut self, runs: &[V], link: bool) -> Result<String, String> {
        let mut out = String::new();
        for r in runs {
            match s(r, "kind") {
                "text" => {
                    let mut t = xml(s(r, "text"));
                    if t.is_empty() {
                        continue;
                    }
                    if r["italic"] == true {
                        t = format!("<i>{t}</i>")
                    }
                    if r["bold"] == true {
                        t = format!("<b>{t}</b>")
                    }
                    let external = s(r, "external");
                    let url = self.book.link(r).or_else(|| {
                        external
                            .split_once(':')
                            .filter(|(scheme, _)| {
                                matches!(*scheme, "http" | "https" | "mailto" | "ftp")
                            })
                            .map(|_| external)
                    });
                    if let Some(href) = url {
                        t = format!("<a href=\"{}\">{t}</a>", attr(href))
                    }
                    out.push_str(&t)
                }
                "lineBreak" => out.push_str("<br/>"),
                "math" => out.push_str(&self.formula(r, false)),
                "footnoteRef" => {
                    let id = s(r, "id");
                    if link && let Some(&note) = self.book.notes.get(id) {
                        let (n, count) = self.refs.entry(id.to_owned()).or_insert_with(|| {
                            self.notes.push(note);
                            (self.notes.len(), 0)
                        });
                        *count += 1;
                        let suffix = if *count == 1 {
                            String::new()
                        } else {
                            format!("-{count}")
                        };
                        let label = [s(note, "marker"), s(r, "marker")]
                            .into_iter()
                            .find(|s| !s.is_empty())
                            .map_or_else(|| n.to_string(), xml);
                        out.push_str(&format!(r##"<sup><a id="fnref-{n}{suffix}" href="#fn-{n}" epub:type="noteref" role="doc-noteref">{label}</a></sup>"##))
                    } else if !s(r, "marker").is_empty() {
                        out.push_str(&format!("<sup>{}</sup>", xml(s(r, "marker"))))
                    }
                }
                _ => {}
            }
            if out.len() > MAX_OUTPUT {
                return Err(TOO_LARGE.into());
            }
        }
        Ok(out)
    }
    fn asides(&mut self) -> Result<(), String> {
        for (i, note) in std::mem::take(&mut self.notes).into_iter().enumerate() {
            let n = i + 1;
            let label = if s(note, "marker").is_empty() {
                n.to_string()
            } else {
                xml(s(note, "marker"))
            };
            let back = format!(r##"<a href="#fnref-{n}" role="doc-backlink">{label}</a>"##);
            self.body.push_str(&format!("<aside id=\"fn-{n}\" epub:type=\"footnote\" role=\"doc-footnote\" class=\"footnote\">\n"));
            let paras = items(&note["blocks"]);
            if paras.is_empty() {
                self.body.push_str(&format!("<p>{back}</p>\n"))
            }
            for (k, p) in paras.iter().enumerate() {
                let content = self.runs(items(&p["runs"]), false)?;
                let prefix = if k == 0 {
                    format!("{back} ")
                } else {
                    String::new()
                };
                self.body
                    .push_str(&format!("<p{}>{prefix}{content}</p>\n", attrs(p, "")));
                if self.body.len() > MAX_OUTPUT {
                    return Err(TOO_LARGE.into());
                }
            }
            self.body.push_str("</aside>\n");
        }
        Ok(())
    }

    fn table(&mut self, b: &V) -> Result<String, String> {
        let t = &b["table"];
        let (height, width) = grid(t)?;
        let mut rows = vec![Vec::new(); height];
        for c in items(&t["cells"]) {
            if let Some((row, col)) = cell_pos(c, height, width)
                && let Some(cells) = rows.get_mut(row)
            {
                cells.push((col, c))
            }
        }
        let class = if b["caption"]["position"] == "below" {
            "caption-below"
        } else {
            ""
        };
        let mut out = format!("<table{}>\n", attrs(b, class));
        if let Some(cap) = b.get("caption") {
            out.push_str(&format!(
                "<caption{}>{}</caption>\n",
                attrs(cap, ""),
                self.inline(cap)?
            ))
        }
        out.push_str("<tbody>\n");
        for (r, mut row) in rows.into_iter().enumerate() {
            row.sort_by_key(|(col, _)| *col);
            out.push_str("<tr>");
            for (col, c) in row {
                let tag = if c["header"] == true { "th" } else { "td" };
                out.push_str(&format!("<{tag}"));
                for (name, count) in [
                    ("rowspan", number(c, "rowSpan").min(height - r)),
                    ("colspan", number(c, "colSpan").min(width - col)),
                ] {
                    if count > 1 {
                        out.push_str(&format!(" {name}=\"{count}\""))
                    }
                }
                out.push('>');
                let paras = items(&c["paragraphs"]);
                for p in paras {
                    let text = self.runs(items(p), true)?;
                    if paras.len() == 1 {
                        out.push_str(&text)
                    } else {
                        out.push_str(&format!("<p>{text}</p>"))
                    }
                    if out.len() > MAX_OUTPUT {
                        return Err(TOO_LARGE.into());
                    }
                }
                out.push_str(&format!("</{tag}>"))
            }
            out.push_str("</tr>\n");
        }
        out.push_str("</tbody>\n</table>\n");
        Ok(out)
    }
    fn figure(&mut self, b: &V) -> Result<String, String> {
        let caps: Vec<_> = ["caption", "captionTranslation"]
            .iter()
            .filter_map(|k| b.get(k))
            .collect();
        let mut caption = String::new();
        if let [c] = caps.as_slice() {
            caption = format!(
                "<figcaption{}>{}</figcaption>",
                attrs(c, ""),
                self.inline(c)?
            )
        } else if !caps.is_empty() {
            caption.push_str("<figcaption>");
            for c in &caps {
                caption.push_str(&format!("<p{}>{}</p>", attrs(c, ""), self.inline(c)?))
            }
            caption.push_str("</figcaption>");
        }
        let mut image = String::new();
        if b["placeholder"] != true && b["empty"] != true {
            let alt = plain(&runs_text(items(&b["caption"]["runs"])));
            image = format!(
                "<img src=\"{}\" alt=\"{}\"/>",
                self.book.image(b)?,
                attr(&alt)
            )
        }
        if image.is_empty() && caption.is_empty() {
            return Ok(String::new());
        }
        if caps.first().is_some_and(|c| c["position"] == "above") {
            std::mem::swap(&mut image, &mut caption)
        }
        Ok(format!(
            "<figure{}>{image}{caption}</figure>\n",
            attrs(b, "")
        ))
    }
    fn close(&mut self) {
        while let Some((_, tag)) = self.lists.pop() {
            self.body.push_str(&format!("</li></{tag}>\n"))
        }
        if !self.markers.is_empty() {
            self.body.push_str(&self.markers);
            self.body.push('\n');
            self.markers.clear()
        }
    }
    fn item(&mut self, b: &V, prev: Option<&V>) -> Result<String, String> {
        let markers = std::mem::take(&mut self.markers);
        let text = self.inline(b)?;
        let attr = attrs(b, "");
        if !self.lists.is_empty()
            && prev.is_some_and(|p| p["kind"] == "listItem")
            && paired(b, prev)
        {
            return Ok(format!("<p{attr}>{markers}{text}</p>"));
        }
        let level = number(b, "level");
        let tag = if b["ordered"] == true { "ol" } else { "ul" };
        let mut out = String::new();
        while let Some(&(l, t)) = self.lists.last() {
            if l < level || (l == level && t == tag) {
                break;
            }
            out.push_str(&format!("</li></{t}>\n"));
            self.lists.pop();
        }
        if self.lists.last().is_some_and(|(l, _)| *l == level) {
            out.push_str("</li>\n")
        } else {
            out.push_str(&format!("<{tag}>\n"));
            self.lists.push((level, tag))
        }
        out.push_str("<li");
        if tag == "ol" {
            let marker = trim(s(b, "marker"));
            let digits = marker
                .strip_prefix('(')
                .unwrap_or(marker)
                .chars()
                .take(9)
                .take_while(char::is_ascii_digit)
                .collect::<String>();
            if let Ok(value) = digits.parse::<u32>() {
                out.push_str(&format!(" value=\"{value}\""))
            }
        }
        Ok(format!("{out}{attr}>{markers}{text}"))
    }
    fn render(&mut self, blocks: &[V]) -> Result<(), String> {
        self.body.push_str("<section>\n");
        let mut prev = None;
        for b in blocks {
            if b["kind"] == "pageBreak" {
                self.markers.push_str(&self.book.marker(b));
                continue;
            }
            if b["kind"] != "listItem" {
                self.close()
            }
            let element = match s(b, "kind") {
                "heading" => {
                    self.book.sequence += 1;
                    let id = format!("h-{}", self.book.sequence);
                    let level = number(b, "level").clamp(1, 6);
                    let text = plain(&runs_text(items(&b["runs"])));
                    if !text.is_empty() && !paired(b, prev) {
                        self.book.headings.push((
                            level,
                            format!("{}#{id}", self.file),
                            text.clone(),
                        ))
                    }
                    if self.title.is_empty() {
                        self.title = text
                    }
                    format!(
                        "<h{level} id=\"{id}\"{}>{}</h{level}>\n",
                        attrs(b, ""),
                        self.inline(b)?
                    )
                }
                "paragraph" if s(b, "figure").is_empty() => {
                    format!("<p{}>{}</p>\n", attrs(b, ""), self.inline(b)?)
                }
                "table" => self.table(b)?,
                "image" => self.figure(b)?,
                "listItem" => self.item(b, prev)?,
                "math" => self.formula(b, true),
                "pageImage" => {
                    let alt = b["alt"]
                        .as_str()
                        .map_or_else(|| attr(&format!("Page {}", number(b, "page"))), attr);
                    format!(
                        "<figure class=\"page-image\"><img src=\"{}\" alt=\"{alt}\"/></figure>\n",
                        self.book.image(b)?
                    )
                }
                _ => String::new(),
            };
            self.body.push_str(&element);
            if self.body.len() > MAX_OUTPUT {
                return Err(TOO_LARGE.into());
            }
            prev = Some(b)
        }
        self.close();
        self.body.push_str("</section>\n");
        self.asides()
    }
}

fn item(id: &str, href: &str, mime: &str, properties: &str) -> String {
    let props = if properties.is_empty() {
        String::new()
    } else {
        format!(" properties=\"{properties}\"")
    };
    format!(
        "<item id=\"{id}\" href=\"{}\" media-type=\"{}\"{props}/>\n",
        attr(href),
        attr(mime)
    )
}
fn entry(path: &str, data: impl Into<V>) -> V {
    json!({"path":path,"data":data.into()})
}
fn binary(path: &str, data: &V) -> Result<V, String> {
    let index = data
        .as_u64()
        .filter(|i| *i <= 200_000)
        .ok_or("invalid image index")?;
    Ok(json!({"path":format!("OEBPS/{path}"),"data":index,"store":true}))
}

pub(super) fn write(args: &V) -> Result<V, String> {
    let tree = &args["tree"];
    let mut title = plain(s(args, "title"));
    if title.is_empty() {
        title = plain(s(&tree["info"], "title"))
    }
    if title.is_empty() {
        title = "Untitled".into()
    }
    let author = plain(s(args, "author"));
    let subject = plain(s(&tree["info"], "subject"));
    let languages = language::languages(args);
    let lang = languages.first().copied().unwrap_or("en");
    let mut id = plain(s(args, "identifier"));
    if id.is_empty() {
        id = identifier(tree, &title)?
    }
    let mut meta = format!(
        "<dc:identifier id=\"book-id\">{}</dc:identifier>\n<dc:title>{}</dc:title>\n",
        xml(&id),
        xml(&title)
    );
    if !author.is_empty() {
        meta.push_str(&format!("<dc:creator>{}</dc:creator>\n", xml(&author)))
    }
    for l in languages {
        meta.push_str(&format!("<dc:language>{}</dc:language>\n", xml(l)))
    }
    if !subject.is_empty() {
        meta.push_str(&format!("<dc:subject>{}</dc:subject>\n", xml(&subject)))
    }
    meta.push_str(&format!(
        "<meta property=\"dcterms:modified\">{}</meta>\n",
        xml(s(args, "modified"))
    ));
    let mut manifest =
        item("nav", "nav.xhtml", XHTML, "nav") + &item("css", "style.css", "text/css", "");
    let mut spine = String::new();
    let mut files = Vec::new();
    if let Some(cover) = args.get("cover") {
        let (href, mime) = if cover["header"] == json!([255, 216]) {
            ("images/cover.jpg", "image/jpeg")
        } else {
            ("images/cover.png", "image/png")
        };
        meta.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
        manifest.push_str(&item("cover-image", href, mime, "cover-image"));
        manifest.push_str(&item("cover", "cover.xhtml", XHTML, ""));
        spine.push_str("<itemref idref=\"cover\"/>\n");
        let body = format!(
            "<section epub:type=\"cover\" class=\"cover\">\n<img src=\"{href}\" alt=\"{}\" role=\"doc-cover\"/>\n</section>\n",
            attr(&title)
        );
        files.push(binary(href, &cover["data"])?);
        files.push(entry("OEBPS/cover.xhtml", xhtml(&title, lang, &body)));
    }
    let mut book = Book::default();
    for note in items(&tree["footnotes"]) {
        book.notes.insert(s(note, "id"), note);
    }
    let blocks = items(&tree["blocks"]);
    if blocks.len() > 200_000 {
        return Err(TOO_LARGE.into());
    }
    let chapters = chapters(blocks, args["pageBreaks"] == true);
    if chapters.len() > 20_000 {
        return Err(TOO_LARGE.into());
    }
    book.register(&chapters);
    let mut size = 0;
    for (i, section) in chapters.iter().enumerate() {
        let id = chapter_id(i);
        let file = format!("{id}.xhtml");
        let mut ch = Chapter {
            book: &mut book,
            file: &file,
            notes: Vec::new(),
            refs: HashMap::new(),
            math: false,
            lists: Vec::new(),
            markers: String::new(),
            title: String::new(),
            body: String::new(),
        };
        ch.render(section.blocks)?;
        if let Some(heading) = section.heading {
            ch.title = plain(&runs_text(items(&heading["runs"])));
        }
        manifest.push_str(&item(
            &id,
            &file,
            XHTML,
            if ch.math { "mathml" } else { "" },
        ));
        spine.push_str(&format!("<itemref idref=\"{id}\"/>\n"));
        let doc = xhtml(
            if ch.title.is_empty() {
                &title
            } else {
                &ch.title
            },
            lang,
            &ch.body,
        );
        size += doc.len();
        if size > MAX_OUTPUT {
            return Err(TOO_LARGE.into());
        }
        files.push(entry(&format!("OEBPS/{file}"), doc));
    }
    for (id, path, mime, index) in &book.images {
        manifest.push_str(&item(id, path, mime, ""));
        files.push(binary(path, index)?);
    }
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="{}">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
{meta}</metadata>
<manifest>
{manifest}</manifest>
<spine>
{spine}</spine>
</package>
"#,
        attr(lang)
    );
    let nav = xhtml(&title, lang, &book.nav(&title));
    let mut entries = vec![
        json!({"path":"mimetype","data":"application/epub+zip","store":true}),
        entry("META-INF/container.xml", CONTAINER),
        entry("OEBPS/content.opf", opf),
        entry("OEBPS/nav.xhtml", nav),
        entry("OEBPS/style.css", STYLE),
    ];
    entries.extend(files);
    Ok(V::Array(entries))
}
