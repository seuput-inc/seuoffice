use base64::Engine;
use jscompat::JsNum;
use pptx_engine::background_promote::promote_slide_background;
use pptx_engine::comments::{
    SlideCommentOptions, SlideCommentRef, add_slide_comment, delete_slide_comment,
};
use pptx_engine::deck::background::{self, BackgroundImageSource, SlideBackgroundFill};
use pptx_engine::deck::shape::autofit_generated_text_boxes;
use pptx_engine::deck::slide_props::{
    set_slide_advance_time, set_slide_hidden, set_slide_transition,
};
use pptx_engine::deck::slides::{
    DuplicateSlideOptions, MergeSlideOptions, MergeSlideSource, PasteSlideOptions, delete_slide,
    duplicate_slide, insert_blank_slide, insert_slide_with_layout, merge_slide_from_source,
    paste_slide, reset_slide_layout, set_slide_layout, set_slide_size,
};
use pptx_engine::deck::text::{ReplaceOptions, replace_all_in_deck};
use pptx_engine::deck::{commit_saved, materialize_slide, reparse_deck};
use pptx_engine::generate::{GradientFillPatch, SlideTransitionKind};
use pptx_engine::headerfooter::{HeaderFooterOptions, apply_header_footer};
use pptx_engine::identity::slide_durable_id;
use pptx_engine::insert::{NewPictureOptions, add_picture};
use pptx_engine::layout::list_slide_layouts;
use pptx_engine::notes::set_slide_notes;
use pptx_engine::sections::{
    SectionDirection, SectionInfo, add_section, move_section, move_slide, remove_section,
    rename_section, set_sections,
};
use pptx_engine::slide_transfer::SlideBundle;
use pptx_engine::theme_apply::{ThemeSpec, apply_theme_to_archive, remap_deck_colors};
use pptx_engine::types::{EmuRect, Fill, GradientFill, GradientPath, GradientStop, SlideElement};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, array_field, bool_field, decode_media_bytes, ensure_op, field, ipc_obj,
    is_hex_digits, is_true, nonempty_str, nonneg_int, nonnull, now_ms, num, num_field, obj,
    op_name, present, record, resolve_media_ext, resolve_slide_index, str_field, string, text,
};

fn idx(i: usize) -> IpcValue {
    ipc_obj! { "index" => IpcValue::Number(i as f64) }
}

fn section_value(s: SectionInfo) -> IpcValue {
    ipc_obj! {
        "id" => text(s.id),
        "name" => text(s.name),
        "slideIndices" => IpcValue::Array(s.slide_indices.into_iter().map(|i| IpcValue::Number(i as f64)).collect()),
    }
}

fn json_value(value: &IpcValue) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    Ok(match value {
        IpcValue::Null => Value::Null,
        IpcValue::Bool(b) => Value::Bool(*b),
        IpcValue::Number(n) => Value::Number(
            serde_json::Number::from_f64(*n).ok_or("non-finite number in slide payload")?,
        ),
        IpcValue::String(s) => Value::String(s.clone()),
        IpcValue::Bytes(_, b) => {
            Value::Array(b.iter().map(|v| Value::Number((*v).into())).collect())
        }
        IpcValue::Array(a) => Value::Array(a.iter().map(json_value).collect::<Result<_, _>>()?),
        IpcValue::Object(fields) => {
            let mut out = serde_json::Map::new();
            for (k, v) in fields {
                if !matches!(v, IpcValue::Undefined) {
                    out.insert(k.clone(), json_value(v)?);
                }
            }
            Value::Object(out)
        }
        _ => return Err("unsupported value in slide payload".into()),
    })
}

fn check_color(op: &IpcValue, key: &str) -> Result<(), String> {
    let value = field(op, key);
    if value
        .and_then(string)
        .is_some_and(|s| is_hex_digits(s.trim(), true))
    {
        return Ok(());
    }
    let display = value
        .and_then(|v| json_value(v).ok())
        .map(|v| v.to_string())
        .unwrap_or_else(|| "undefined".into());
    Err(format!(
        "op \"setBackground\": \"{key}\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\"), got {display}."
    ))
}

fn repaint(ctx: &mut OpContext<'_>, index: usize, fill: Fill) {
    let (cx, cy) = (ctx.opened.deck.size.cx.0, ctx.opened.deck.size.cy.0);
    let Some(elements) = ctx.opened.deck.slides[index].elements.as_mut() else {
        return;
    };
    for element in elements {
        let SlideElement::Text(t) = element else {
            continue;
        };
        if !matches!(
            t.fill.as_ref(),
            Some(Fill::Solid { .. } | Fill::Gradient(_))
        ) {
            continue;
        }
        let has_text = t
            .text
            .as_ref()
            .and_then(|b| b.paragraphs.as_ref())
            .is_some_and(|p| {
                p.iter().any(|p| {
                    p.runs.as_ref().is_some_and(|runs| {
                        runs.iter()
                            .any(|r| !r.text.as_deref().unwrap_or("").trim().is_empty())
                    })
                })
            });
        let Some(transform) = (!has_text).then(|| t.transform.as_ref()).flatten() else {
            continue;
        };
        let o = &transform.offset;
        if o.x.0 > cx * 0.05
            || o.x.0 + o.cx.0 < cx * 0.95
            || o.y.0 > cy * 0.05
            || o.y.0 + o.cy.0 < cy * 0.95
        {
            continue;
        }
        t.fill.set(fill.clone());
        t.dirty_fill.set(true);
    }
}

fn has_layout(op: &IpcValue) -> bool {
    ["layout", "layoutPath"]
        .iter()
        .any(|key| nonnull(field(op, key)))
}

fn layout(op: &IpcValue, ctx: &OpContext<'_>) -> Result<String, String> {
    let layouts = list_slide_layouts(&ctx.opened.archive);
    let available = layouts
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{i}: \"{}\"", l.name))
        .collect::<Vec<_>>()
        .join(", ");
    let name = op_name(op);
    let reference = if nonnull(field(op, "layout")) {
        field(op, "layout")
    } else {
        field(op, "layoutPath")
    };
    if let Some(n) = num(reference) {
        if let Some(found) = nonneg_int(reference).and_then(|i| layouts.get(i)) {
            return Ok(found.path.clone());
        }
        return Err(format!(
            "op \"{name}\": layout index {n} is out of range (0-{}). Layouts: [{available}].",
            layouts.len() as isize - 1
        ));
    }
    let Some(reference) = reference.and_then(string).filter(|s| !s.trim().is_empty()) else {
        return Err(format!(
            "op \"{name}\" needs \"layout\": a layout name or 0-based index. Layouts: [{available}]."
        ));
    };
    if let Some(found) = layouts.iter().find(|l| l.path == reference) {
        return Ok(found.path.clone());
    }
    let lower = reference.trim().to_lowercase();
    let matches: Vec<_> = layouts
        .iter()
        .filter(|l| l.name.to_lowercase() == lower)
        .collect();
    match matches.as_slice() {
        [found] => Ok(found.path.clone()),
        [] => Err(format!(
            "op \"{name}\": no layout \"{reference}\". Layouts: [{available}]."
        )),
        _ => Err(format!(
            "op \"{name}\": {} layouts are named \"{reference}\" — pass the index instead. Layouts: [{available}].",
            matches.len()
        )),
    }
}

fn transition(op: &IpcValue) -> Option<SlideTransitionKind> {
    use SlideTransitionKind::*;
    Some(match str_field(op, "kind")? {
        "none" => None,
        "morph" => Morph,
        "fade" => Fade,
        "push" => Push,
        "wipe" => Wipe,
        "split" => Split,
        "circle" => Circle,
        "cover" => Cover,
        "pull" => Pull,
        "dissolve" => Dissolve,
        "zoom" => Zoom,
        "random" => Random,
        _ => return Option::None,
    })
}

const NAMES: &[&str] = &[
    "deleteSlide",
    "duplicateSlide",
    "addBlankSlide",
    "addSlideWithLayout",
    "pasteSlide",
    "insertSlidePptx",
    "moveSlide",
    "setSlideLayout",
    "setSlideSize",
    "setBackground",
    "setHidden",
    "setTransition",
    "setAdvanceTime",
    "setNotes",
    "addComment",
    "deleteComment",
    "findReplace",
    "applyHeaderFooter",
    "applyTheme",
    "setSections",
    "addSection",
    "renameSection",
    "removeSection",
    "moveSection",
];

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    let name = op_name(op);
    NAMES.contains(&name).then(|| {
        match name {
            "applyHeaderFooter" if !matches!(field(op, "settings"), Some(IpcValue::Object(_) | IpcValue::Array(_))) => {
                return Err("op \"applyHeaderFooter\" needs \"settings\".".into());
            }
            "applyTheme" => {
                if nonempty_str(op, "name").is_none() {
                    return Err("op \"applyTheme\" needs \"name\": the theme name.".into());
                }
                let Some(IpcValue::Object(colors)) = field(op, "colors") else {
                    return Err("op \"applyTheme\" needs \"colors\": a scheme-slot → \"#RRGGBB\" record (dk1/lt1/dk2/lt2/accent1..6/hlink/folHlink).".into());
                };
                for (key, value) in colors {
                    if !string(value).is_some_and(|s| is_hex_digits(s.trim(), false)) {
                        return Err(format!("op \"applyTheme\": colors.{key} must be a \"#RRGGBB\" string."));
                    }
                }
            }
            "addComment" => {
                resolve_slide_index(ctx, op)?;
                if nonempty_str(op, "text").is_none() { return Err("op \"addComment\" needs \"text\".".into()); }
                if nonempty_str(op, "author").is_none() { return Err("op \"addComment\" needs \"author\".".into()); }
            }
            "deleteComment" => {
                resolve_slide_index(ctx, op)?;
                if num_field(op, "authorId").is_none() || num_field(op, "idx").is_none() {
                    return Err("op \"deleteComment\" needs \"authorId\" and \"idx\".".into());
                }
            }
            "setBackground" => {
                resolve_slide_index(ctx, op)?;
                match str_field(op, "kind") {
                    Some("solid") => check_color(op, "color")?,
                    Some("gradient") => {
                        check_color(op, "from")?;
                        check_color(op, "to")?;
                        if present(field(op, "angleDeg")) && !num_field(op, "angleDeg").is_some_and(f64::is_finite) {
                            return Err("op \"setBackground\": \"angleDeg\" must be a finite number.".into());
                        }
                    }
                    Some("image") => {
                        let source = field(op, "source").ok_or("op \"setBackground\" image needs \"source\": {bytes, ext} or {mediaPath}.")?;
                        if field(source, "bytes").is_none() && nonempty_str(source, "mediaPath").is_none() {
                            return Err("op \"setBackground\" image needs \"source\": {bytes, ext} or {mediaPath}.".into());
                        }
                        if nonnull(field(source, "bytes")) {
                            decode_media_bytes(field(source, "bytes"), "setBackground", "source.bytes")?;
                            if resolve_media_ext(field(source, "bytes"), field(source, "ext"), false).is_none() {
                                return Err("op \"setBackground\" image needs \"source.ext\".".into());
                            }
                        }
                    }
                    Some("reset" | "graphics") => {}
                    _ => return Err("op \"setBackground\" needs \"kind\": solid/gradient/image/reset/graphics.".into()),
                }
            }
            "pasteSlide" => {
                if num_field(op, "afterIndex").is_none() {
                    return Err("op \"pasteSlide\" needs \"afterIndex\": the slide index to paste after.".into());
                }
                if str_field(op, "mode") == Some("picture") {
                    if nonempty_str(op, "png").is_none() {
                        return Err("op \"pasteSlide\" mode \"picture\" needs \"png\": base64 slide bitmap.".into());
                    }
                } else if !matches!(field(op, "bundle"), Some(IpcValue::Object(_) | IpcValue::Array(_))) {
                    return Err("op \"pasteSlide\" needs \"bundle\": a copied slide bundle.".into());
                }
            }
            "insertSlidePptx" => {
                let source = field(op, "source");
                if !matches!(source, Some(IpcValue::Object(_))) || source.and_then(|s| str_field(s, "slideXml")).is_none() {
                    return Err("op \"insertSlidePptx\" needs \"source\": an extracted single-slide pptx (main-process payload).".into());
                }
                for f in ["rels", "media", "layoutChain"] {
                    if source.and_then(|s| array_field(s, f)).is_none() {
                        return Err(format!("op \"insertSlidePptx\": \"source.{f}\" must be an array (may be empty)."));
                    }
                }
                let total = ctx.opened.deck.slides.len();
                let at = field(op, "at");
                if nonnull(at) && !num(at).is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n <= total as f64) {
                    return Err(format!("op \"insertSlidePptx\": \"at\" is out of range (0-{total})."));
                }
                if is_true(op, "replace") && !num(at).is_some_and(|n| n < total as f64) {
                    return Err("op \"insertSlidePptx\": \"replace\" needs \"at\" pointing at an existing slide.".into());
                }
            }
            "setSections" if array_field(op, "sections").is_none() => {
                return Err("op \"setSections\" needs \"sections\".".into());
            }
            "applyHeaderFooter" | "setSections" | "addSection" | "renameSection" | "removeSection" | "moveSection" => {}
            "findReplace" => {
                if nonempty_str(op, "find").is_none() {
                    return Err("op \"findReplace\" needs \"find\": a non-empty search string.".into());
                }
                if str_field(op, "replace").is_none() {
                    return Err("op \"findReplace\" needs \"replace\".".into());
                }
            }
            "setSlideSize" => {
                if !["cx", "cy"].iter().all(|k| num_field(op, k).is_some_and(|n| n.is_finite() && n > 0.0)) {
                    return Err("op \"setSlideSize\" needs \"cx\"/\"cy\" (EMU).".into());
                }
            }
            "addSlideWithLayout" => {
                if present(field(op, "target").and_then(|t| field(t, "slide"))) {
                    resolve_slide_index(ctx, op)?;
                }
                layout(op, ctx)?;
            }
            _ => {
                resolve_slide_index(ctx, op)?;
                match name {
                    "moveSlide" if num_field(op, "to").is_none() => return Err("op \"moveSlide\" needs \"to\": a slide index.".into()),
                    "setSlideLayout" if has_layout(op) => { layout(op, ctx)?; }
                    "setTransition" if transition(op).is_none() => return Err("op \"setTransition\" needs \"kind\": one of [none, morph, fade, push, wipe, split, circle, cover, pull, dissolve, zoom, random].".into()),
                    "setAdvanceTime" if !matches!(field(op, "ms"), Some(IpcValue::Null)) && !num_field(op, "ms").is_some_and(|n| n.is_finite() && n >= 0.0) => {
                        return Err("op \"setAdvanceTime\" needs \"ms\": non-negative milliseconds, or null to clear.".into());
                    }
                    "setNotes" if str_field(op, "text").is_none() => return Err("op \"setNotes\" needs \"text\".".into()),
                    _ => {}
                }
            }
        }
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    let name = op_name(op);
    NAMES.contains(&name).then(|| {
        let mut r = record(op);
        match name {
            "applyHeaderFooter" => {
                let settings = field(op, "settings").unwrap();
                let opts: HeaderFooterOptions = serde_json::from_value(json_value(settings)?).map_err(|e| e.to_string())?;
                if !apply_header_footer(ctx.opened, &opts, None, now_ms()?)? {
                    return Err("op \"applyHeaderFooter\": nothing changed (same settings as before).".into());
                }
                r.after = settings.clone();
                return Ok(r);
            }
            "applyTheme" => {
                let spec: ThemeSpec = serde_json::from_value(json_value(op)?).map_err(|e| e.to_string())?;
                commit_saved(ctx.opened);
                let patched = apply_theme_to_archive(&mut ctx.opened.archive, &spec);
                let deck = pptx_engine::theme_apply::Deck {
                    slides: ctx.opened.deck.slides.iter().map(|s| pptx_engine::theme_apply::Slide {
                        path: s.path.as_deref().unwrap_or("").to_owned(),
                    }).collect(),
                };
                let remapped = remap_deck_colors(&mut ctx.opened.archive, &deck, &spec);
                let mut backgrounds = 0usize;
                if (patched > 0 || remapped > 0)
                    && let Some(lt1) = spec.colors.get("lt1").and_then(Option::as_deref).filter(|s| !s.is_empty())
                {
                    reparse_deck(ctx.opened)?;
                    let color = format!("#{}", lt1.strip_prefix('#').unwrap_or(lt1));
                    for i in 0..ctx.opened.deck.slides.len() {
                        if ctx.opened.deck.slides[i].background.is_some() { continue; }
                        background::set_slide_background(ctx.opened, i, &SlideBackgroundFill::Color(color.clone()))?;
                        materialize_slide(ctx.opened, i)?;
                        backgrounds += 1;
                    }
                }
                r.after = ipc_obj! {
                    "patched" => IpcValue::Number(patched as f64),
                    "remapped" => IpcValue::Number(remapped as f64),
                    "backgrounds" => IpcValue::Number(backgrounds as f64),
                };
                return Ok(r);
            }
            "setBackground" => {
                let i = resolve_slide_index(ctx, op)?;
                let kind = str_field(op, "kind").unwrap();
                let mut after = vec![("kind", text(kind))];
                match kind {
                    "solid" => {
                        let color = str_field(op, "color").unwrap().to_owned();
                        background::set_slide_background(ctx.opened, i, &SlideBackgroundFill::Color(color.clone()))?;
                        repaint(ctx, i, Fill::Solid { color });
                    }
                    "gradient" => {
                        let stops = vec![
                            GradientStop { pos: JsNum(0.0), color: str_field(op, "from").unwrap().into() },
                            GradientStop { pos: JsNum(1.0), color: str_field(op, "to").unwrap().into() },
                        ];
                        let radial = is_true(op, "radial");
                        let angle = JsNum((num_field(op, "angleDeg").unwrap_or(0.0) * 60000.0 + 0.5).floor());
                        let patch = GradientFillPatch {
                            stops: stops.clone(), angle: (!radial).then_some(angle),
                            radial: radial.then_some(true), path: None, fill_to: None,
                        };
                        background::set_slide_background(ctx.opened, i, &SlideBackgroundFill::Gradient(patch))?;
                        repaint(ctx, i, Fill::Gradient(GradientFill {
                            stops, angle: (!radial).then_some(angle), scaled: None,
                            path: radial.then_some(GradientPath::Circle), fill_to: None, tile_rect: None,
                        }));
                    }
                    "image" => {
                        let source = field(op, "source").unwrap();
                        let image = if nonnull(field(source, "bytes")) {
                            BackgroundImageSource::Bytes {
                                bytes: decode_media_bytes(field(source, "bytes"), "setBackground", "source.bytes")?,
                                ext: resolve_media_ext(field(source, "bytes"), field(source, "ext"), false).unwrap(),
                            }
                        } else {
                            BackgroundImageSource::MediaPath {
                                media_path: str_field(source, "mediaPath").unwrap_or("").into(),
                            }
                        };
                        let used = background::set_slide_background_image(ctx.opened, i, &image, Some(is_true(op, "tile")))?
                            .ok_or("op \"setBackground\": the image could not be landed.")?;
                        repaint(ctx, i, Fill::None);
                        after.push(("mediaPath", text(used)));
                    }
                    "reset" => background::reset_slide_background(ctx.opened, i)?,
                    _ => {
                        let hidden = is_true(op, "hidden");
                        background::set_slide_bg_graphics_hidden(ctx.opened, i, hidden)?;
                        after.push(("hidden", IpcValue::Bool(hidden)));
                    }
                }
                r.after = obj(after);
                return Ok(r);
            }
            "pasteSlide" => {
                let after = num_field(op, "afterIndex").unwrap();
                if str_field(op, "mode") == Some("picture") {
                    let len = ctx.opened.deck.slides.len();
                    if len == 0 || !after.is_finite() || after.fract() != 0.0 {
                        return Err("op \"pasteSlide\": no anchor slide for the bitmap.".into());
                    }
                    let anchor = after.max(0.0).min((len - 1) as f64) as usize;
                    let clean: String = str_field(op, "png")
                        .unwrap()
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '-' | '_'))
                        .map(|c| match c { '-' => '+', '_' => '/', _ => c })
                        .collect();
                    let data = base64::engine::general_purpose::STANDARD_NO_PAD
                        .decode(clean.trim_end_matches('='))
                        .map_err(|e| e.to_string())?;
                    let size = &ctx.opened.deck.size;
                    let opts = NewPictureOptions {
                        bytes: data, ext: "png".into(),
                        offset: EmuRect { x: JsNum(0.0), y: JsNum(0.0), cx: size.cx, cy: size.cy },
                        name: None, descr: None,
                    };
                    let picture = add_picture(ctx.opened, anchor, &opts, &jscompat::random_uuid(), now_ms()?)?
                        .ok_or("op \"pasteSlide\": the slide bitmap could not be placed.")?;
                    r.created = Some(vec![text(picture.id.as_deref().unwrap_or_default())]);
                    r.after = idx(anchor);
                } else {
                    let bundle: SlideBundle = serde_json::from_value(json_value(field(op, "bundle").unwrap())?)
                        .map_err(|e| e.to_string())?;
                    let opts = PasteSlideOptions { keep_source_formatting: Some(str_field(op, "mode") == Some("source")) };
                    let created = paste_slide(ctx.opened, after, &bundle, Some(&opts))?
                        .ok_or("op \"pasteSlide\": the copied slide could not be pasted.")?;
                    r.after = idx(created);
                }
                return Ok(r);
            }
            "insertSlidePptx" => {
                let source: MergeSlideSource = serde_json::from_value(json_value(field(op, "source").unwrap())?)
                    .map_err(|e| e.to_string())?;
                let total = ctx.opened.deck.slides.len();
                let created = merge_slide_from_source(ctx.opened, &source, &MergeSlideOptions::default())?
                    .ok_or("op \"insertSlidePptx\": the source page could not be merged.")?;
                let size = ctx.opened.deck.size;
                let slide = &mut ctx.opened.deck.slides[created];
                promote_slide_background(slide, &size);
                autofit_generated_text_boxes(slide);
                let id = slide_durable_id(slide);
                let at = num_field(op, "at").map(|n| n as usize);
                if let Some(at) = at.filter(|at| *at < total)
                    && !move_slide(ctx.opened, total as f64, at as f64, &mut jscompat::random_uuid)?
                {
                    return Err("op \"insertSlidePptx\": positioning the new page failed.".into());
                }
                if is_true(op, "replace") && !delete_slide(ctx.opened, (at.unwrap() + 1) as f64)? {
                    return Err("op \"insertSlidePptx\": removing the replaced page failed.".into());
                }
                r.created = Some(vec![text(id)]);
                r.after = idx(at.unwrap_or(total));
                return Ok(r);
            }
            "findReplace" => {
                let (find, replace) = (str_field(op, "find").unwrap(), str_field(op, "replace").unwrap());
                let opts = ReplaceOptions {
                    match_case: bool_field(op, "matchCase"),
                    first_only: bool_field(op, "firstOnly"),
                    slide_index: num_field(op, "slideIndex"),
                    element_id: str_field(op, "elementId").map(str::to_owned),
                    skip_withheld: Some(ctx.withhold),
                };
                let result = replace_all_in_deck(&mut ctx.opened.deck, find, replace, &opts)?;
                if result.count == 0 {
                    return Err(format!("op \"findReplace\": \"{find}\" was not found anywhere in the deck."));
                }
                r.after = ipc_obj! {
                    "count" => IpcValue::Number(result.count as f64),
                    "changedSlides" => IpcValue::Array(result.changed_slides.into_iter().map(|i| IpcValue::Number(i as f64)).collect()),
                };
                return Ok(r);
            }
            "setSections" | "addSection" | "renameSection" | "removeSection" | "moveSection" => {
                let (id, label) = (str_field(op, "id").unwrap_or(""), str_field(op, "name").unwrap_or(""));
                if name == "setSections" {
                    let items = array_field(op, "sections").unwrap();
                    let mut sections = Vec::with_capacity(items.len());
                    for item in items {
                        let values = array_field(item, "slideIndices").ok_or("invalid section slide indices")?;
                        let indices = values
                            .iter()
                            .map(|v| nonneg_int(Some(v)).ok_or_else(|| "invalid section slide index".to_owned()))
                            .collect::<Result<Vec<_>, _>>()?;
                        sections.push(SectionInfo {
                            id: str_field(item, "id").unwrap_or("").to_owned(),
                            name: str_field(item, "name").unwrap_or("").to_owned(),
                            slide_indices: indices,
                        });
                    }
                    set_sections(ctx.opened, &sections, &mut jscompat::random_uuid)?;
                    r.after = IpcValue::Bool(true);
                    return Ok(r);
                }
                let result = match name {
                    "addSection" => add_section(ctx.opened, num_field(op, "atSlideIndex").unwrap_or(f64::NAN), label, &mut jscompat::random_uuid)?,
                    "renameSection" => rename_section(ctx.opened, id, label, &mut jscompat::random_uuid)?,
                    "removeSection" => remove_section(ctx.opened, id, None, &mut jscompat::random_uuid)?,
                    _ => move_section(
                        ctx.opened,
                        id,
                        if str_field(op, "dir") == Some("up") { SectionDirection::Up } else { SectionDirection::Down },
                        &mut jscompat::random_uuid,
                    )?,
                };
                let Some(sections) = result else {
                    return Err(format!("op \"{name}\": the section change was rejected."));
                };
                r.after = IpcValue::Array(sections.into_iter().map(section_value).collect());
                return Ok(r);
            }
            "setSlideSize" => {
                let (cx, cy) = (num_field(op, "cx").unwrap(), num_field(op, "cy").unwrap());
                r.before = ipc_obj! { "cx" => IpcValue::Number(ctx.opened.deck.size.cx.0), "cy" => IpcValue::Number(ctx.opened.deck.size.cy.0) };
                if !set_slide_size(ctx.opened, cx, cy)? {
                    return Err("op \"setSlideSize\": the deck size could not be changed.".into());
                }
                r.after = ipc_obj! { "cx" => IpcValue::Number(cx), "cy" => IpcValue::Number(cy) };
                return Ok(r);
            }
            _ => {}
        }
        let i = if name == "addSlideWithLayout" && !present(field(op, "target").and_then(|t| field(t, "slide"))) {
            ctx.opened.deck.slides.len() as f64 - 1.0
        } else {
            resolve_slide_index(ctx, op)? as f64
        };
        match name {
            "deleteSlide" => {
                ensure_op!(delete_slide(ctx.opened, i)?, "op \"deleteSlide\": slide {i} could not be removed.");
                r.before = idx(i as usize);
            }
            "duplicateSlide" => {
                let opts = DuplicateSlideOptions { clear_text: Some(is_true(op, "clearText")) };
                ensure_op!(duplicate_slide(ctx.opened, i, Some(&opts))?.is_some(), "op \"duplicateSlide\": slide {i} could not be duplicated.");
                r.after = idx(i as usize + 1);
            }
            "addBlankSlide" => {
                ensure_op!(insert_blank_slide(ctx.opened, i)?.is_some(), "op \"addBlankSlide\": a blank slide could not be inserted after {i}.");
                r.after = idx(i as usize + 1);
            }
            "addSlideWithLayout" => {
                let path = layout(op, ctx)?;
                let Some(created) = insert_slide_with_layout(ctx.opened, i, &path)? else {
                    return Err(format!("op \"addSlideWithLayout\": layout \"{path}\" could not be applied."));
                };
                r.created = Some(vec![text(slide_durable_id(&ctx.opened.deck.slides[created]))]);
                r.after = ipc_obj! { "index" => IpcValue::Number(i + 1.0), "layout" => text(path) };
            }
            "moveSlide" => {
                let to = num_field(op, "to").unwrap();
                ensure_op!(move_slide(ctx.opened, i, to, &mut jscompat::random_uuid)?, "op \"moveSlide\": cannot move slide {i} to {to}.");
                r.before = idx(i as usize);
                r.after = ipc_obj! { "index" => IpcValue::Number(to) };
            }
            "setSlideLayout" => {
                let path = has_layout(op).then(|| layout(op, ctx)).transpose()?;
                let applied = match &path {
                    Some(path) => set_slide_layout(ctx.opened, i, path)?,
                    None => reset_slide_layout(ctx.opened, i)?,
                };
                ensure_op!(
                    applied.is_some(),
                    "op \"setSlideLayout\": layout {} could not be applied to slide {i}.",
                    path.as_ref().map_or_else(|| "(reset)".into(), |p| format!("\"{p}\""))
                );
                r.after = path.map(IpcValue::String).unwrap_or(IpcValue::Null);
            }
            "setHidden" => {
                let hidden = is_true(op, "hidden");
                set_slide_hidden(&mut ctx.opened.deck.slides[i as usize], hidden);
                r.after = IpcValue::Bool(hidden);
            }
            "setTransition" => {
                set_slide_transition(&mut ctx.opened.deck.slides[i as usize], transition(op).unwrap());
                r.after = field(op, "kind").unwrap().clone();
            }
            "setAdvanceTime" => {
                let ms = num_field(op, "ms").map(|n| (n + 0.5).floor());
                set_slide_advance_time(&mut ctx.opened.deck.slides[i as usize], ms);
                r.after = field(op, "ms").unwrap().clone();
            }
            "setNotes" => {
                let note = str_field(op, "text").unwrap();
                ensure_op!(set_slide_notes(ctx.opened, i as usize, note)?, "op \"setNotes\": notes for slide {i} could not be written.");
                r.after = text(note);
            }
            "addComment" => {
                let opts = SlideCommentOptions {
                    author: str_field(op, "author").unwrap().into(),
                    text: str_field(op, "text").unwrap().into(),
                    initials: None,
                };
                let dt = jscompat::to_iso_string(now_ms()?).ok_or("RangeError: Invalid time value")?;
                let c = add_slide_comment(ctx.opened, i as usize, &opts, &dt)?
                    .ok_or_else(|| format!("op \"addComment\": the comment could not be added to slide {i}."))?;
                r.after = ipc_obj! {
                    "authorId" => IpcValue::Number(c.author_id.0), "author" => text(c.author),
                    "initials" => text(c.initials), "dt" => text(c.dt),
                    "idx" => IpcValue::Number(c.idx.0), "text" => text(c.text),
                };
            }
            "deleteComment" => {
                let (author_id, idx) = (num_field(op, "authorId").unwrap(), num_field(op, "idx").unwrap());
                ensure_op!(
                    delete_slide_comment(ctx.opened, i as usize, &SlideCommentRef { author_id, idx })?,
                    "op \"deleteComment\": no comment (author {author_id}, #{idx}) on slide {i}."
                );
            }
            _ => unreachable!(),
        }
        Ok(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shell_ipc_d1::slides::engine::{TxnRequest, TxnResult};
    use std::collections::HashMap;

    fn deck() -> pptx_engine::deck::OpenedPptx {
        pptx_engine::deck::open_pptx(&pptx_engine::blank::create_blank_pptx(0.0).unwrap()).unwrap()
    }
    fn operation(name: &str, slide: IpcValue, fields: Vec<(&str, IpcValue)>) -> IpcValue {
        let mut entries = vec![
            ("op", text(name)),
            ("target", ipc_obj! { "slide" => slide }),
        ];
        entries.extend(fields);
        obj(entries)
    }
    fn run(deck: &mut pptx_engine::deck::OpenedPptx, ops: Vec<IpcValue>) -> TxnResult {
        super::super::run_txn(deck, &mut HashMap::new(), &TxnRequest::atomic(ops))
    }

    #[test]
    fn duplicate_move_by_durable_id_then_delete() {
        let mut deck = deck();
        let original = slide_durable_id(&deck.deck.slides[0]);
        assert!(
            run(
                &mut deck,
                vec![operation("duplicateSlide", IpcValue::Number(0.0), vec![])]
            )
            .applied
        );
        assert_eq!(deck.deck.slides.len(), 2);
        let duplicate = slide_durable_id(&deck.deck.slides[1]);
        assert_ne!(original, duplicate);
        let result = run(
            &mut deck,
            vec![operation(
                "moveSlide",
                text(&duplicate),
                vec![("to", IpcValue::Number(0.0))],
            )],
        );
        assert!(result.applied);
        assert_eq!(
            result.records.unwrap()[0].slide_id.as_deref(),
            Some(duplicate.as_str())
        );
        assert_eq!(slide_durable_id(&deck.deck.slides[0]), duplicate);
        assert!(
            run(
                &mut deck,
                vec![operation("deleteSlide", text(original), vec![])]
            )
            .applied
        );
        assert_eq!(deck.deck.slides.len(), 1);
    }

    #[test]
    fn layout_size_and_master_target_validation() {
        let mut deck = deck();
        let result = run(
            &mut deck,
            vec![operation(
                "addSlideWithLayout",
                IpcValue::Number(0.0),
                vec![("layout", IpcValue::Number(0.0))],
            )],
        );
        assert!(result.applied);
        assert_eq!(
            result.records.unwrap()[0].created.as_ref().unwrap().len(),
            1
        );
        assert!(
            run(
                &mut deck,
                vec![operation(
                    "setSlideLayout",
                    IpcValue::Number(1.0),
                    vec![("layout", IpcValue::Number(0.0))]
                )]
            )
            .applied
        );
        assert!(
            run(
                &mut deck,
                vec![operation(
                    "setSlideSize",
                    IpcValue::Number(0.0),
                    vec![
                        ("cx", IpcValue::Number(9000000.0)),
                        ("cy", IpcValue::Number(6000000.0))
                    ]
                )]
            )
            .applied
        );
        assert_eq!(deck.deck.size.cx.0, 9000000.0);
        let master = ipc_obj! {
            "op" => text("setHidden"),
            "target" => ipc_obj! { "part" => text("ppt/slideMasters/slideMaster1.xml") },
        };
        assert!(
            run(&mut deck, vec![master]).failures.unwrap()[0]
                .error
                .contains("cannot target a master/layout part")
        );
    }

    #[test]
    fn failed_atomic_delete_preserves_original_deck() {
        let mut deck = deck();
        let before = deck.deck.clone();
        let entries = deck.archive.entries().clone();
        let result = run(
            &mut deck,
            vec![operation("deleteSlide", IpcValue::Number(0.0), vec![])],
        );
        assert!(!result.applied);
        assert!(
            result.failures.unwrap()[0]
                .error
                .contains("could not be removed")
        );
        assert_eq!(deck.deck, before);
        assert!(deck.archive.entries().iter().eq(entries.iter()));
    }
}
