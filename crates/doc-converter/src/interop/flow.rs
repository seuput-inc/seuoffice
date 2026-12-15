use super::{
    Stop,
    odf::length,
    styles::{FAMILIES, Styles, TextProps},
    xml::{self, XElement, XNode},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Drops(pub BTreeMap<String, usize>);
impl Drops {
    pub fn add(&mut self, name: &str) {
        *self.0.entry(name.to_owned()).or_default() += 1;
    }
}

pub(super) struct Context<'a, 'b> {
    pub styles: &'a Styles,
    pub drops: Drops,
    pub images: Vec<Frame>,
    pub stop: &'a Stop<'b>,
    pub word: bool,
    // Repetition in ODF can turn small XML parts into large generated documents.
    pub remaining: usize,
    pub media: usize,
}
impl Context<'_, '_> {
    pub fn charge(&mut self, amount: usize) -> Result<(), String> {
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .ok_or("limits_exceeded")?;
        Ok(())
    }
    pub fn charge_media(&mut self, amount: usize) -> Result<(), String> {
        self.media = self.media.checked_sub(amount).ok_or("limits_exceeded")?;
        Ok(())
    }
}
pub(super) struct Frame {
    pub image: Image,
    pub width: Option<f64>,
    pub height: Option<f64>,
}
impl Frame {
    pub fn read(node: &XElement) -> Option<Self> {
        Some(Self {
            image: image_ref(node)?,
            width: length(xml::attr(node, "svg:width")),
            height: length(xml::attr(node, "svg:height")),
        })
    }
}
#[derive(Clone, PartialEq)]
pub(super) struct Run {
    pub text: String,
    pub format: TextProps,
    pub href: Option<String>,
}
pub(super) enum Image {
    Inline(String),
    File(String),
}
pub(super) fn image_ref(frame: &XElement) -> Option<Image> {
    let image = xml::descendant(frame, "draw:image")?;
    let mut base64 = None;
    for child in xml::elements(image).filter(|child| child.name == "office:binary-data") {
        base64 = Some(
            xml::text_of(child)
                .chars()
                .filter(|character| !jscompat::is_js_space(*character))
                .collect::<String>(),
        );
    }
    if let Some(encoded) = base64.filter(|value| !value.is_empty()) {
        return Some(Image::Inline(encoded));
    }
    xml::attr(image, "xlink:href")
        .filter(|value| !value.is_empty())
        .map(|href| Image::File(href.to_owned()))
}
pub(super) fn runs(node: &XElement, ctx: &mut Context<'_, '_>) -> Result<Vec<Run>, String> {
    let inherited = ctx
        .styles
        .resolve(
            xml::attr(node, "text:style-name"),
            if ctx.word {
                &["paragraph", "text"]
            } else {
                &["paragraph", "presentation", "graphic", "paragraph", "text"]
            },
        )
        .0;
    let mut out = Vec::new();
    walk(&node.children, &inherited, None, ctx, &mut out)?;
    Ok(out)
}
fn push(out: &mut Vec<Run>, text: String, props: &TextProps, href: Option<&str>) {
    if text.is_empty() {
        return;
    }
    let format = props.run_format();
    let href = href.filter(|value| !value.is_empty());
    if let Some(previous) = out
        .last_mut()
        .filter(|previous| previous.format == format && previous.href.as_deref() == href)
    {
        previous.text.push_str(&text);
    } else {
        out.push(Run {
            text,
            format,
            href: href.map(str::to_owned),
        });
    }
}
fn walk(
    nodes: &[XNode],
    inherited: &TextProps,
    href: Option<&str>,
    ctx: &mut Context<'_, '_>,
    out: &mut Vec<Run>,
) -> Result<(), String> {
    for node in nodes {
        ctx.stop.check()?;
        ctx.charge(96 + href.map_or(0, str::len) + inherited.font.as_ref().map_or(0, String::len))?;
        let element = match node {
            XNode::Text(value) => {
                ctx.charge(value.len())?;
                push(out, value.clone(), inherited, href);
                continue;
            }
            XNode::Element(element) => element,
        };
        match element.name.as_str() {
            "text:span" => {
                let mut props = inherited.clone();
                props.overlay(
                    &ctx.styles
                        .resolve(
                            xml::attr(element, "text:style-name"),
                            if ctx.word { &["text"] } else { FAMILIES },
                        )
                        .0,
                );
                walk(&element.children, &props, href, ctx, out)?;
            }
            "text:a" => {
                let target = xml::attr(element, "xlink:href").unwrap_or("");
                let target = if jscompat::js_regex!(r"^(https?|mailto|ftp):", "i").test(target) {
                    Some(target)
                } else {
                    href
                };
                walk(&element.children, inherited, target, ctx, out)?;
            }
            "text:tab" => push(out, "\t".to_owned(), inherited, href),
            "text:line-break" => push(out, "\n".to_owned(), inherited, href),
            "text:s" => {
                let value = jscompat::to_number(xml::attr(element, "text:c").unwrap_or("1"));
                let value = if value == 0.0 || value.is_nan() {
                    1.0
                } else {
                    value
                };
                let count = value.clamp(1.0, 1000.0) as usize;
                ctx.charge(count)?;
                push(out, " ".repeat(count), inherited, href);
            }
            "text:soft-page-break"
            | "text:bookmark"
            | "text:bookmark-start"
            | "text:bookmark-end"
            | "text:reference-mark"
            | "text:reference-mark-start"
            | "text:reference-mark-end"
            | "text:sequence" => {}
            "text:note" => ctx.drops.add("footnotes"),
            "office:annotation" => ctx.drops.add("comments"),
            "draw:frame" => {
                if let Some(frame) = Frame::read(element) {
                    ctx.images.push(frame);
                } else if xml::descendant(element, "draw:text-box").is_some() {
                    ctx.drops.add("textboxes-flattened");
                    walk(&element.children, inherited, href, ctx, out)?;
                } else {
                    ctx.drops.add("shapes");
                }
            }
            "draw:image" | "draw:object" | "math:math" => ctx.drops.add("objects"),
            "text:page-number" | "text:page-count" | "text:sequence-ref" | "text:bookmark-ref" => {
                push(out, xml::text_of(element), inherited, href)
            }
            _ => walk(&element.children, inherited, href, ctx, out)?,
        }
    }
    Ok(())
}
