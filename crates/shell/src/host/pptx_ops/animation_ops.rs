use jscompat::{JsNum, js_regex};
use pptx_engine::animation::{
    self, AnimClass, AnimDirection, AnimEffectKind as Effect, AnimTrigger, MediaKind,
    SlideAnimation,
};
use pptx_engine::types::{MediaKind as PictureMediaKind, SlideElement};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, element_type_name, ensure_op, field, ipc_obj, is_nonneg_int, map_str, nonneg_int,
    nonnull_field, num, num_v, obj, op_name, opt_field, present, push_opt, record, resolve_element,
    resolve_slide, string, text,
};

const EFFECTS: &[(&str, Effect)] = &[
    ("appear", Effect::Appear),
    ("fade", Effect::Fade),
    ("flyIn", Effect::FlyIn),
    ("wipe", Effect::Wipe),
    ("wipeDown", Effect::WipeDown),
    ("splitIn", Effect::SplitIn),
    ("bounce", Effect::Bounce),
    ("flipIn", Effect::FlipIn),
    ("zoom", Effect::Zoom),
    ("pulse", Effect::Pulse),
    ("spin", Effect::Spin),
    ("grow", Effect::Grow),
    ("teeter", Effect::Teeter),
    ("disappear", Effect::Disappear),
    ("fadeOut", Effect::FadeOut),
    ("flyOut", Effect::FlyOut),
    ("wipeOut", Effect::WipeOut),
    ("shrink", Effect::Shrink),
    ("zoomOut", Effect::ZoomOut),
    ("motionPath", Effect::MotionPath),
    ("mediaPause", Effect::MediaPause),
    ("mediaPlay", Effect::MediaPlay),
    ("mediaStop", Effect::MediaStop),
];

fn names() -> String {
    EFFECTS
        .iter()
        .map(|(n, _)| *n)
        .collect::<Vec<_>>()
        .join(", ")
}
fn effect_name(effect: Effect) -> &'static str {
    EFFECTS
        .iter()
        .find(|(_, e)| *e == effect)
        .expect("named effect")
        .0
}
fn folded(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(char::is_ascii_lowercase)
        .collect()
}
fn anim_class_name(class: AnimClass) -> &'static str {
    match class {
        AnimClass::Entrance => "entrance",
        AnimClass::Emphasis => "emphasis",
        AnimClass::Exit => "exit",
        AnimClass::Path => "path",
        AnimClass::Media => "media",
    }
}

fn sequence(op: &IpcValue, key: &str, required: bool) -> Result<Option<usize>, String> {
    let value = field(op, key);
    if !present(value) {
        ensure_op!(
            !required,
            "op \"{}\" needs \"{key}\": a 0-based timeline position.",
            op_name(op)
        );
        return Ok(None);
    }
    nonneg_int(value).map(Some).ok_or_else(|| {
        format!(
            "op \"{}\": \"{key}\" must be a 0-based integer timeline position.",
            op_name(op)
        )
    })
}

fn milliseconds(op: &IpcValue, key: &str, fallback: f64) -> Result<JsNum, String> {
    let value = nonnull_field(op, &format!("{key}Ms")).or_else(|| field(op, key));
    if !present(value) {
        return Ok(JsNum(fallback));
    }
    num(value)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| JsNum(jscompat::math_round(n)))
        .ok_or_else(|| {
            format!(
                "op \"{}\": \"{key}\" must be >= 0 milliseconds.",
                op_name(op)
            )
        })
}

fn parse_effect(op: &IpcValue) -> Result<Option<Effect>, String> {
    let Some(value) = opt_field(op, "effect") else {
        return Ok(None);
    };
    let s = string(value).ok_or_else(|| {
        format!(
            "op \"{}\": \"effect\" must be one of [{}].",
            op_name(op),
            names()
        )
    })?;
    let lower = folded(s);
    let direct = EFFECTS
        .iter()
        .find(|(name, _)| *name == s || name.to_lowercase() == lower)
        .map(|(_, e)| *e);
    let alias = map_str!(lower.as_str(),
        "fly" | "flyin" | "float" | "floatin" => Effect::FlyIn, "fadein" => Effect::Fade,
        "wipein" => Effect::Wipe, "split" => Effect::SplitIn, "flip" => Effect::FlipIn,
        "zoomin" => Effect::Zoom, "fadeout" => Effect::FadeOut, "flyout" => Effect::FlyOut,
        "wipeout" => Effect::WipeOut, "zoomout" => Effect::ZoomOut,
        "path" | "motion" => Effect::MotionPath, "play" => Effect::MediaPlay,
        "pause" => Effect::MediaPause, "stop" => Effect::MediaStop,
    );
    direct.or(alias).map(Some).ok_or_else(|| {
        format!(
            "op \"{}\": unknown effect {}. Use one of [{}].",
            op_name(op),
            serde_json::to_string(s).unwrap_or_default(),
            names()
        )
    })
}

fn preset(op: &IpcValue, spid: f64) -> Result<Option<(String, String)>, String> {
    let Some(value) = opt_field(op, "presetXml") else {
        return Ok(None);
    };
    let xml = string(value).unwrap_or("").trim();
    let name = op_name(op);
    ensure_op!(
        js_regex!(r"^<p:par\b[\s\S]*</p:par>$").test(xml),
        "op \"{name}\": \"presetXml\" must be one effect <p:par>…</p:par> block as PowerPoint writes it inside the main sequence."
    );
    let class = js_regex!(r#"<p:cTn\b[^>]*\bpresetClass="([^"]*)""#)
        .exec(xml)
        .and_then(|m| m.get(1).map(str::to_owned));
    ensure_op!(
        class.as_deref().is_some_and(|c| !c.is_empty())
            && js_regex!(r#"<p:cTn\b[^>]*\bpresetID="\d+""#).test(xml),
        "op \"{name}\": \"presetXml\" needs a <p:cTn> with presetID and presetClass attributes."
    );
    let ids: Vec<f64> = js_regex!(r#"<p:spTgt\s[^>]*\bspid="(\d+)""#, "g")
        .find_iter(xml)
        .filter_map(|m| m.get(1).and_then(|s| s.parse().ok()))
        .collect();
    ensure_op!(
        !ids.is_empty() && ids.iter().all(|id| *id == spid),
        "op \"{name}\": every <p:spTgt spid> in \"presetXml\" must be {spid} (the target element's shape id); found [{}].",
        ids.iter()
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    ensure_op!(
        js_regex!(r"<p:par\b", "g").find_iter(xml).count()
            == js_regex!(r"</p:par>", "g").find_iter(xml).count(),
        "op \"{name}\": \"presetXml\" is not balanced."
    );
    Ok(Some((xml.to_owned(), class.unwrap_or_default())))
}

fn build(op: &IpcValue, el: &SlideElement) -> Result<SlideAnimation, String> {
    let name = op_name(op);
    let id = pptx_engine::with_element!(el, e => e.id.as_deref().unwrap_or_default());
    let spid = animation::element_spid(el)
        .ok_or_else(|| format!("op \"{name}\": element \"{id}\" has no shape id to animate."))?;
    let preset = preset(op, spid.0)?;
    let effect = match parse_effect(op)? {
        Some(effect) => effect,
        None => match preset.as_ref().map(|(_, cls)| cls.as_str()) {
            Some("emph") => Effect::Pulse,
            Some("exit") => Effect::FadeOut,
            Some("path") => Effect::MotionPath,
            Some("mediacall") => Effect::MediaPlay,
            Some(_) => Effect::Fade,
            None => {
                return Err(format!(
                    "op \"{name}\" needs \"effect\": one of [{}] (or \"presetXml\").",
                    names()
                ));
            }
        },
    };
    if let Some(value) = opt_field(op, "kind") {
        let want = string(value).unwrap_or("");
        let have = anim_class_name(animation::anim_class_of(effect));
        if want != have && !(want == "motion" && have == "path") {
            let matching = EFFECTS
                .iter()
                .filter(|(_, e)| anim_class_name(animation::anim_class_of(*e)) == want)
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "op \"{name}\": \"{}\" is an {have} effect, not {want}; pick an effect of that class ({}).",
                effect_name(effect),
                if matching.is_empty() {
                    "none"
                } else {
                    &matching
                }
            ));
        }
    }
    let trigger = match opt_field(op, "trigger") {
        None => AnimTrigger::OnClick,
        Some(v) => string(v)
            .and_then(|s| map_str!(folded(s).as_str(),
                "onclick" | "click" => AnimTrigger::OnClick,
                "withprev" | "withprevious" | "with" => AnimTrigger::WithPrev,
                "afterprev" | "afterprevious" | "after" => AnimTrigger::AfterPrev,
            ))
            .ok_or_else(|| format!("op \"{name}\": \"trigger\" must be one of [onClick, withPrev, afterPrev] (default onClick)."))?,
    };
    let default = match effect {
        Effect::Appear
        | Effect::Disappear
        | Effect::MediaPlay
        | Effect::MediaPause
        | Effect::MediaStop => 0.0,
        Effect::Spin | Effect::Grow | Effect::Bounce | Effect::MotionPath => 2000.0,
        Effect::Pulse | Effect::Teeter => 1000.0,
        _ => 500.0,
    };
    let duration_ms = milliseconds(op, "duration", default)?;
    let delay_ms = milliseconds(op, "delay", 0.0)?;
    let media_kind = if animation::is_media_effect(effect) {
        match el {
            SlideElement::Picture(p) if p.media.is_some() => {
                Some(match p.media.as_ref().unwrap().kind {
                    PictureMediaKind::Video => MediaKind::Video,
                    PictureMediaKind::Audio => MediaKind::Audio,
                })
            }
            _ => {
                return Err(format!(
                    "op \"{name}\": \"{}\" only applies to a video or audio element; \"{id}\" is a {}.",
                    effect_name(effect),
                    element_type_name(el.element_type())
                ));
            }
        }
    } else {
        None
    };
    let direction = opt_field(op, "direction")
        .map(|value| {
            let d = string(value)
                .and_then(|s| map_str!(s, "top" => AnimDirection::Top, "bottom" => AnimDirection::Bottom, "left" => AnimDirection::Left, "right" => AnimDirection::Right))
                .ok_or_else(|| format!("op \"{name}\": \"direction\" must be one of [top, bottom, left, right]."))?;
            ensure_op!(
                matches!(effect, Effect::FlyIn | Effect::FlyOut | Effect::Wipe | Effect::WipeOut),
                "op \"{name}\": \"direction\" only applies to flyIn/flyOut/wipe/wipeOut, not {}.",
                effect_name(effect)
            );
            Ok::<_, String>(d)
        })
        .transpose()?;
    let paragraph = opt_field(op, "paragraph")
        .map(|v| {
            num(Some(v))
                .filter(|n| is_nonneg_int(*n))
                .map(JsNum)
                .ok_or_else(|| {
                    format!("op \"{name}\": \"paragraph\" must be a 0-based paragraph index.")
                })
        })
        .transpose()?;
    let motion_path = opt_field(op, "motionPath")
        .map(|value| {
            let path = string(value).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                format!("op \"{name}\": \"motionPath\" must be an SVG-like path (M/L/C/Z, coordinates 0..1 of the slide).")
            })?;
            ensure_op!(effect == Effect::MotionPath, "op \"{name}\": \"motionPath\" only applies to effect \"motionPath\".");
            Ok::<_, String>(path.to_owned())
        })
        .transpose()?;
    Ok(SlideAnimation {
        spid,
        effect,
        trigger,
        duration_ms,
        delay_ms,
        direction,
        preset_xml: preset.map(|p| p.0),
        preset: None,
        paragraph,
        motion_path,
        media_kind,
    })
}

fn range(anims: &[SlideAnimation]) -> String {
    if anims.is_empty() {
        "empty (no animations on this slide)".to_owned()
    } else {
        format!("0-{}", anims.len() - 1)
    }
}
fn count_fields(key: &str, value: usize, count: usize) -> IpcValue {
    ipc_obj! { key => num_v(value as f64), "count" => num_v(count as f64) }
}
fn animation_value(a: &SlideAnimation) -> IpcValue {
    let mut v = vec![
        ("spid", num_v(a.spid.0)),
        ("effect", text(effect_name(a.effect))),
        (
            "trigger",
            text(match a.trigger {
                AnimTrigger::OnClick => "onClick",
                AnimTrigger::WithPrev => "withPrev",
                AnimTrigger::AfterPrev => "afterPrev",
            }),
        ),
        ("durationMs", num_v(a.duration_ms.0)),
        ("delayMs", num_v(a.delay_ms.0)),
    ];
    push_opt!(v,
        "direction" => a.direction.map(|d| text(match d { AnimDirection::Top => "top", AnimDirection::Bottom => "bottom", AnimDirection::Left => "left", AnimDirection::Right => "right" })),
        "presetXml" => a.preset_xml.as_deref().map(text),
        "preset" => a.preset.as_ref().map(|p| ipc_obj! { "id" => num_v(p.id.0), "cls" => text(&p.cls), "sub" => num_v(p.sub.0) }),
        "paragraph" => a.paragraph.map(|p| num_v(p.0)),
        "motionPath" => a.motion_path.as_deref().map(text),
        "mediaKind" => a.media_kind.map(|k| text(match k { MediaKind::Video => "video", MediaKind::Audio => "audio" })),
    );
    obj(v)
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    Some(match op_name(op) {
        "addAnimation" => (|| {
            let (target, index) = resolve_element(ctx, op, false)?;
            build(op, ctx.element(&target, index))?;
            sequence(op, "after", false)?;
            Ok(())
        })(),
        "removeAnimation" => (|| {
            if sequence(op, "seq", false)?.is_some() {
                resolve_slide(ctx, op, false)?;
            } else {
                resolve_element(ctx, op, false)?;
            }
            Ok(())
        })(),
        "reorderAnimation" => (|| {
            resolve_slide(ctx, op, false)?;
            sequence(op, "seq", true)?;
            sequence(op, "to", true)?;
            Ok(())
        })(),
        _ => return None,
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    matches!(op_name(op), "addAnimation" | "removeAnimation" | "reorderAnimation").then(|| {
        let mut result = record(op);
        match op_name(op) {
            "addAnimation" => {
                let (target, index) = resolve_element(ctx, op, false)?;
                let anim = build(op, ctx.element(&target, index))?;
                let mut anims = animation::get_slide_animations(ctx.slide(&target));
                let after = sequence(op, "after", false)?;
                if let Some(n) = after {
                    ensure_op!(
                        n < anims.len(),
                        "op \"addAnimation\": \"after\" {n} is past the timeline ({}); omit it to append.",
                        range(&anims)
                    );
                }
                let seq = after.map_or(anims.len(), |n| n + 1);
                anims.insert(seq, anim);
                animation::set_slide_animations(ctx.slide_mut(&target), &anims)?;
                result.after = count_fields("seq", seq, anims.len());
            }
            "removeAnimation" => {
                let seq = sequence(op, "seq", false)?;
                let (target, spid) = if seq.is_some() {
                    (resolve_slide(ctx, op, false)?, None)
                } else {
                    let (target, index) = resolve_element(ctx, op, false)?;
                    let spid = animation::element_spid(ctx.element(&target, index));
                    (target, spid)
                };
                let mut anims = animation::get_slide_animations(ctx.slide(&target));
                if let Some(seq) = seq {
                    ensure_op!(
                        seq < anims.len(),
                        "op \"removeAnimation\": no animation at seq {seq}; the timeline is {}.",
                        range(&anims)
                    );
                    result.before = animation_value(&anims.remove(seq));
                    animation::set_slide_animations(ctx.slide_mut(&target), &anims)?;
                    result.after = count_fields("removed", 1, anims.len());
                } else {
                    let old = anims.len();
                    anims.retain(|a| Some(a.spid) != spid);
                    if old != anims.len() {
                        animation::set_slide_animations(ctx.slide_mut(&target), &anims)?;
                    }
                    result.after = count_fields("removed", old - anims.len(), anims.len());
                }
            }
            "reorderAnimation" => {
                let target = resolve_slide(ctx, op, false)?;
                let (seq, to) = (sequence(op, "seq", true)?.unwrap_or_default(), sequence(op, "to", true)?.unwrap_or_default());
                let mut anims = animation::get_slide_animations(ctx.slide(&target));
                ensure_op!(
                    seq < anims.len() && to < anims.len(),
                    "op \"reorderAnimation\": seq/to must be inside the timeline ({}).",
                    range(&anims)
                );
                if seq != to {
                    let item = anims.remove(seq);
                    anims.insert(to, item);
                    animation::set_slide_animations(ctx.slide_mut(&target), &anims)?;
                }
                result.after = count_fields("seq", to, anims.len());
            }
            _ => unreachable!(),
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::super::registry::test_util::{deck, target};
    use super::*;
    use pptx_engine::types::Slide;

    fn op(fields: Vec<(&str, IpcValue)>) -> IpcValue {
        let mut entries = vec![("op", text("addAnimation"))];
        entries.extend(fields);
        obj(entries)
    }

    fn element(kind: &str, media: &str) -> SlideElement {
        let json = format!(
            r#"{{"id":"shape","type":"{kind}","anchor":{{"spIndex":0,"originalXml":"<p:sp><p:cNvPr id=\"7\"/></p:sp>","range":[0,37]}},"transform":{{"offset":{{"x":0,"y":0,"cx":10,"cy":10}},"rot":0,"flipH":false,"flipV":false}}{media}}}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn animation_roundtrips_through_slide_timing() {
        let shape = element("shape", "");
        let input = op(vec![
            ("effect", text("fly-in")),
            ("durationMs", num_v(499.5)),
            ("direction", text("left")),
        ]);
        let anim = build(&input, &shape).unwrap();
        assert_eq!(anim.effect, Effect::FlyIn);
        assert_eq!(anim.duration_ms.0, 500.0);
        let mut slide: Slide = serde_json::from_str(r#"{"path":"ppt/slides/slide1.xml","originalXml":"<p:sld/>","bodyPrefix":"","bodySuffix":"</p:spTree></p:cSld></p:sld>","elements":[]}"#).unwrap();
        animation::set_slide_animations(&mut slide, &[anim]).unwrap();
        let read = animation::get_slide_animations(&slide);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].spid.0, 7.0);
        assert_eq!(read[0].effect, Effect::FlyIn);
        assert_eq!(read[0].direction, Some(AnimDirection::Left));
    }

    #[test]
    fn media_and_preset_targets_are_checked() {
        let shape = element("shape", "");
        let play = op(vec![("effect", text("play"))]);
        assert!(build(&play, &shape).unwrap_err().contains("video or audio"));
        let video = element("picture", r#","media":{"kind":"video"}"#);
        assert_eq!(
            build(&play, &video).unwrap().media_kind,
            Some(MediaKind::Video)
        );
        let xml = r#"<p:par><p:cTn presetID="1" presetClass="entr"/><p:spTgt spid="8"/></p:par>"#;
        assert!(
            build(&op(vec![("presetXml", text(xml))]), &shape)
                .unwrap_err()
                .contains("must be 7")
        );
    }

    #[test]
    fn invalid_time_and_timeline_indices_are_rejected() {
        let shape = element("shape", "");
        let input = op(vec![("effect", text("fade")), ("delay", num_v(f64::NAN))]);
        assert!(build(&input, &shape).unwrap_err().contains("delay"));
        assert!(sequence(&op(vec![("after", num_v(1.5))]), "after", false).is_err());
    }

    #[test]
    fn operations_update_timeline_and_return_removed_animation() {
        let mut opened = deck();
        opened.deck.slides[0]
            .elements
            .as_mut()
            .unwrap()
            .push(element("shape", ""));
        let mut ctx = OpContext::new(&mut opened);
        let tgt = target("shape");
        let add = op(vec![("target", tgt.clone()), ("effect", text("fade"))]);
        validate(&add, &mut ctx).unwrap().unwrap();
        assert_eq!(
            apply(&add, &mut ctx).unwrap().unwrap().after,
            count_fields("seq", 0, 1)
        );
        let add2 = op(vec![
            ("target", tgt.clone()),
            ("effect", text("spin")),
            ("after", num_v(0.0)),
        ]);
        apply(&add2, &mut ctx).unwrap().unwrap();
        let reorder = ipc_obj! { "op" => text("reorderAnimation"), "target" => tgt.clone(), "seq" => num_v(1.0), "to" => num_v(0.0) };
        apply(&reorder, &mut ctx).unwrap().unwrap();
        let remove =
            ipc_obj! { "op" => text("removeAnimation"), "target" => tgt, "seq" => num_v(0.0) };
        let removed = apply(&remove, &mut ctx).unwrap().unwrap();
        assert_eq!(
            field(&removed.before, "effect").and_then(string),
            Some("spin")
        );
        assert_eq!(removed.after, count_fields("removed", 1, 1));
        let remaining = animation::get_slide_animations(&ctx.opened.deck.slides[0]);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].effect, Effect::Fade);
    }
}
