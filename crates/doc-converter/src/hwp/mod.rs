//! Hancom HWPX import. Binary HWP is first exported by the host's rhwp module.
mod body;
mod header;
mod image;
mod parts;
mod table;
mod tiptap;

use crate::escape;
use docx_engine::{
    blank::build_blank_docx,
    parse::{drawings::host::NoHost, parse_docx_full},
    save::save::{SaveBlock, save_docx},
};
use jscompat::math_round;
use ooxml_pkg::{Package, ZipLimits, load_hwpx_package, write::generate};
use ooxml_xml::{XNode, parse_ordered};
use serde_json::{Value as V, json};
use std::collections::HashMap;

const LIMIT: &str = "limits_exceeded";
const BAD: &str = "unreadable";
const MIB: usize = 1024 * 1024;
const ZIP_LIMITS: ZipLimits = ZipLimits {
    max_parts: 10_000,
    max_part_bytes: (64 * MIB) as f64,
    max_total_bytes: (128 * MIB) as f64,
};

fn round(x: f64) -> i64 {
    math_round(x) as i64
}
fn tw(n: i64) -> i64 {
    round(n as f64 / 5.)
}
fn val(v: &V) -> i64 {
    v.as_f64().unwrap_or(0.) as i64
}
fn decode<T: serde::de::DeserializeOwned>(v: V) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

static EMPTY: XNode = XNode::Text(String::new());
trait Node {
    fn tag(&self) -> &str;
    fn a(&self, k: &str) -> &str;
    fn child(&self, k: &str) -> &XNode;
    fn num(&self, k: &str, default: i64) -> i64;
    fn n(&self, k: &str) -> i64 {
        self.num(k, 0)
    }
    fn descendants(&self, k: &str) -> Vec<&XNode>;
}
impl Node for XNode {
    fn tag(&self) -> &str {
        self.name().unwrap_or_default()
    }
    fn a(&self, k: &str) -> &str {
        self.attr(k).unwrap_or_default()
    }
    fn child(&self, k: &str) -> &XNode {
        self.find_child(k).unwrap_or(&EMPTY)
    }
    fn num(&self, k: &str, default: i64) -> i64 {
        self.a(k)
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| n.clamp(-1e15, 1e15) as i64)
            .unwrap_or(default)
    }
    fn descendants(&self, k: &str) -> Vec<&XNode> {
        let mut out = vec![];
        let mut stack = vec![self];
        while let Some(n) = stack.pop() {
            if n.tag() == k {
                out.push(n)
            }
            stack.extend(n.children().iter().rev())
        }
        out
    }
}

fn parse(xml: &str) -> Result<XNode, String> {
    // Bound the ordered tree even when a tiny compressed part has millions of tags.
    if xml.bytes().filter(|&b| b == b'<').take(500_001).count() > 500_000 {
        return Err(LIMIT.into());
    }
    let mut root = ooxml_xml::XElement::empty();
    root.name = "root".to_owned();
    // parse_ordered checks the parent depth before it pushes a new tag.
    root.children = parse_ordered(xml.trim_start_matches('\u{feff}'), 99).map_err(|_| BAD)?;
    Ok(XNode::Element(root))
}

#[derive(Default)]
struct Context<'a> {
    header: header::Header<'a>,
    media: HashMap<&'a str, &'a [u8]>,
    cache: HashMap<String, Option<image::Picture>>,
    pictures: serde_json::Map<String, V>,
    section: V,
    hf: parts::Bands,
    outline: String,
    drops: serde_json::Map<String, V>,
    cell: Option<table::CellLayout>,
    depth: usize,
    budget: usize,
    slots: usize,
}
impl Context<'_> {
    fn dropped(&mut self, k: &str) {
        let count = self.drops.get(k).map_or(0, val);
        self.drops.insert(k.into(), json!(count + 1));
    }
    fn charge(&mut self, n: usize) -> Result<(), String> {
        self.budget = self.budget.checked_sub(n).ok_or(LIMIT)?;
        Ok(())
    }
    fn finish(mut self, mut body: Vec<String>, now: f64) -> Result<Vec<u8>, String> {
        if body.last().is_some_and(|b| b.starts_with("<w:tbl>")) {
            body.push(table::gap(20));
        }
        let mut blocks = body
            .into_iter()
            .map(|xml| decode::<SaveBlock>(json!({"kind":"xml","xml":xml})))
            .collect::<Result<Vec<_>, _>>()?;
        if blocks.is_empty() {
            blocks.push(decode(
                json!({"kind":"generated","block":{"type":"paragraph","runs":[]}}),
            )?)
        }
        let mut settings = json!({});
        if !self.section.is_null() {
            settings["section"] = self.section
        }
        if !self.pictures.is_empty() {
            settings["newPictures"] = V::Object(std::mem::take(&mut self.pictures))
        }
        let parsed = parse_docx_full(&build_blank_docx(&Default::default(), now)?, &NoHost)?;
        let saved = save_docx(&parsed, &blocks, &decode(settings)?, now)?;
        let mut zip = ooxml_pkg::load_zip_package(&saved)?;
        self.hf.write(&mut zip, &self.header)?;
        let docx = generate(&zip, now).map_err(|_| BAD)?;
        let dropped: Vec<_> = self
            .drops
            .into_iter()
            .map(|(what, count)| json!({"what":what,"count":count}))
            .collect();
        let mut out = json!({"blocks":blocks.len(),"dropped":dropped})
            .to_string()
            .into_bytes();
        out.push(b'\n');
        out.extend(docx);
        Ok(out)
    }
}

fn section_no(path: &str) -> Option<u64> {
    let lower = path.to_ascii_lowercase();
    let (_, digits) = lower.strip_suffix(".xml")?.rsplit_once("section")?;
    digits.parse().ok()
}
fn import(input: &[u8], now: f64) -> Result<Vec<u8>, String> {
    let zip = load_hwpx_package(input, &ZIP_LIMITS).map_err(|_| BAD)?;
    let text = |name: &str| zip.text(name).ok().flatten();
    let mime = text("mimetype").unwrap_or_default().trim();
    if !matches!(
        mime,
        "" | "application/hwp+zip" | "application/haansofthwpx"
    ) {
        return Err("not-hwpx".into());
    }
    let manifest = parse(text("Contents/content.hpf").unwrap_or_default())?;
    let mut items = HashMap::new();
    for item in manifest.descendants("opf:item") {
        if !item.a("id").is_empty() && !item.a("href").is_empty() {
            items.insert(item.a("id"), item.a("href").trim_start_matches('/'));
        }
    }
    let mut spine: Vec<_> = manifest
        .descendants("opf:itemref")
        .iter()
        .filter_map(|n| items.get(n.a("id")).copied())
        .filter(|path| section_no(path).is_some())
        .collect();
    if spine.is_empty() {
        spine = zip
            .parts()
            .iter()
            .map(|p| p.name.as_str())
            .filter(|p| {
                p.to_ascii_lowercase().starts_with("contents/section") && section_no(p).is_some()
            })
            .collect();
        spine.sort_by_key(|p| section_no(p));
    }
    if mime.is_empty() && spine.is_empty() {
        return Err("not-hwpx".into());
    }
    let header = parse(text("Contents/header.xml").ok_or(BAD)?)?;
    let mut ctx = Context {
        header: header::Header::new(&header)?,
        outline: "1".into(),
        budget: 96 * MIB,
        slots: 1_000_000,
        ..Default::default()
    };
    for part in zip.parts() {
        if let Some(file) = part.name.as_str().strip_prefix("BinData/") {
            let id = file.rsplit_once('.').map_or(file, |(s, _)| s);
            if !items.contains_key(id)
                && let Ok(bytes) = part.bytes()
            {
                ctx.media.entry(id).or_insert(bytes);
            }
        }
    }
    for (id, path) in items {
        if let Ok(Some(bytes)) = zip.bytes(path) {
            ctx.media.insert(id, bytes);
        }
    }
    let mut body = vec![];
    let mut found = false;
    for path in spine {
        ctx.charge(path.len() + 64)?;
        let Some(xml) = text(path).or_else(|| text(&format!("Contents/{path}"))) else {
            continue;
        };
        ctx.charge(xml.len())?;
        let root = parse(xml)?;
        found = true;
        if let Some(sec) = root.find_child("hs:sec") {
            ctx.write_section(sec, &mut body)?
        }
    }
    if !found {
        return Err("no-body".into());
    }
    ctx.finish(body, now)
}

/// A one-byte operation precedes the archive, bitmap or UTF-8 request.
/// The import reply is a single JSON line followed by the raw DOCX.
pub fn convert(input: &[u8], now: f64) -> Result<Vec<u8>, String> {
    if input.len() > 128 * MIB + 1 {
        return Err(LIMIT.into());
    }
    let (&tag, bytes) = input.split_first().ok_or(BAD)?;
    match tag {
        0 => import(bytes, now),
        1 => Ok(image::bmp(bytes).unwrap_or_default()),
        2 => Ok(parts::font(std::str::from_utf8(bytes).map_err(|_| BAD)?)
            .to_string()
            .into_bytes()),
        3 => Ok(
            header::number_op(serde_json::from_slice(bytes).map_err(|_| BAD)?)?
                .to_string()
                .into_bytes(),
        ),
        4 | 5 => tiptap::read(bytes, tag == 5),
        6 => {
            if bytes.starts_with(b"PK") {
                ooxml_pkg::assert_zip_inflates_within_limits(bytes, &ZIP_LIMITS)
                    .map_err(|_| BAD)?;
            } else if !bytes.starts_with(b"HWP Document File") {
                use file_parse::compound_gate::{GateError, Ole2FailureCode, assert_compound_file};
                assert_compound_file(bytes).map_err(|e| match e {
                    GateError::Compound(e) if e.code == Ole2FailureCode::LimitsExceeded => LIMIT,
                    _ => BAD,
                })?;
            }
            Ok(vec![1])
        }
        _ => Err(BAD.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_truncated_compound_file_before_binary_conversion() {
        let mut request = vec![6];
        request.extend(file_parse::compound_gate::OLE2_MAGIC);
        assert_eq!(convert(&request, 0.), Err(BAD.to_owned()));
    }

    #[test]
    fn rejects_nested_or_amplifying_input() {
        assert!(parse(&"<hp:p>".repeat(101)).is_err());
        let root = parse(&format!("<hh:paraHead>{}</hh:paraHead>", "^1".repeat(4096)));
        assert!(matches!(root.as_ref().map(header::Header::new), Ok(Err(e)) if e == LIMIT));
    }

    #[test]
    fn refuses_truncated_pixels_and_out_of_range_dimensions() {
        let mut bmp = [0u8; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = 1;
        bmp[22] = 1;
        bmp[28] = 24;
        assert!(image::bmp(&bmp).is_none());
        bmp[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        bmp[22..26].copy_from_slice(&i32::MIN.to_le_bytes());
        assert!(image::bmp(&bmp).is_none());
    }
}
