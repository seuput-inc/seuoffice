//! `buildRun` of parse.ts: one w:r as a model run.

use std::sync::Arc;

use jscompat::{
    JsMap, JsNum, JsObject, Radix, js_regex, math_round, parse_float, parse_int, to_number, truthy,
};
use ooxml_xml::{XNode, serialize};
use serde_json::{Map, Value};

use super::build_run_old::old_run_properties;
use super::convert::{
    PictureUrls, bridge, json, model_of, num, put_picture_urls, run_bdr_to_model, run_eff_to_model,
};
use super::emu_to_px;
use super::runs::{RunResolve, effective_run_of};
use super::{break_char_of, wt_text};
use crate::drawing_geometry::fill::{w14_glow_of, w14_text_fill_hex};
use crate::drawing_geometry::w14_text_outline_of;
use crate::model::{
    Run, RunCaps, RunEm, RunImage, RunLink, RunRPrChange, RunSym, RunThemeRFonts, RunVertAlign,
    SharedStr, TextEffect,
};
use crate::package::Thrown;
use crate::parse::drawings::image::run_picture_anchor_of;
use crate::parse::drawings::picture::{group_picture_layers, pic_border_of, pic_transform_of};
use crate::parse::drawings::vml::vml_hr_rule;
use crate::props::{shd_display_fill, themed_r_fonts};
use crate::resolve::direct_run_format;
use crate::symbol_fonts::{decode_symbol_text, symbol_glyph};
use crate::theme::{ThemeColors, ThemeFonts};
use crate::vml::shape::vml_shape_svg;
use crate::vml::vml_rotation_deg;
use crate::xml_text::{auto_color_of, color_from, decode_numeric_char_refs, on_off_of, strip_hash};

/// `TEXT_EFFECTS`
/// `DIRECT_RUN_KEYS`: the direct run fields the resolver reads for extractRun
const DIRECT_RUN_KEYS: [&str; 14] = [
    "bold",
    "italic",
    "sizeHalfPoints",
    "underline",
    "strike",
    "caps",
    "charSpacingTwips",
    "kernHalfPoints",
    "vertAlign",
    "font",
    "fontAscii",
    "eastAsiaFont",
    "eaSlotEmpty",
    "csFont",
];

const TEXT_EFFECTS: [(&str, TextEffect); 4] = [
    ("w:outline", TextEffect::Outline),
    ("w:emboss", TextEffect::Emboss),
    ("w:imprint", TextEffect::Imprint),
    ("w:shadow", TextEffect::Shadow),
];

/// `findChild(node, name)` over the children of a run.
pub fn find_in<'a>(children: &[&'a XNode], name: &str) -> Option<&'a XNode> {
    children
        .iter()
        .copied()
        .find(|child| child.name() == Some(name))
}

/// `attrsOf(findChild(node, name) ?? {})[key]`
fn child_attr<'a>(node: &'a XNode, name: &str, key: &str) -> Option<&'a str> {
    node.find_child(name).and_then(|child| child.attr(key))
}

/// `w:sym` state of the run: none seen, one, or more than one.
enum SymState {
    Unset,
    One {
        font: String,
        char: String,
        glyph: String,
    },
    Many,
}

/// `buildRun`: `children` are the run's child nodes (a synthetic run built
/// from some of them is just a shorter list). `None` where the run has no
/// text and no picture.
#[allow(clippy::too_many_arguments)]
pub fn build_run(
    children: &[&XNode],
    link: Option<&RunLink>,
    theme: Option<&ThemeColors>,
    theme_fonts: Option<&ThemeFonts>,
    media_by_rid: Option<&JsMap<SharedStr>>,
    res: &mut RunResolve<'_>,
    part_preserve: Option<bool>,
    vml_shape_types: Option<&JsMap<JsObject<String>>>,
) -> Result<Option<Run>, Thrown> {
    let mut text = String::new();
    let mut sym = SymState::Unset;
    for child in children {
        match child.name() {
            Some("w:t" | "w:delText") => {
                let own = child.attr("xml:space");
                let raw = child.text();
                text += &wt_text(
                    &decode_numeric_char_refs(&raw),
                    own == Some("preserve") || (own.is_none() && part_preserve == Some(true)),
                );
            }
            Some("w:tab" | "w:ptab") => text.push('\t'),
            // In-paragraph page breaks are encoded as \f; column/soft breaks become \n
            Some("w:br") => text.push(break_char_of(child.attr("w:clear"), child.attr("w:type"))),
            Some("w:cr") => text.push('\n'),
            Some("w:noBreakHyphen") => text.push('\u{2011}'),
            Some("w:softHyphen") => text.push('\u{ad}'),
            Some("w:sym") => {
                let font = child.attr("w:font").unwrap_or("");
                let char = child.attr("w:char").unwrap_or("");
                if let Some(glyph) = symbol_glyph(font, char) {
                    text += &glyph;
                    sym = match sym {
                        SymState::Unset => SymState::One {
                            font: font.to_owned(),
                            char: char.to_owned(),
                            glyph,
                        },
                        _ => SymState::Many,
                    };
                }
            }
            _ => {}
        }
    }
    let mut image: Option<Map<String, Value>> = None;
    // The picture's data URL and those of its layers stand empty in `image` and
    // are set on the run: a JSON value would copy each one for every run.
    let mut image_url: Option<SharedStr> = None;
    let mut layer_urls: Vec<SharedStr> = Vec::new();
    if let Some(media) = media_by_rid {
        // Word wraps modern drawings in mc:AlternateContent (Choice + VML twin)
        let alternate = find_in(children, "mc:AlternateContent");
        let choice = alternate.and_then(|alternate| alternate.find_child("mc:Choice"));
        let drawing = find_in(children, "w:drawing")
            .or_else(|| choice.and_then(|choice| choice.find_child("w:drawing")));
        if let Some(drawing) = drawing {
            let drawing_xml = serialize(drawing);
            let r_id = js_regex!(r#"<a:blip[^>]*r:(?:embed|link)\s*=\s*["']([^"']+)["']"#)
                .exec(&drawing_xml)
                .and_then(|found| found.get(1));
            let data_url = r_id.and_then(|r_id| media.get(r_id));
            if let Some(data_url) = data_url {
                let mut img = Map::new();
                img.insert("dataUrl".to_owned(), Value::from(""));
                image_url = Some(data_url.clone());
                img.insert("xml".to_owned(), Value::from(drawing_xml.as_str()));
                if let Some(mut layers) = group_picture_layers(drawing, media) {
                    layer_urls = layers
                        .iter_mut()
                        .map(|layer| std::mem::take(&mut layer.data_url))
                        .collect();
                    img.insert("layers".to_owned(), json(&layers));
                }
                let extent_tag = js_regex!(r"<wp:extent[^>]*\/?>")
                    .exec(&drawing_xml)
                    .map_or("", |found| found.as_str());
                let dim = |found: Option<jscompat::JsMatch<'_>>| match found
                    .and_then(|m| m.get(1).map(str::to_owned))
                {
                    Some(digits) => to_number(&digits),
                    None => f64::NAN,
                };
                let cx = dim(js_regex!(r#"\bcx\s*=\s*["'](\d+)["']"#).exec(extent_tag));
                let cy = dim(js_regex!(r#"\bcy\s*=\s*["'](\d+)["']"#).exec(extent_tag));
                if cx > 0.0 {
                    img.insert("widthPx".to_owned(), num(emu_to_px(cx)));
                }
                if cy > 0.0 {
                    img.insert("heightPx".to_owned(), num(emu_to_px(cy)));
                }
                if let Some(border) = pic_border_of(&drawing_xml) {
                    img.insert("border".to_owned(), json(&border));
                }
                let xf = pic_transform_of(&drawing_xml);
                if let Some(rot) = xf.rot_deg {
                    img.insert("rotDeg".to_owned(), json(&rot));
                }
                if xf.flip_h == Some(true) {
                    img.insert("flipH".to_owned(), Value::Bool(true));
                }
                if xf.flip_v == Some(true) {
                    img.insert("flipV".to_owned(), Value::Bool(true));
                }
                // anchored (floating) picture kept as a run image: carry the wrap kind and anchor offsets
                for (key, value) in
                    super::convert::into_map(json(&run_picture_anchor_of(&drawing_xml)?))
                {
                    img.insert(key, value);
                }
                image = Some(img);
            }
        }
        // legacy VML picture (w:pict + v:imagedata) or an inline OLE embed (w:object)
        if image.is_none() {
            let mut picts: Vec<&XNode> =
                [find_in(children, "w:pict"), find_in(children, "w:object")]
                    .into_iter()
                    .flatten()
                    .collect();
            if let Some(choice) = choice {
                picts.extend(
                    [choice.find_child("w:pict"), choice.find_child("w:object")]
                        .into_iter()
                        .flatten(),
                );
            }
            for pict in picts {
                let pict_xml = serialize(pict);
                let r_id = js_regex!(r#"<v:imagedata[^>]*r:id="([^"]+)""#)
                    .exec(&pict_xml)
                    .and_then(|found| found.get(1));
                let data_url = r_id.and_then(|r_id| media.get(r_id));
                if let Some(data_url) = data_url {
                    let mut img = Map::new();
                    img.insert("dataUrl".to_owned(), Value::from(""));
                    image_url = Some(data_url.clone());
                    img.insert("xml".to_owned(), Value::from(pict_xml.as_str()));
                    let style = js_regex!(r#"<v:shape [^>]*style="([^"]*)""#)
                        .exec(&pict_xml)
                        .and_then(|found| found.get(1))
                        .unwrap_or("");
                    let w = parse_float(
                        js_regex!(r"(?:^|;)width:([\d.]+)pt")
                            .exec(style)
                            .and_then(|found| found.get(1))
                            .unwrap_or(""),
                    );
                    let h = parse_float(
                        js_regex!(r"(?:^|;)height:([\d.]+)pt")
                            .exec(style)
                            .and_then(|found| found.get(1))
                            .unwrap_or(""),
                    );
                    // w:object declares its size in twips when the v:shape style is absent
                    let obj_attrs = js_regex!(r"<w:object\b[^>]*>")
                        .exec(&pict_xml)
                        .map_or("", |found| found.as_str());
                    let w_tw = parse_int(
                        js_regex!(r#"w:dxaOrig="(\d+)""#)
                            .exec(obj_attrs)
                            .and_then(|found| found.get(1))
                            .unwrap_or(""),
                        Radix::Ten,
                    );
                    let h_tw = parse_int(
                        js_regex!(r#"w:dyaOrig="(\d+)""#)
                            .exec(obj_attrs)
                            .and_then(|found| found.get(1))
                            .unwrap_or(""),
                        Radix::Ten,
                    );
                    if w > 0.0 {
                        img.insert("widthPx".to_owned(), num(math_round((w / 72.0) * 96.0)));
                    } else if w_tw > 0.0 {
                        img.insert("widthPx".to_owned(), num(math_round(w_tw / 15.0)));
                    }
                    if h > 0.0 {
                        img.insert("heightPx".to_owned(), num(math_round((h / 72.0) * 96.0)));
                    } else if h_tw > 0.0 {
                        img.insert("heightPx".to_owned(), num(math_round(h_tw / 15.0)));
                    }
                    image = Some(img);
                    break;
                }
                if let Some(hr_rect) =
                    js_regex!(r#"<v:rect\b[^>]*\bo:hr="t"[^>]*>"#).exec(&pict_xml)
                {
                    let mut img = Map::new();
                    img.insert("dataUrl".to_owned(), Value::from(""));
                    img.insert("xml".to_owned(), Value::from(pict_xml.as_str()));
                    img.insert("rule".to_owned(), json(&vml_hr_rule(hr_rect.as_str())));
                    image = Some(img);
                    break;
                }
                // textless inline VML geometry: floating shapes belong to extractTextboxes
                if pict.name() == Some("w:pict")
                    && !js_regex!(r"position:\s*absolute").test(&pict_xml)
                    && let Some(shape) = vml_shape_svg(&pict_xml, vml_shape_types)
                {
                    let mut img = Map::new();
                    img.insert("dataUrl".to_owned(), Value::from(shape.data_url.as_str()));
                    img.insert("xml".to_owned(), Value::from(pict_xml.as_str()));
                    img.insert("widthPx".to_owned(), json(&shape.width_px));
                    img.insert("heightPx".to_owned(), json(&shape.height_px));
                    if let Some(rot) = vml_rotation_deg(&shape.style) {
                        img.insert("rotDeg".to_owned(), num(rot));
                    }
                    image = Some(img);
                    break;
                }
            }
        }
    }
    if text.is_empty() && image.is_none() {
        return Ok(None);
    }

    let r_pr = find_in(children, "w:rPr");
    let mut run = Run::default();
    run.text.set(text);
    // only a run that is nothing but one w:sym stays a symbol run
    if let SymState::One { font, char, glyph } = sym
        && run.text.as_deref() == Some(glyph.as_str())
    {
        run.sym.set(RunSym { font, char });
    }
    if let Some(image) = image {
        let img_model: RunImage = model_of(Value::Object(image))?;
        run.image.set(img_model);
        if let Some(image_url) = image_url {
            put_picture_urls(
                &mut run,
                PictureUrls {
                    image: image_url,
                    layers: layer_urls,
                },
            );
        }
    }
    if let Some(link) = link {
        run.link.set(link.clone());
    }
    let raw_r_pr = r_pr.map(serialize);
    if let Some(raw) = raw_r_pr {
        run.raw_r_pr.set(raw);
    }
    // the chain-resolved view: rtl selection, inherited hidden text and borders
    let key = run.raw_r_pr.as_deref().unwrap_or("");
    let eff = effective_run_of(res, r_pr, key).clone();
    run.effective.set(run_eff_to_model(&eff)?);
    if eff.cs {
        run.cs.set(true);
    }
    if eff.vanish {
        run.vanish.set(true);
    }
    if let Some(bdr) = &eff.bdr {
        run.bdr.set(run_bdr_to_model(bdr));
    }
    let mut direct_h_ansi: Option<String> = None;
    if let Some(r_pr) = r_pr {
        let styles = &res.rctx.styles;
        let r_style = child_attr(r_pr, "w:rStyle", "w:val");
        if let Some(r_style) = truthy(r_style) {
            run.style_id.set(r_style.to_owned());
        }
        // w:specVanish (style separator) keeps the run visible
        let vanish_own = if on_off_of(r_pr, "w:specVanish") == Some(true) {
            None
        } else {
            on_off_of(r_pr, "w:vanish")
        };
        if let Some(vanish_own) = vanish_own {
            run.vanish_own.set(vanish_own);
        }
        let style_of = |id: Option<&str>| {
            truthy(id)
                .and_then(|id| styles.get(id))
                .and_then(|style| style.display.as_ref())
        };
        let ea_lang = child_attr(r_pr, "w:lang", "w:eastAsia")
            .map(str::to_owned)
            .or_else(|| style_of(r_style).and_then(|d| (*d.east_asia_lang).clone()));
        if let Some(ea_lang) = ea_lang.filter(|s| !s.is_empty()) {
            run.east_asia_lang.set(ea_lang);
        }
        let inherited_rtl = style_of(r_style).and_then(|d| *d.rtl).or(res.para_rtl);
        // Set direct run format fields in exact DirectRunFormat declaration order
        let df = direct_run_format(&eff);
        if let Some(v) = df.bold {
            run.bold.set(v);
        }
        if let Some(v) = df.italic {
            run.italic.set(v);
        }
        if let Some(v) = df.underline {
            run.underline.set(v);
        }
        if let Some(v) = df.strike {
            run.strike.set(v);
        }
        if let Some(v) = df.size_half_points {
            run.size_half_points.set(v);
        }
        if let Some(v) = df.font {
            run.font.set(v);
        }
        if let Some(v) = df.east_asia_font {
            run.east_asia_font.set(v);
        }
        if let Some(v) = df.ea_slot_empty {
            run.ea_slot_empty.set(v);
        }
        if let Some(v) = df.font_ascii {
            run.font_ascii.set(v);
        }
        if let Some(v) = df.cs_font {
            run.cs_font.set(v);
        }
        if let Some(v) = df.char_spacing_twips {
            run.char_spacing_twips.set(v);
        }
        if let Some(v) = df.kern_half_points {
            run.kern_half_points.set(v);
        }
        if let Some(v) = df.caps {
            run.caps.set(match v {
                "all" => RunCaps::All,
                "small" => RunCaps::Small,
                "none" => RunCaps::None,
                other => RunCaps::Unlisted(Arc::new(other.to_owned())),
            });
        }
        if let Some(v) = df.vert_align {
            run.vert_align.set(match v {
                "superscript" => RunVertAlign::Superscript,
                "subscript" => RunVertAlign::Subscript,
                other => RunVertAlign::Unlisted(Arc::new(other.to_owned())),
            });
        }
        if let Some(collector) = &res.diff {
            let legacy = json(&super::runs::legacy_direct_run_format(
                r_pr,
                eff.cs,
                theme_fonts,
            ));
            let resolved = json(&run);
            let keys: Vec<String> = DIRECT_RUN_KEYS
                .iter()
                .map(|key| (*key).to_owned())
                .collect();
            let text_str = run.text.as_deref().unwrap_or("");
            let units: Vec<u16> = text_str.encode_utf16().take(40).collect();
            let shown = String::from_utf16_lossy(&units);
            for diff in crate::resolve::shadow_compare(Some(&legacy), Some(&resolved), Some(&keys))
            {
                collector.borrow_mut().push(super::context::ShadowDiff {
                    surface: "run",
                    key: diff.key,
                    old: diff.old,
                    eff: diff.eff,
                    text: shown.clone(),
                });
            }
        }
        let color = color_from(Some(r_pr), theme)
            .filter(|c| !c.is_empty())
            .or_else(|| w14_text_fill_hex(r_pr, theme).filter(|c| !c.is_empty()))
            .or_else(|| auto_color_of(Some(r_pr)).map(str::to_owned));
        let has_theme_color = color.is_some()
            && theme.is_some()
            && truthy(child_attr(r_pr, "w:color", "w:themeColor")).is_some();
        if let Some(color) = color {
            if has_theme_color {
                run.color.set(color.clone());
                run.theme_color.set(color);
            } else {
                run.color.set(color);
            }
        }
        let empty = XNode::empty();
        let rf_node = r_pr.find_child("w:rFonts").unwrap_or(&empty);
        let rf = themed_r_fonts(rf_node, theme_fonts);
        direct_h_ansi = rf.h_ansi;
        // record which resolved values came from theme refs (per winning slot)
        let font_themed = if rf.east_asia.is_some() {
            rf.themed.east_asia
        } else {
            rf.themed.ascii
        };
        let font_ascii_themed = rf.themed.ascii;
        let run_font = run.font.as_deref().filter(|f| !f.is_empty());
        let run_font_ascii = run.font_ascii.as_deref().filter(|f| !f.is_empty());
        if (font_themed && run_font.is_some()) || (font_ascii_themed && run_font_ascii.is_some()) {
            let themed = RunThemeRFonts {
                font: if font_themed {
                    run_font.map(str::to_owned)
                } else {
                    None
                },
                font_ascii: if font_ascii_themed {
                    run_font_ascii.map(str::to_owned)
                } else {
                    None
                },
            };
            run.theme_r_fonts.set(themed);
        }
        // complex-script slot: literal attribute only
        if let Some(cs) = truthy(rf_node.attr("w:cs")) {
            run.font_cs.set(cs.to_owned());
        }
        if let Some(rtl) = on_off_of(r_pr, "w:rtl") {
            run.rtl.set(rtl);
        }
        let w_scale = parse_int(child_attr(r_pr, "w:w", "w:val").unwrap_or(""), Radix::Ten);
        if w_scale > 0.0 && w_scale != 100.0 {
            run.char_scale_pct.set(JsNum(w_scale));
        }
        if let Some(highlight) =
            truthy(child_attr(r_pr, "w:highlight", "w:val")).filter(|h| *h != "none")
        {
            run.highlight.set(highlight.to_owned());
        }
        let shd_node = r_pr.find_child("w:shd");
        let shd_fill = shd_node.and_then(|shd| shd.attr("w:fill"));
        if let Some(fill) = truthy(shd_fill).filter(|fill| *fill != "auto") {
            run.shading.set(strip_hash(fill).to_owned());
        }
        let shd_display = shd_display_fill(shd_node, theme);
        if let Some(display) = shd_display.filter(|d| !d.is_empty())
            && Some(display.as_str()) != run.shading.as_deref()
        {
            run.shading_display.set(display);
        }
        if let Some(outline) = w14_text_outline_of(r_pr, theme) {
            run.text_outline.set(bridge(&outline)?);
        }
        if let Some((_, effect)) = TEXT_EFFECTS
            .iter()
            .find(|(tag, _)| on_off_of(r_pr, tag) == Some(true))
        {
            run.text_effect.set(effect.clone());
        }
        if let Some(dstrike) = on_off_of(r_pr, "w:dstrike") {
            run.dstrike.set(dstrike);
        }
        if let Some(glow) = w14_glow_of(r_pr, theme) {
            run.glow.set(bridge(&glow)?);
        }
        let position = parse_int(
            child_attr(r_pr, "w:position", "w:val").unwrap_or(""),
            Radix::Ten,
        );
        if position != 0.0 && !position.is_nan() {
            run.position_half_points.set(JsNum(position));
        }
        if let Some(em) = truthy(child_attr(r_pr, "w:em", "w:val")).filter(|em| *em != "none") {
            run.em.set(match em {
                "dot" => RunEm::Dot,
                "comma" => RunEm::Comma,
                "circle" => RunEm::Circle,
                "underDot" => RunEm::UnderDot,
                other => RunEm::Unlisted(Arc::new(other.to_owned())),
            });
        }
        if let Some(r_pr_change) = r_pr.find_child("w:rPrChange") {
            let old_r_pr = r_pr_change.find_child("w:rPr");
            let old = old_r_pr
                .map(|old| old_run_properties(old, inherited_rtl, theme))
                .unwrap_or_default();
            let mut change = Map::new();
            change.insert(
                "author".to_owned(),
                Value::from(r_pr_change.attr("w:author").unwrap_or("")),
            );
            for (attr, key) in [
                ("w:date", "date"),
                ("w16du:dateUtc", "dateUtc"),
                ("w:id", "id"),
            ] {
                if let Some(value) = truthy(r_pr_change.attr(attr)) {
                    change.insert(key.to_owned(), Value::from(value));
                }
            }
            if !old.is_empty() {
                change.insert(
                    "old".to_owned(),
                    Value::Object(old.into_iter().filter(|(_, v)| !v.is_null()).collect()),
                );
            }
            if let Some(old_r_pr) = old_r_pr {
                let inner: String = old_r_pr.children().iter().map(serialize).collect();
                change.insert("oldRPr".to_owned(), Value::from(inner));
            }
            let r_pr_change_model: RunRPrChange = model_of(Value::Object(change))?;
            run.r_pr_change.set(r_pr_change_model);
        }
    }
    // Symbol-encoded fonts: swap the glyph codes for their Unicode equivalents and drop the font
    let sym_font = run
        .font_ascii
        .as_deref()
        .or(direct_h_ansi.as_deref())
        .or(run.font.as_deref());
    if let Some(sym_font) = truthy(sym_font)
        && !run.sym.has_key()
        && let Some(decoded) = decode_symbol_text(sym_font, run.text.as_deref().unwrap_or(""), true)
    {
        run.text.set(decoded);
        run.font.delete();
        run.font_ascii.delete();
        run.font_cs.delete();
        if let Some(raw) = run.raw_r_pr.as_deref()
            && let Some(found) = js_regex!(r"<w:rFonts[^>]*\/>").exec(raw)
        {
            let stripped = format!("{}{}", &raw[..found.start()], &raw[found.end()..]);
            run.raw_r_pr.set(stripped);
        }
    }
    Ok(Some(run))
}
