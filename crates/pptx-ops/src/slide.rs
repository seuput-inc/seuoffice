//! Slide-level planning. Live archive writes are performed by the engine binding.
use super::items;
use jscompat::{math_round, trim, value_to_string, value_truthy};
use pptx_engine::{
    animation::{ANIM_EFFECTS, ANIM_TRIGGERS, element_spid},
    generate::TRANSITION_KINDS,
    identity::{element_cnvpr_id, element_durable_id},
    types::SlideElement,
};
use serde_json::{Value, json};
use std::collections::HashMap;

type Plan = Result<Value, String>;
fn str_of(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn choices(v: &Value) -> String {
    items(Some(v))
        .iter()
        .map(str_of)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn layout(op: &Value, list: &Value) -> Plan {
    let layouts = items(Some(list));
    let name = str_of(&op["op"]);
    let key = if op["layout"].is_null() {
        &op["layoutPath"]
    } else {
        &op["layout"]
    };
    let available = || {
        layouts
            .iter()
            .enumerate()
            .map(|(i, v)| format!(r#"{i}: "{}""#, str_of(&v["name"])))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let path = |v: &Value| Ok(json!({"path":v["path"]}));
    if let Some(index) = key.as_f64() {
        if index >= 0.
            && index.fract() == 0.
            && let Some(hit) = layouts.get(index as usize)
        {
            return path(hit);
        }
        return Err(format!(
            r#"op "{name}": layout index {index} is out of range (0-{}). Layouts: [{}]."#,
            layouts.len() as i64 - 1,
            available()
        ));
    }
    let label = str_of(key);
    let norm = trim(label).to_lowercase();
    if norm.is_empty() {
        return Err(format!(
            r#"op "{name}" needs "layout": a layout name or 0-based index. Layouts: [{}]."#,
            available()
        ));
    }
    if let Some(hit) = layouts.iter().find(|v| v["path"] == label) {
        return path(hit);
    }
    let mut hits = layouts
        .iter()
        .filter(|v| str_of(&v["name"]).to_lowercase() == norm);
    let Some(first) = hits.next() else {
        return Err(format!(
            r#"op "{name}": no layout "{label}". Layouts: [{}]."#,
            available()
        ));
    };
    let count = hits.count() + 1;
    if count > 1 {
        return Err(format!(
            r#"op "{name}": {count} layouts are named "{label}" — pass the index instead. Layouts: [{}]."#,
            available()
        ));
    }
    path(first)
}

fn animation_check(op: &Value) -> Plan {
    let effects = json!(ANIM_EFFECTS);
    let triggers = json!(ANIM_TRIGGERS);
    let entries = op["items"]
        .as_array()
        .ok_or(r#"op "setAnimations" needs "items"."#)?;
    for (i, raw) in entries.iter().enumerate() {
        if str_of(&raw["sourceId"]).is_empty() {
            return Err(format!(
                r#"op "setAnimations": items[{i}] needs "sourceId": an element id."#
            ));
        }
        for (k, valid) in [("effect", &effects), ("trigger", &triggers)] {
            if !items(Some(valid)).contains(&raw[k]) {
                return Err(format!(
                    r#"op "setAnimations": items[{i}].{k} must be one of [{}]."#,
                    choices(valid)
                ));
            }
        }
        for k in ["durationMs", "delayMs"] {
            if raw[k].as_f64().is_none_or(|n| n < 0.) {
                return Err(format!(
                    r#"op "setAnimations": items[{i}].{k} must be >= 0 milliseconds."#
                ));
            }
        }
    }
    Ok(Value::Null)
}

pub fn animations(op: &Value, elements: &Value) -> Plan {
    let mut ids = HashMap::new();
    let mut available = vec![];
    for raw in items(Some(elements)) {
        let el =
            jscompat::reading_leniently(|| serde_json::from_value::<SlideElement>(raw.clone()))
                .map_err(|e| e.to_string())?;
        let id = str_of(&raw["id"]);
        available.push(id);
        let kind = if raw["type"] == "picture" {
            raw["media"]["kind"].as_str()
        } else {
            None
        };
        let value = (element_spid(&el), kind);
        for key in [
            Some(id.to_owned()),
            element_durable_id(&el)?,
            element_cnvpr_id(&el)?,
        ]
        .into_iter()
        .flatten()
        {
            ids.entry(key).or_insert(value);
        }
    }
    let mut result = vec![];
    let mut missing = vec![];
    for raw in items(op.get("items")) {
        let source = str_of(&raw["sourceId"]);
        let Some((Some(spid), kind)) = ids.get(source) else {
            missing.push(format!(r#""{source}""#));
            continue;
        };
        let mut a = json!({"spid":spid,"effect":raw["effect"],"trigger":raw["trigger"]});
        for k in ["durationMs", "delayMs"] {
            a[k] = json!(math_round(number(&raw[k])).max(0.))
        }
        for k in ["motionPath", "paragraph"] {
            if !raw[k].is_null() {
                a[k] = raw[k].clone()
            }
        }
        for k in ["direction", "presetXml"] {
            if raw[k].is_string() {
                a[k] = raw[k].clone()
            }
        }
        if let Some(kind) = kind {
            a["mediaKind"] = json!(kind)
        }
        result.push(a);
    }
    if !missing.is_empty() {
        return Err(format!(
            r#"op "setAnimations": no element {} on the slide. Available: [{}]."#,
            missing.join(", "),
            available.join(", ")
        ));
    }
    Ok(Value::Array(result))
}

pub fn backdrops(elements: &Value, size: &Value) -> Value {
    let selected = items(Some(elements))
        .iter()
        .enumerate()
        .filter_map(|(i, el)| {
            if !matches!(str_of(&el["type"]), "shape" | "text")
                || !matches!(str_of(&el["fill"]["type"]), "solid" | "gradient")
            {
                return None;
            }
            if items(el["text"].get("paragraphs"))
                .iter()
                .flat_map(|p| items(p.get("runs")))
                .any(|r| !trim(str_of(&r["text"])).is_empty())
            {
                return None;
            }
            let o = &el["transform"]["offset"];
            [("x", "cx"), ("y", "cy")]
                .iter()
                .all(|&(p, d)| {
                    let start = number(&o[p]);
                    let extent = number(&size[d]);
                    start <= extent * 0.05 && start + number(&o[d]) >= extent * 0.95
                })
                .then_some(i)
        })
        .collect::<Vec<_>>();
    json!(selected)
}
fn theme(op: &Value) -> Plan {
    if str_of(&op["name"]).is_empty() {
        return Err(r#"op "applyTheme" needs "name": the theme name."#.into());
    }
    let colors=op["colors"].as_object().ok_or(r##"op "applyTheme" needs "colors": a scheme-slot → "#RRGGBB" record (dk1/lt1/dk2/lt2/accent1..6/hlink/folHlink)."##)?;
    for (key, v) in colors {
        let hex = trim(str_of(v));
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                r##"op "applyTheme": colors.{key} must be a "#RRGGBB" string."##
            ));
        }
    }
    let mut spec = json!({"name":op["name"],"colors":colors});
    for k in ["majorFont", "minorFont"] {
        if !str_of(&op[k]).is_empty() {
            spec[k] = op[k].clone()
        }
    }
    Ok(spec)
}

fn insert(op: &Value, total: f64) -> Plan {
    let source = &op["source"];
    if !source["slideXml"].is_string() {
        return Err(r#"op "insertSlidePptx" needs "source": an extracted single-slide pptx (main-process payload)."#.into());
    }
    for k in ["rels", "media", "layoutChain"] {
        if !source[k].is_array() {
            return Err(format!(
                r#"op "insertSlidePptx": "source.{k}" must be an array (may be empty)."#
            ));
        }
    }
    let at = op["at"].as_f64();
    if !op["at"].is_null() && at.is_none_or(|i| i.fract() != 0. || i < 0. || i > total) {
        return Err(format!(
            r#"op "insertSlidePptx": "at" is out of range (0-{total})."#
        ));
    }
    if value_truthy(op.get("replace")) && at.is_none_or(|i| i >= total) {
        return Err(
            r#"op "insertSlidePptx": "replace" needs "at" pointing at an existing slide."#.into(),
        );
    }
    Ok(Value::Null)
}
pub fn plan(op: &Value, total: &Value) -> Plan {
    let required = |key: &str| !str_of(&op[key]).is_empty();
    let err = match str_of(&op["op"]) {
        "insertSlidePptx" => return insert(op, number(total)),
        "setAnimations" => return animation_check(op),
        "applyTheme" => return theme(op),
        "setTransition" if !items(Some(&json!(TRANSITION_KINDS))).contains(&op["kind"]) => {
            return Err(format!(
                r#"op "setTransition" needs "kind": one of [{}]."#,
                choices(&json!(TRANSITION_KINDS))
            ));
        }
        "setAdvanceTime"
            if op.get("ms") != Some(&Value::Null) && op["ms"].as_f64().is_none_or(|ms| ms < 0.) =>
        {
            r#"op "setAdvanceTime" needs "ms": non-negative milliseconds, or null to clear."#
        }
        "setAdvanceTime" => return Ok(json!({"ms":op["ms"].as_f64().map(math_round)})),
        "setSlideSize" if number(&op["cx"]) <= 0. || number(&op["cy"]) <= 0. => {
            r#"op "setSlideSize" needs "cx"/"cy" (EMU)."#
        }
        "moveSlide" if !op["to"].is_number() => r#"op "moveSlide" needs "to": a slide index."#,
        "pasteSlide" if !op["afterIndex"].is_number() => {
            r#"op "pasteSlide" needs "afterIndex": the slide index to paste after."#
        }
        "pasteSlide" if op["mode"] == "picture" && !required("png") => {
            r#"op "pasteSlide" mode "picture" needs "png": base64 slide bitmap."#
        }
        "pasteSlide"
            if op["mode"] != "picture" && !op["bundle"].is_object() && !op["bundle"].is_array() =>
        {
            r#"op "pasteSlide" needs "bundle": a copied slide bundle."#
        }
        "setNotes" if !op["text"].is_string() => r#"op "setNotes" needs "text"."#,
        "addComment" if !required("text") => r#"op "addComment" needs "text"."#,
        "addComment" if !required("author") => r#"op "addComment" needs "author"."#,
        "deleteComment" if !op["authorId"].is_number() || !op["idx"].is_number() => {
            r#"op "deleteComment" needs "authorId" and "idx"."#
        }
        "findReplace" if !required("find") => {
            r#"op "findReplace" needs "find": a non-empty search string."#
        }
        "findReplace" if !op["replace"].is_string() => r#"op "findReplace" needs "replace"."#,
        "applyHeaderFooter" if !op["settings"].is_array() && !op["settings"].is_object() => {
            r#"op "applyHeaderFooter" needs "settings"."#
        }
        "setSections" if !op["sections"].is_array() => r#"op "setSections" needs "sections"."#,
        "setBackground" if op["kind"] == "gradient" => {
            let mut gradient = json!({"stops":[{"pos":0,"color":value_to_string(op.get("from"))},{"pos":1,"color":value_to_string(op.get("to"))}]});
            let radial = value_truthy(op.get("radial"));
            if radial {
                gradient["radial"] = json!(true)
            } else {
                gradient["angle"] = json!(math_round(number(&op["angleDeg"]) * 60000.))
            }
            let mut fill = json!({"type":"gradient","stops":gradient["stops"]});
            if radial {
                fill["path"] = json!("circle")
            } else {
                fill["angle"] = gradient["angle"].clone()
            }
            return Ok(json!({"gradient":gradient,"fill":fill}));
        }
        _ => return Ok(Value::Null),
    };
    Err(err.into())
}
