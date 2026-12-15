//! Import an ODF text body into editable Word blocks.
use super::{
    Stop,
    flow::{Context, Drops, Frame, Image, Run, runs},
    odf::{self, Odf, length},
    styles::{Caps, Styles},
    xml::{self, XElement, XNode, attr, elements, first},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use docx_engine::{
    blank::build_blank_docx,
    parse::{drawings::host::NoHost, parse_docx_full},
    save::save::save_docx,
};
use jscompat::math_round;
use serde_json::{Value, json};
use std::collections::HashMap;
mod table;

fn tw(v: f64) -> i64 {
    math_round(v / 635.) as i64
}

fn word_run(run: Run, links: bool) -> Value {
    let f = run.format;
    let mut v = json!({"text":run.text});
    for (key, flag) in [
        ("bold", f.bold),
        ("italic", f.italic),
        ("underline", f.underline),
        ("strike", f.strike),
    ] {
        if flag == Some(true) {
            v[key] = json!(true);
        }
    }
    if let Some(size) = f.size {
        v["sizeHalfPoints"] = json!(math_round(size * 2.));
    }
    if let Some(font) = f.font {
        v["font"] = json!(font);
        v["fontAscii"] = json!(font);
    }
    if let Some(color) = f.color {
        v["color"] = json!(color);
    }
    if let Some(shading) = f.shading {
        v["shading"] = json!(shading);
    }
    if let Some(vertical) = f.vertical {
        v["vertAlign"] = json!(vertical);
    }
    if let Some(caps) = f.caps {
        v["caps"] = json!(if caps == Caps::All { "all" } else { "small" });
    }
    if links && let Some(url) = run.href {
        v["link"] = json!({"href":url});
    }
    v
}

fn paragraph(node: &XElement, ctx: &mut Context<'_, '_>, links: bool) -> Result<Value, String> {
    let runs = runs(node, ctx)?
        .into_iter()
        .map(|r| word_run(r, links))
        .collect::<Vec<_>>();
    let mut block = json!({"type":"paragraph","runs":runs});
    if node.name == "text:h" {
        let level = jscompat::to_number(attr(node, "text:outline-level").unwrap_or("1"));
        block["type"] = json!("heading");
        block["level"] = json!(if level.fract() == 0. {
            level.clamp(1., 6.) as usize
        } else {
            1
        });
    }
    let p = ctx
        .styles
        .resolve(attr(node, "text:style-name"), &["paragraph"])
        .1;
    let mut fmt = p.extra;
    if let Some(align) = p.align {
        fmt.insert("align".into(), json!(align));
    }
    if let Some(before) = p.before {
        fmt.insert("spaceBefore".into(), json!(before));
    }
    if let Some(after) = p.after {
        fmt.insert("spaceAfter".into(), json!(after));
    }
    let exact = fmt.remove("exact");
    if let Some((rule, v)) = fmt
        .remove("atLeast")
        .map(|v| ("atLeast", v))
        .or_else(|| exact.map(|v| ("exact", v)))
    {
        fmt.insert("lineRule".into(), json!(rule));
        fmt.insert("lineRawTwips".into(), v);
    }
    if !fmt.is_empty() {
        block["format"] = Value::Object(fmt);
    }
    Ok(block)
}

#[derive(Default)]
struct Definitions<'a> {
    columns: HashMap<&'a str, f64>,
    fills: HashMap<&'a str, String>,
    lists: HashMap<&'a str, HashMap<usize, &'a XElement>>,
}
impl<'a> Definitions<'a> {
    fn collect(&mut self, node: &'a XElement) {
        if let Some(name) = attr(node, "style:name") {
            match (node.name.as_str(), attr(node, "style:family")) {
                ("style:style", Some("table-column")) => {
                    if let Some(w) = first(node, "style:column-properties")
                        .and_then(|p| length(attr(p, "style:column-width")))
                        .filter(|w| *w > 0.)
                    {
                        self.columns.insert(name, w);
                    }
                }
                ("style:style", Some("table-cell")) => {
                    if let Some(fill) = first(node, "style:table-cell-properties")
                        .and_then(|p| odf::color(attr(p, "fo:background-color")))
                    {
                        self.fills.insert(name, fill);
                    }
                }
                ("text:list-style", _) => {
                    let levels = elements(node)
                        .filter(|n| {
                            matches!(
                                n.name.as_str(),
                                "text:list-level-style-bullet"
                                    | "text:list-level-style-number"
                                    | "text:list-level-style-roman"
                            )
                        })
                        .filter_map(|n| {
                            Some((
                                attr(n, "text:level")?
                                    .parse::<usize>()
                                    .ok()
                                    .filter(|i| (1..=10).contains(i))?,
                                n,
                            ))
                        })
                        .collect();
                    self.lists.insert(name, levels);
                }
                _ => {}
            }
        }
        for child in elements(node) {
            self.collect(child);
        }
    }
    fn level(&self, name: &str, depth: usize) -> Value {
        let node = self.lists.get(name).and_then(|m| m.get(&depth)).copied();
        let get = |key| node.and_then(|n| attr(n, key));
        let props = node.and_then(|n| first(n, "style:list-level-properties"));
        let size = |key| length(props.and_then(|n| attr(n, key)));
        let min = size("text:min-label-width");
        let before = size("text:space-before");
        let left = if min.is_some() || before.is_some() {
            tw(min.unwrap_or_default() + before.unwrap_or_default())
        } else {
            720 * depth as i64
        };
        let hanging = size("fo:text-indent")
            .filter(|v| *v < 0.)
            .map(|v| tw(-v))
            .or_else(|| min.map(tw))
            .unwrap_or(360);
        let (fmt, text) = if node.is_some_and(|n| n.name != "text:list-level-style-bullet") {
            let format = match get("style:num-format") {
                Some("a") => "lowerLetter",
                Some("A") => "upperLetter",
                Some("i") => "lowerRoman",
                Some("I") => "upperRoman",
                _ => "decimal",
            };
            (
                format,
                format!(
                    "{}%{depth}{}",
                    get("style:num-prefix").unwrap_or(""),
                    get("style:num-suffix").unwrap_or(".")
                ),
            )
        } else {
            (
                "bullet",
                get("style:bullet-char").unwrap_or("•").to_string(),
            )
        };
        json!({"numFmt":fmt,"lvlText":text,"indentLeft":left,"hanging":hanging})
    }
}

struct Document<'a> {
    pack: &'a Odf<'a>,
    ctx: Context<'a, 'a>,
    defs: Definitions<'a>,
    blocks: Vec<Value>,
    numbering: Vec<Value>,
}
impl Document<'_> {
    fn image(&mut self, frame: Frame) -> Result<(), String> {
        let (data, path) = match frame.image {
            Image::Inline(encoded) => (jscompat::atob(&encoded).ok(), String::new()),
            Image::File(path) => (
                self.pack
                    .image_entry(&path)?
                    .map(|entry| odf::image_bytes(entry, self.ctx.stop))
                    .transpose()?
                    .flatten(),
                path,
            ),
        };
        let Some((bytes, ext)) = data
            .filter(|v| !v.is_empty())
            .and_then(|v| odf::image_ext(&v, &path).map(|ext| (v, ext)))
        else {
            self.ctx.drops.add("images");
            return Ok(());
        };
        self.ctx.charge_media(bytes.len())?;
        let mime = match ext {
            "png" => "image/png",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        let (w, h) = intrinsic(ext, &bytes).unwrap_or_default();
        let dimension = |value: Option<f64>, natural: u32, default: u32| {
            value
                .map(|v| math_round(v / 9525.).max(1.) as u32)
                .unwrap_or(if natural > 0 { natural } else { default })
        };
        self.blocks.push(json!({"kind":"image","image":{"base64":STANDARD.encode(bytes),"mime":mime,"widthPx":dimension(frame.width,w,400),"heightPx":dimension(frame.height,h,300)}}));
        Ok(())
    }
    fn emit(&mut self, n: &XElement, list: Option<(usize, usize)>) -> Result<(), String> {
        self.ctx.charge(512)?;
        let mut block = paragraph(n, &mut self.ctx, true)?;
        if let Some((idx, depth)) = list {
            let def = &self.numbering[idx];
            if n.name != "text:h" {
                block["type"] = json!("listItem");
            }
            block["list"] = json!({"numId":def["numId"],"ilvl":depth-1,"kind":if def["levels"][depth-1]["numFmt"]=="bullet"{"bullet"}else{"ordered"}});
        }
        self.blocks.push(json!({"kind":"generated","block":block}));
        for frame in std::mem::take(&mut self.ctx.images) {
            self.image(frame)?;
        }
        Ok(())
    }
    fn list(
        &mut self,
        node: &XElement,
        name: &str,
        idx: usize,
        depth: usize,
    ) -> Result<(), String> {
        let levels = self.numbering[idx]["levels"]
            .as_array_mut()
            .ok_or("unreadable")?;
        if levels.len() < depth {
            levels.push(self.defs.level(name, depth));
        }
        let kind = if levels[0]["numFmt"] == "bullet" {
            "bullet"
        } else {
            "ordered"
        };
        self.numbering[idx]["kind"] = json!(kind);
        for item in elements(node) {
            for n in elements(item) {
                match (item.name.as_str(), n.name.as_str()) {
                    ("text:list-header", "text:p") => self.emit(n, None)?,
                    ("text:list-item", "text:p" | "text:h") => self.emit(n, Some((idx, depth)))?,
                    ("text:list-item", "text:list") => self.list(n, name, idx, depth + 1)?,
                    ("text:list-item", "table:table" | "draw:frame") => self.block(n)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }
    fn walk(&mut self, node: &XElement) -> Result<(), String> {
        for child in elements(node) {
            self.block(child)?;
        }
        Ok(())
    }
    fn block(&mut self, n: &XElement) -> Result<(), String> {
        match n.name.as_str() {
            "text:p" | "text:h" => self.emit(n, None)?,
            "text:list" => {
                let i = self.numbering.len();
                self.numbering
                    .push(json!({"numId":(5001+i).to_string(),"levels":[]}));
                self.list(n, attr(n, "text:style-name").unwrap_or(""), i, 1)?;
            }
            "table:table" => {
                let xml = table::render(n, &self.defs, &mut self.ctx)?;
                self.blocks.push(json!({"kind":"xml","xml":xml}));
            }
            "text:section" => {
                if attr(n, "text:display") != Some("none") {
                    self.walk(n)?;
                }
            }
            "text:table-of-content"
            | "text:illustration-index"
            | "text:table-index"
            | "text:object-index"
            | "text:user-index"
            | "text:alphabetical-index" => {
                if let Some(body) = first(n, "text:index-body") {
                    self.walk(body)?;
                } else {
                    self.ctx.drops.add("stale-indexes");
                }
            }
            "text:sequence-decls" | "text:soft-page-break" => {}
            "draw:frame" => {
                if let Some(text) = xml::descendant(n, "draw:text-box") {
                    self.ctx.drops.add("textboxes-flattened");
                    self.walk(text)?;
                } else if let Some(frame) = Frame::read(n) {
                    self.image(frame)?;
                } else {
                    self.ctx.drops.add("shapes");
                }
            }
            "draw:rect" | "draw:line" | "draw:circle" | "draw:ellipse" | "draw:custom-shape"
            | "draw:connector" | "draw:control" | "draw:object" | "math:math" => {
                self.ctx.drops.add("shapes")
            }
            _ => self.ctx.drops.add("unhandled-blocks"),
        }
        Ok(())
    }
}

fn intrinsic(ext: &str, b: &[u8]) -> Option<(u32, u32)> {
    match ext {
        "png" if b.get(8..16) == Some(b"\0\0\0\rIHDR") => Some((
            u32::from_be_bytes(b.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(b.get(20..24)?.try_into().ok()?),
        )),
        "gif" if b.len() >= 10 => Some((
            u16::from_le_bytes([b[6], b[7]]) as u32,
            u16::from_le_bytes([b[8], b[9]]) as u32,
        )),
        "jpg" if b.starts_with(&[255, 216]) => {
            let mut i = 2;
            while i + 9 < b.len() {
                if b[i] != 255 {
                    i += 1;
                    continue;
                }
                let word = |at: usize| u16::from_be_bytes([b[i + at], b[i + at + 1]]);
                match b[i + 1] {
                    1 | 0xd0..=0xd9 => i += 2,
                    0xc0..=0xcf if !matches!(b[i + 1], 0xc4 | 0xc8 | 0xcc) => {
                        return Some((word(7).into(), word(5).into()));
                    }
                    _ => i += 2 + usize::from(word(2)),
                }
            }
            None
        }
        _ => None,
    }
}

pub(super) struct Word {
    pub bytes: Vec<u8>,
    pub blocks: usize,
    pub dropped: Vec<Value>,
}
pub(super) fn convert(input: &[u8], now: f64, stop: &Stop<'_>) -> Result<Word, String> {
    let pack = Odf::load(input, stop)?;
    let body = pack.body("office:text").ok_or("not-a-text-document")?;
    let named = pack.styles.as_deref();
    let styles = Styles::new(&pack.content, named, stop)?;
    let mut defs = Definitions::default();
    for root in named.unwrap_or_default().iter().chain(&pack.content) {
        if let XNode::Element(node) = root {
            defs.collect(node);
        }
    }
    let mut doc = Document {
        pack: &pack,
        ctx: Context {
            styles: &styles,
            drops: Drops::default(),
            images: vec![],
            stop,
            word: true,
            remaining: 128 << 20,
            media: crate::MEDIA_BUDGET,
        },
        defs,
        blocks: vec![],
        numbering: vec![],
    };
    doc.walk(body)?;
    if doc.blocks.last().is_some_and(|v| v["kind"] == "xml") {
        doc.blocks
            .push(json!({"kind":"generated","block":{"type":"paragraph","runs":[]}}));
    }
    let mut opts = json!({});
    if let (Some(layout), Some((w, h))) = (Styles::layout(named), Styles::size(named)) {
        let margin = |key| {
            tw(
                length(attr(layout, key).or_else(|| attr(layout, "fo:margin")))
                    .unwrap_or_default()
                    .max(0.),
            )
        };
        opts["section"] = json!({"pageWidth":tw(w),"pageHeight":tw(h),"orientation":if tw(w)>=tw(h){"landscape"}else{"portrait"},"marginTop":margin("fo:margin-top"),"marginRight":margin("fo:margin-right"),"marginLeft":margin("fo:margin-left"),"marginBottom":margin("fo:margin-bottom"),"pageBorder":false,"columns":1});
    }
    if !doc.numbering.is_empty() {
        opts["numbering"] = json!({"newDefs":doc.numbering});
    }
    let blank = build_blank_docx(&Default::default(), now)?;
    let parsed = parse_docx_full(&blank, &NoHost)?;
    let blocks: Vec<_> =
        serde_json::from_value(Value::Array(doc.blocks)).map_err(|e| e.to_string())?;
    let options = serde_json::from_value(opts).map_err(|e| e.to_string())?;
    let bytes = save_docx(&parsed, &blocks, &options, now)?;
    Ok(Word {
        bytes,
        blocks: blocks.len(),
        dropped: doc
            .ctx
            .drops
            .0
            .into_iter()
            .map(|(what, count)| json!({"what":what,"count":count}))
            .collect(),
    })
}
