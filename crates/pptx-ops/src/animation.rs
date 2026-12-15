use jscompat::{JsNum, js_regex};
use pptx_engine::animation::{
    self, AnimClass, AnimDirection, AnimEffectKind as Effect, AnimTrigger, MediaKind,
    SlideAnimation,
};
use serde_json::Value;
macro_rules! map_str {
    ($val:expr, $($k:pat => $v:expr),* $(,)?) => {
        match $val { $($k => Some($v),)* _ => None }
    };
}
macro_rules! ensure_op {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond { return Err(format!($($arg)*)); }
    };
}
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
        .map(|(name, _)| *name)
        .unwrap_or_default()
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

fn milliseconds(op: &Value, key: &str, fallback: f64) -> Result<JsNum, String> {
    let value = op
        .get(format!("{key}Ms"))
        .filter(|v| !v.is_null())
        .or_else(|| op.get(key));
    if value.is_none() {
        return Ok(JsNum(fallback));
    }
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| JsNum(jscompat::math_round(n)))
        .ok_or_else(|| {
            format!(
                "op \"{}\": \"{key}\" must be >= 0 milliseconds.",
                "addAnimation"
            )
        })
}

fn parse_effect(op: &Value) -> Result<Option<Effect>, String> {
    let Some(value) = op.get("effect") else {
        return Ok(None);
    };
    let s = value.as_str().ok_or_else(|| {
        format!(
            "op \"{}\": \"effect\" must be one of [{}].",
            "addAnimation",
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
            "addAnimation",
            jscompat::json_quote(s),
            names()
        )
    })
}

fn preset(op: &Value, spid: f64) -> Result<Option<(String, String)>, String> {
    let Some(value) = op.get("presetXml") else {
        return Ok(None);
    };
    let xml = jscompat::trim(value.as_str().unwrap_or(""));
    if xml.len() > 2 * 1024 * 1024 {
        return Err("animation preset too large".into());
    }
    let name = "addAnimation";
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

pub fn build(op: &Value, el: &Value) -> Result<SlideAnimation, String> {
    let name = "addAnimation";
    let id = el.get("id").and_then(Value::as_str).unwrap_or_default();
    let spid = el
        .get("spid")
        .and_then(Value::as_f64)
        .map(JsNum)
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
    if let Some(value) = op.get("kind") {
        let wanted = jscompat::value_to_string(Some(value));
        let want = wanted.as_str();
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
    let trigger = match op.get("trigger") {
        None => AnimTrigger::OnClick,
        Some(v) => v.as_str()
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
        match el.get("mediaKind").and_then(Value::as_str) {
            Some("video") => Some(MediaKind::Video),
            Some("audio") => Some(MediaKind::Audio),
            _ => {
                return Err(format!(
                    "op \"{name}\": \"{}\" only applies to a video or audio element; \"{id}\" is a {}.",
                    effect_name(effect),
                    el.get("type").and_then(Value::as_str).unwrap_or_default()
                ));
            }
        }
    } else {
        None
    };
    let direction = op.get("direction")
        .map(|value| {
            let d = value.as_str()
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
    let paragraph = op
        .get("paragraph")
        .map(|v| {
            v.as_f64()
                .filter(|n| *n >= 0. && n.fract() == 0.)
                .map(JsNum)
                .ok_or_else(|| {
                    format!("op \"{name}\": \"paragraph\" must be a 0-based paragraph index.")
                })
        })
        .transpose()?;
    let motion_path = op.get("motionPath")
        .map(|value| {
            let path = value.as_str().map(jscompat::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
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

/// Plan, then replay on the current live timeline. A missing timeline denotes
/// validation. It checks positions syntactically without looking at the size
/// because previous edits in the batch can move the last position.
pub fn timeline(op: &Value, element: &Value, current: Option<&Value>) -> Result<Value, String> {
    use serde_json::json;
    let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
    let sequence = |key: &str, required: bool| -> Result<Option<f64>, String> {
        let Some(v) = op.get(key) else {
            if required {
                return Err(format!(
                    r#"op "{name}" needs "{key}": a 0-based timeline position."#
                ));
            }
            return Ok(None);
        };
        v.as_f64()
            .filter(|n| *n >= 0. && n.fract() == 0.)
            .map(Some)
            .ok_or_else(|| {
                format!(r#"op "{name}": "{key}" must be a 0-based integer timeline position."#)
            })
    };
    let timeline = super::items(current);
    let count = timeline.len();
    if count > 65536 {
        return Err("animation timeline exceeds limit".into());
    }
    let planning = current.is_none_or(Value::is_null);
    let range = || match count.checked_sub(1) {
        Some(last) => format!("0-{last}"),
        None => "empty (no animations on this slide)".into(),
    };
    let mut output = Vec::new();
    match name {
        "addAnimation" => {
            let item = build(op, element)?;
            let after = sequence("after", false)?;
            if planning {
                return Ok(json!({}));
            }
            let seq = if let Some(n) = after {
                if n >= count as f64 {
                    return Err(format!(
                        r#"op "addAnimation": "after" {} is past the timeline ({}); omit it to append."#,
                        jscompat::number_to_string(n),
                        range()
                    ));
                }
                n as usize + 1
            } else {
                count
            };
            output.extend(timeline.iter().take(seq).cloned());
            output.push(json!(item));
            output.extend(timeline.iter().skip(seq).cloned());
            Ok(json!({"items":output,"after":{"seq":seq,"count":count+1}}))
        }
        "removeAnimation" => {
            let seq = sequence("seq", false)?;
            if planning {
                return Ok(json!({}));
            }
            if let Some(n) = seq {
                let removed = timeline.get(n as usize).ok_or_else(|| {
                    format!(
                        r#"op "removeAnimation": no animation at seq {}; the timeline is {}."#,
                        jscompat::number_to_string(n),
                        range()
                    )
                })?;
                output.extend(
                    timeline
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != n as usize)
                        .map(|(_, a)| a.clone()),
                );
                return Ok(
                    json!({"items":output,"before":removed,"after":{"removed":1,"count":output.len()}}),
                );
            }
            output.extend(
                timeline
                    .iter()
                    .filter(|item| item.get("spid") != element.get("spid"))
                    .cloned(),
            );
            let mut result = json!({"after":{"removed":count-output.len(),"count":output.len()}});
            if count != output.len() {
                result["items"] = Value::Array(output)
            }
            Ok(result)
        }
        "reorderAnimation" => {
            let seq = sequence("seq", true)?.unwrap_or_default() as usize;
            let to = sequence("to", true)?.unwrap_or_default() as usize;
            if planning {
                return Ok(json!({}));
            }
            if seq >= count || to >= count {
                return Err(format!(
                    r#"op "reorderAnimation": seq/to must be inside the timeline ({})."#,
                    range()
                ));
            }
            let mut result = json!({"after":{"seq":to,"count":count}});
            if seq != to {
                output = timeline.to_vec();
                if let Some(slice) = output.get_mut(seq.min(to)..=seq.max(to)) {
                    if seq < to {
                        slice.rotate_left(1)
                    } else {
                        slice.rotate_right(1)
                    }
                }
                result["items"] = Value::Array(output);
            }
            Ok(result)
        }
        _ => Err("unknown animation operation".into()),
    }
}
