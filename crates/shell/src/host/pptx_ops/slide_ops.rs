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
    is_finite_field, is_hex_digits, is_nonneg_int, is_obj_or_arr, is_true, map_str, nonempty_str,
    nonneg_int, nonnull, now_ms, num, num_field, num_v, obj, op_in, op_name, present, record,
    resolve_media_ext, resolve_slide_index, str_field, str_owned, string, text,
};

fn idx(i: usize) -> IpcValue {
    ipc_obj! { "index" => num_v(i as f64) }
}

fn section_value(s: SectionInfo) -> IpcValue {
    ipc_obj! {
        "id" => text(s.id),
        "name" => text(s.name),
        "slideIndices" => IpcValue::Array(s.slide_indices.into_iter().map(|i| num_v(i as f64)).collect()),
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

fn decode_json<T: jscompat::serde::de::DeserializeOwned>(value: &IpcValue) -> Result<T, String> {
    serde_json::from_value(json_value(value)?).map_err(|e| e.to_string())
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
            .is_some_and(|ps| {
                ps.iter().any(|p| {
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
    nonnull(field(op, "layout")) || nonnull(field(op, "layoutPath"))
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
        return nonneg_int(reference)
            .and_then(|i| layouts.get(i))
            .map(|found| found.path.clone())
            .ok_or_else(|| {
                format!(
                    "op \"{name}\": layout index {n} is out of range (0-{}). Layouts: [{available}].",
                    layouts.len() as isize - 1
                )
            });
    }
    let reference = reference
        .and_then(string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            format!("op \"{name}\" needs \"layout\": a layout name or 0-based index. Layouts: [{available}].")
        })?;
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
    map_str!(str_field(op, "kind")?,
        "none" => None, "morph" => Morph, "fade" => Fade, "push" => Push, "wipe" => Wipe,
        "split" => Split, "circle" => Circle, "cover" => Cover, "pull" => Pull,
        "dissolve" => Dissolve, "zoom" => Zoom, "random" => Random,
    )
}

fn is_slide_op(name: &str) -> bool {
    op_in(
        name,
        "deleteSlide duplicateSlide addBlankSlide addSlideWithLayout pasteSlide insertSlidePptx \
         moveSlide setSlideLayout setSlideSize setBackground setHidden setTransition \
         setAdvanceTime setNotes addComment deleteComment findReplace applyHeaderFooter \
         applyTheme setSections addSection renameSection removeSection moveSection",
    )
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    let name = op_name(op);
    is_slide_op(name).then(|| {
        match name {
            "applyHeaderFooter" => ensure_op!(
                is_obj_or_arr(field(op, "settings")),
                "op \"applyHeaderFooter\" needs \"settings\"."
            ),
            "applyTheme" => {
                ensure_op!(nonempty_str(op, "name").is_some(), "op \"applyTheme\" needs \"name\": the theme name.");
                let Some(IpcValue::Object(colors)) = field(op, "colors") else {
                    return Err("op \"applyTheme\" needs \"colors\": a scheme-slot → \"#RRGGBB\" record (dk1/lt1/dk2/lt2/accent1..6/hlink/folHlink).".into());
                };
                for (key, value) in colors {
                    ensure_op!(
                        string(value).is_some_and(|s| is_hex_digits(s.trim(), false)),
                        "op \"applyTheme\": colors.{key} must be a \"#RRGGBB\" string."
                    );
                }
            }
            "addComment" => {
                resolve_slide_index(ctx, op)?;
                ensure_op!(nonempty_str(op, "text").is_some(), "op \"addComment\" needs \"text\".");
                ensure_op!(nonempty_str(op, "author").is_some(), "op \"addComment\" needs \"author\".");
            }
            "deleteComment" => {
                resolve_slide_index(ctx, op)?;
                ensure_op!(
                    num_field(op, "authorId").is_some() && num_field(op, "idx").is_some(),
                    "op \"deleteComment\" needs \"authorId\" and \"idx\"."
                );
            }
            "setBackground" => {
                resolve_slide_index(ctx, op)?;
                match str_field(op, "kind") {
                    Some("solid") => check_color(op, "color")?,
                    Some("gradient") => {
                        check_color(op, "from")?;
                        check_color(op, "to")?;
                        ensure_op!(
                            !present(field(op, "angleDeg")) || is_finite_field(op, "angleDeg"),
                            "op \"setBackground\": \"angleDeg\" must be a finite number."
                        );
                    }
                    Some("image") => {
                        let source = field(op, "source").ok_or("op \"setBackground\" image needs \"source\": {bytes, ext} or {mediaPath}.")?;
                        ensure_op!(
                            field(source, "bytes").is_some() || nonempty_str(source, "mediaPath").is_some(),
                            "op \"setBackground\" image needs \"source\": {{bytes, ext}} or {{mediaPath}}."
                        );
                        if nonnull(field(source, "bytes")) {
                            decode_media_bytes(field(source, "bytes"), "setBackground", "source.bytes")?;
                            ensure_op!(
                                resolve_media_ext(field(source, "bytes"), field(source, "ext"), false).is_some(),
                                "op \"setBackground\" image needs \"source.ext\"."
                            );
                        }
                    }
                    Some("reset" | "graphics") => {}
                    _ => return Err("op \"setBackground\" needs \"kind\": solid/gradient/image/reset/graphics.".into()),
                }
            }
            "pasteSlide" => {
                ensure_op!(
                    num_field(op, "afterIndex").is_some(),
                    "op \"pasteSlide\" needs \"afterIndex\": the slide index to paste after."
                );
                if str_field(op, "mode") == Some("picture") {
                    ensure_op!(
                        nonempty_str(op, "png").is_some(),
                        "op \"pasteSlide\" mode \"picture\" needs \"png\": base64 slide bitmap."
                    );
                } else {
                    ensure_op!(
                        is_obj_or_arr(field(op, "bundle")),
                        "op \"pasteSlide\" needs \"bundle\": a copied slide bundle."
                    );
                }
            }
            "insertSlidePptx" => {
                let source = field(op, "source");
                ensure_op!(
                    matches!(source, Some(IpcValue::Object(_))) && source.and_then(|s| str_field(s, "slideXml")).is_some(),
                    "op \"insertSlidePptx\" needs \"source\": an extracted single-slide pptx (main-process payload)."
                );
                for f in ["rels", "media", "layoutChain"] {
                    ensure_op!(
                        source.and_then(|s| array_field(s, f)).is_some(),
                        "op \"insertSlidePptx\": \"source.{f}\" must be an array (may be empty)."
                    );
                }
                let total = ctx.opened.deck.slides.len();
                let at = field(op, "at");
                ensure_op!(
                    !nonnull(at) || num(at).is_some_and(|n| is_nonneg_int(n) && n <= total as f64),
                    "op \"insertSlidePptx\": \"at\" is out of range (0-{total})."
                );
                ensure_op!(
                    !is_true(op, "replace") || num(at).is_some_and(|n| n < total as f64),
                    "op \"insertSlidePptx\": \"replace\" needs \"at\" pointing at an existing slide."
                );
            }
            "setSections" => ensure_op!(array_field(op, "sections").is_some(), "op \"setSections\" needs \"sections\"."),
            "addSection" | "renameSection" | "removeSection" | "moveSection" => {}
            "findReplace" => {
                ensure_op!(nonempty_str(op, "find").is_some(), "op \"findReplace\" needs \"find\": a non-empty search string.");
                ensure_op!(str_field(op, "replace").is_some(), "op \"findReplace\" needs \"replace\".");
            }
            "setSlideSize" => ensure_op!(
                ["cx", "cy"].iter().all(|k| num_field(op, k).is_some_and(|n| n.is_finite() && n > 0.0)),
                "op \"setSlideSize\" needs \"cx\"/\"cy\" (EMU)."
            ),
            "addSlideWithLayout" => {
                if present(field(op, "target").and_then(|t| field(t, "slide"))) {
                    resolve_slide_index(ctx, op)?;
                }
                layout(op, ctx)?;
            }
            _ => {
                resolve_slide_index(ctx, op)?;
                match name {
                    "moveSlide" => ensure_op!(num_field(op, "to").is_some(), "op \"moveSlide\" needs \"to\": a slide index."),
                    "setSlideLayout" if has_layout(op) => {
                        layout(op, ctx)?;
                    }
                    "setTransition" => ensure_op!(
                        transition(op).is_some(),
                        "op \"setTransition\" needs \"kind\": one of [none, morph, fade, push, wipe, split, circle, cover, pull, dissolve, zoom, random]."
                    ),
                    "setAdvanceTime" => ensure_op!(
                        matches!(field(op, "ms"), Some(IpcValue::Null))
                            || num_field(op, "ms").is_some_and(|n| n.is_finite() && n >= 0.0),
                        "op \"setAdvanceTime\" needs \"ms\": non-negative milliseconds, or null to clear."
                    ),
                    "setNotes" => ensure_op!(str_field(op, "text").is_some(), "op \"setNotes\" needs \"text\"."),
                    _ => {}
                }
            }
        }
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    let name = op_name(op);
    is_slide_op(name).then(|| {
        let mut r = record(op);
        match name {
            "applyHeaderFooter" => {
                let settings = field(op, "settings").unwrap();
                let opts: HeaderFooterOptions = decode_json(settings)?;
                ensure_op!(
                    apply_header_footer(ctx.opened, &opts, None, now_ms()?)?,
                    "op \"applyHeaderFooter\": nothing changed (same settings as before)."
                );
                r.after = settings.clone();
                return Ok(r);
            }
            "applyTheme" => {
                let spec: ThemeSpec = decode_json(op)?;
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
                    "patched" => num_v(patched as f64),
                    "remapped" => num_v(remapped as f64),
                    "backgrounds" => num_v(backgrounds as f64),
                };
                return Ok(r);
            }
            "setBackground" => {
                let i = resolve_slide_index(ctx, op)?;
                let kind = str_field(op, "kind").unwrap();
                let mut after = vec![("kind", text(kind))];
                match kind {
                    "solid" => {
                        let color = str_owned(op, "color").unwrap();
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
                    ensure_op!(
                        len > 0 && after.is_finite() && after.fract() == 0.0,
                        "op \"pasteSlide\": no anchor slide for the bitmap."
                    );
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
                    let bundle: SlideBundle = decode_json(field(op, "bundle").unwrap())?;
                    let opts = PasteSlideOptions { keep_source_formatting: Some(str_field(op, "mode") == Some("source")) };
                    let created = paste_slide(ctx.opened, after, &bundle, Some(&opts))?
                        .ok_or("op \"pasteSlide\": the copied slide could not be pasted.")?;
                    r.after = idx(created);
                }
                return Ok(r);
            }
            "insertSlidePptx" => {
                let source: MergeSlideSource = decode_json(field(op, "source").unwrap())?;
                let total = ctx.opened.deck.slides.len();
                let created = merge_slide_from_source(ctx.opened, &source, &MergeSlideOptions::default())?
                    .ok_or("op \"insertSlidePptx\": the source page could not be merged.")?;
                let size = ctx.opened.deck.size;
                let slide = &mut ctx.opened.deck.slides[created];
                promote_slide_background(slide, &size);
                autofit_generated_text_boxes(slide);
                let id = slide_durable_id(slide);
                let at = num_field(op, "at").map(|n| n as usize);
                if let Some(at) = at.filter(|at| *at < total) {
                    ensure_op!(
                        move_slide(ctx.opened, total as f64, at as f64, &mut jscompat::random_uuid)?,
                        "op \"insertSlidePptx\": positioning the new page failed."
                    );
                }
                ensure_op!(
                    !is_true(op, "replace") || delete_slide(ctx.opened, (at.unwrap() + 1) as f64)?,
                    "op \"insertSlidePptx\": removing the replaced page failed."
                );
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
                    element_id: str_owned(op, "elementId"),
                    skip_withheld: Some(ctx.withhold),
                };
                let result = replace_all_in_deck(&mut ctx.opened.deck, find, replace, &opts)?;
                ensure_op!(
                    result.count > 0,
                    "op \"findReplace\": \"{find}\" was not found anywhere in the deck."
                );
                r.after = ipc_obj! {
                    "count" => num_v(result.count as f64),
                    "changedSlides" => IpcValue::Array(result.changed_slides.into_iter().map(|i| num_v(i as f64)).collect()),
                };
                return Ok(r);
            }
            "setSections" | "addSection" | "renameSection" | "removeSection" | "moveSection" => {
                let (id, label) = (str_field(op, "id").unwrap_or(""), str_field(op, "name").unwrap_or(""));
                if name == "setSections" {
                    let sections = array_field(op, "sections")
                        .unwrap()
                        .iter()
                        .map(|item| {
                            let values = array_field(item, "slideIndices").ok_or("invalid section slide indices")?;
                            let slide_indices = values
                                .iter()
                                .map(|v| nonneg_int(Some(v)).ok_or("invalid section slide index"))
                                .collect::<Result<Vec<_>, _>>()?;
                            Ok::<_, String>(SectionInfo {
                                id: str_field(item, "id").unwrap_or("").to_owned(),
                                name: str_field(item, "name").unwrap_or("").to_owned(),
                                slide_indices,
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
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
                let sections = result.ok_or_else(|| format!("op \"{name}\": the section change was rejected."))?;
                r.after = IpcValue::Array(sections.into_iter().map(section_value).collect());
                return Ok(r);
            }
            "setSlideSize" => {
                let (cx, cy) = (num_field(op, "cx").unwrap(), num_field(op, "cy").unwrap());
                r.before = ipc_obj! { "cx" => num_v(ctx.opened.deck.size.cx.0), "cy" => num_v(ctx.opened.deck.size.cy.0) };
                ensure_op!(
                    set_slide_size(ctx.opened, cx, cy)?,
                    "op \"setSlideSize\": the deck size could not be changed."
                );
                r.after = ipc_obj! { "cx" => num_v(cx), "cy" => num_v(cy) };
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
                let created = insert_slide_with_layout(ctx.opened, i, &path)?
                    .ok_or_else(|| format!("op \"addSlideWithLayout\": layout \"{path}\" could not be applied."))?;
                r.created = Some(vec![text(slide_durable_id(&ctx.opened.deck.slides[created]))]);
                r.after = ipc_obj! { "index" => num_v(i + 1.0), "layout" => text(path) };
            }
            "moveSlide" => {
                let to = num_field(op, "to").unwrap();
                ensure_op!(move_slide(ctx.opened, i, to, &mut jscompat::random_uuid)?, "op \"moveSlide\": cannot move slide {i} to {to}.");
                r.before = idx(i as usize);
                r.after = ipc_obj! { "index" => num_v(to) };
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
                    "authorId" => num_v(c.author_id.0), "author" => text(c.author),
                    "initials" => text(c.initials), "dt" => text(c.dt),
                    "idx" => num_v(c.idx.0), "text" => text(c.text),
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
    use super::super::registry::test_util::{deck, run};
    use super::*;

    fn operation(name: &str, slide: IpcValue, fields: Vec<(&str, IpcValue)>) -> IpcValue {
        let mut entries = vec![
            ("op", text(name)),
            ("target", ipc_obj! { "slide" => slide }),
        ];
        entries.extend(fields);
        obj(entries)
    }

    #[test]
    fn duplicate_move_by_durable_id_then_delete() {
        let mut deck = deck();
        let original = slide_durable_id(&deck.deck.slides[0]);
        assert!(
            run(
                &mut deck,
                vec![operation("duplicateSlide", num_v(0.0), vec![])]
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
                vec![("to", num_v(0.0))],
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
                num_v(0.0),
                vec![("layout", num_v(0.0))],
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
                    num_v(1.0),
                    vec![("layout", num_v(0.0))]
                )]
            )
            .applied
        );
        assert!(
            run(
                &mut deck,
                vec![operation(
                    "setSlideSize",
                    num_v(0.0),
                    vec![("cx", num_v(9000000.0)), ("cy", num_v(6000000.0))]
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
            vec![operation("deleteSlide", num_v(0.0), vec![])],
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
