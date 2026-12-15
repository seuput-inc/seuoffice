//! Rebuild the edited runs using the source indices retained by the editor.
//! Unexpressible attributes survive as opaque values. An absent property
//! preserves its template, while explicit null clears a link or redaction.
use super::{Value, charge, items, json};
use jscompat::{math_round, number_to_string, value_truthy};
use pptx_engine::{generate::hangul_lang, hyperlink::encode_run_link};
use serde_json::Map;

type Object = Map<String, Value>;

fn field<'a>(value: &'a Value, k: &str) -> Option<&'a Value> {
    value.get(k).filter(|v| !v.is_null())
}

fn index(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

fn template<'a>(old: &'a [Value], p: &Value, i: usize) -> &'a Value {
    match field(p, "srcPara") {
        Some(src) => index(src).and_then(|j| old.get(j)),
        None => old.get(i).or_else(|| old.last()),
    }
    .unwrap_or(&Value::Null)
}

fn dominant(runs: &[Value]) -> Option<&Value> {
    let mut best = None;
    let mut len = 0;
    for r in runs {
        if ["field", "hyperlink", "hyperlinkRId", "hyperlinkAction"]
            .iter()
            .any(|key| value_truthy(r.get(key)))
        {
            continue;
        }
        let n = r
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .encode_utf16()
            .count();
        if best.is_none() || n > len {
            best = Some(r);
            len = n;
        }
    }
    best
}

fn font_key(value: Option<&Value>) -> Option<String> {
    let font = value?.as_str()?;
    Some(
        match font {
            "" => return None,
            "\u{5fae}\u{8f6f}\u{96c5}\u{9ed1}" => "microsoft yahei",
            "\u{82f9}\u{65b9}" => "pingfang sc",
            "\u{5b8b}\u{4f53}" => "simsun",
            "\u{9ed1}\u{4f53}" => "simhei",
            "\u{6977}\u{4f53}" => "kaiti",
            "\u{4eff}\u{5b8b}" => "fangsong",
            "\u{7b49}\u{7ebf}" => "dengxian",
            _ => return Some(font.to_lowercase()),
        }
        .into(),
    )
}

fn hex(value: Option<&Value>) -> Option<String> {
    let s = value?.as_str()?;
    Some(
        s.strip_prefix('#')
            .unwrap_or(s)
            .chars()
            .take(6)
            .collect::<String>()
            .to_uppercase(),
    )
}

fn remove(out: &mut Object, keys: &[&str]) {
    for k in keys {
        out.remove(*k);
    }
}

fn replace(out: &mut Object, key: &str, value: Option<&Value>) {
    if let Some(v) = value.filter(|v| value_truthy(Some(v))) {
        out.insert(key.into(), v.clone());
    } else {
        out.remove(key);
    }
}

fn update_link(old: &Value, edit: &Value, out: &mut Object) -> Result<(), String> {
    let Some(link) = edit.get("link") else {
        return Ok(());
    };
    let encoded = if link.is_null() {
        None
    } else {
        let target = serde_json::from_value(link.clone()).map_err(|e| e.to_string())?;
        Some(encode_run_link(&target))
    };
    let previous = old.get("hyperlink").and_then(Value::as_str);
    if encoded.as_deref() == previous
        || (encoded.is_none() && previous.unwrap_or_default().is_empty())
    {
        return Ok(());
    }
    remove(
        out,
        &["hyperlinkRId", "hyperlinkAction", "hyperlinkTooltip"],
    );
    if let Some(s) = encoded {
        out.insert("hyperlink".into(), Value::String(s));
    } else {
        out.remove("hyperlink");
        if value_truthy(out.get("underlineImplicit")) {
            out.insert("underline".into(), Value::Bool(false));
            remove(out, &["underlineImplicit", "underlineStyle"]);
        }
    }
    Ok(())
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn run(old: &Value, edit: &Value) -> Result<Value, String> {
    let mut out = old.as_object().cloned().unwrap_or_default();
    for key in [
        "text",
        "bold",
        "italic",
        "underline",
        "strike",
        "fontSize",
        "fontFamily",
        "color",
    ] {
        if let Some(v) = field(edit, key) {
            out.insert(key.into(), v.clone());
        }
    }
    if let Some(redact) = edit.get("redact") {
        replace(&mut out, "redact", Some(redact))
    }
    if let Some(base) = field(edit, "baseline")
        && jscompat::math_sign(num(edit, "baseline")) != jscompat::math_sign(num(old, "baseline"))
    {
        replace(&mut out, "baseline", Some(base));
    }
    let changed = edit.get("text") != old.get("text");
    if changed && value_truthy(old.get("rawXml")) {
        out.remove("rawXml");
    }
    if let Some(color) = field(edit, "color")
        && hex(Some(color)) != hex(old.get("color"))
    {
        remove(
            &mut out,
            &["colorFollowsTheme", "colorInherited", "colorNodeXml"],
        );
    }
    if let Some(font) = field(edit, "fontFamily")
        && font_key(Some(font)) != font_key(old.get("fontFamily"))
    {
        remove(&mut out, &["latinFont", "eaFont", "fontImplicit"]);
    }
    if field(edit, "fontSize").is_some()
        && edit.get("fontSize").and_then(Value::as_f64)
            != old.get("fontSize").and_then(Value::as_f64)
    {
        out.remove("fontSizeImplicit");
    }
    for key in ["bold", "italic", "underline", "strike"] {
        let toggle = matches!(key, "underline" | "strike");
        if toggle && out.get(key) == Some(&Value::Bool(false)) {
            out.remove(&format!("{key}Style"));
        }
        let Some(value) = field(edit, key).and_then(Value::as_bool) else {
            continue;
        };
        let before = old.get(key).and_then(Value::as_bool);
        if key == "underline" && before != Some(value) {
            out.remove("underlineImplicit");
        }
        if before.unwrap_or_default() == value {
            continue;
        }
        if !toggle {
            out.remove(&format!("{key}Implicit"));
            continue;
        }
        let linked = edit.get("link").map_or_else(
            || old.get("hyperlink").is_some() || old.get("hyperlinkRId").is_some(),
            |v| value_truthy(Some(v)),
        );
        if key == "underline" && value_truthy(old.get("underlineImplicit")) && !linked {
            continue;
        }
        let none = format!("{key}ExplicitNone");
        if value {
            out.remove(&none);
        } else {
            out.insert(none, Value::Bool(true));
        }
    }
    update_link(old, edit, &mut out)?;
    if let Some(highlight) = edit.get("highlight")
        && hex(Some(highlight)) != hex(old.get("highlight"))
    {
        replace(&mut out, "highlight", Some(highlight));
        out.insert("highlightEdited".into(), Value::Bool(true));
    }
    let spacing = num(edit, "letterSpacing");
    if edit.get("letterSpacing").is_some() && (spacing - num(old, "letterSpacing")).abs() >= 0.05 {
        replace(
            &mut out,
            "letterSpacing",
            Some(&json!(math_round(spacing * 100.) / 100.)),
        );
        out.insert("letterSpacingEdited".into(), Value::Bool(true));
    }
    if changed
        && field(old, "lang").is_none()
        && field(old, "altLang").is_none()
        && let Some(lang) = edit
            .get("text")
            .and_then(Value::as_str)
            .and_then(hangul_lang)
    {
        out.insert("lang".into(), json!(lang));
        out.insert("eaLang".into(), json!("ko"));
        out.insert("fontScriptHint".into(), json!("ko"));
    }
    Ok(Value::Object(out))
}

pub fn paragraphs(old: &[Value], edited: &[Value]) -> Result<Value, String> {
    // Charge repeated indices before cloning opaque template fields.
    let mut budget = 64 * 1024 * 1024;
    let mut output = Vec::new();
    for (i, p) in edited.iter().enumerate() {
        charge(p, &mut budget, 0)?;
        let prev = template(old, p, i);
        charge(prev, &mut budget, 0)?;
        let mut out = prev.as_object().cloned().unwrap_or_default();
        let before = items(prev.get("runs"));
        let runs = items(p.get("runs"));
        let collapsed = match runs {
            [only] if field(only, "srcRun").is_none() && before.len() > 1 => dominant(before),
            _ => None,
        };
        let mut merged = Vec::new();
        for (j, r) in runs.iter().enumerate() {
            let original = match field(r, "srcRun") {
                Some(src) => index(src).and_then(|i| before.get(i)),
                None => collapsed
                    .or_else(|| before.get(j))
                    .or_else(|| before.first()),
            }
            .unwrap_or(&Value::Null);
            charge(original, &mut budget, 0)?;
            merged.push(run(original, r)?);
        }
        out.insert("runs".into(), Value::Array(merged));
        if let Some(align) = field(p, "align") {
            out.insert("align".into(), align.clone());
            if !prev.is_null() && prev.get("align") != Some(align) {
                let mut exp = prev
                    .get("pPrExplicit")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                exp.insert("align".into(), Value::Bool(true));
                out.insert("pPrExplicit".into(), Value::Object(exp));
            }
        }
        if let Some(level) = field(p, "level")
            && num(p, "level") != num(prev, "level")
        {
            replace(&mut out, "level", Some(level));
            let indent = num(prev, "indent");
            if value_truthy(prev.pointer("/pPrExplicit/marL")) && indent < 0. {
                out.insert("marL".into(), json!(-indent * (num(p, "level") + 1.)));
            }
        }
        output.push(Value::Object(out));
    }
    Ok(Value::Array(output))
}

pub fn levels(old: &[Value], edited: &[Value]) -> Value {
    Value::Bool(edited.iter().enumerate().any(|(i, p)| {
        field(p, "level").is_some() && num(p, "level") != num(template(old, p, i), "level")
    }))
}

pub fn patches(edited: &[Value]) -> Value {
    let mut output = Vec::new();
    for (i, p) in edited.iter().enumerate() {
        let mut patch = Object::new();
        replace(&mut patch, "bullet", p.get("bullet"));
        match p.get("bullet").and_then(Value::as_str) {
            Some("char") => {
                if value_truthy(p.get("bulletChar")) {
                    replace(&mut patch, "bulletChar", p.get("bulletChar"));
                    replace(&mut patch, "bulletFont", p.get("bulletFont"));
                }
            }
            Some("blip") => replace(&mut patch, "bulletImage", p.get("bulletImage")),
            _ => {
                for key in ["numType", "startAt"] {
                    if let Some(v) = field(p, key) {
                        patch.insert(key.into(), v.clone());
                    }
                }
            }
        }
        for key in ["lineSpacingPct", "spaceBeforePt", "spaceAfterPt", "rtl"] {
            if let Some(v) = field(p, key) {
                patch.insert(key.into(), v.clone());
            }
        }
        if !patch.is_empty() {
            output.push(json!({"index":i,"patch":patch}));
        }
    }
    Value::Array(output)
}

fn sizes(paras: &[Value]) -> String {
    let mut sizes = paras
        .iter()
        .flat_map(|p| items(p.get("runs")))
        .filter(|r| value_truthy(r.get("text")))
        .filter_map(|r| r.get("fontSize")?.as_f64())
        .collect::<Vec<_>>();
    sizes.sort_unstable_by(f64::total_cmp);
    sizes.dedup();
    sizes
        .into_iter()
        .map(|s| format!("{}pt", number_to_string(s)))
        .collect::<Vec<_>>()
        .join("/")
}

pub fn drift(old: &[Value], edited: &[Value], new: &[Value]) -> Value {
    if !edited
        .iter()
        .flat_map(|p| items(p.get("runs")))
        .any(|r| field(r, "fontSize").is_some())
    {
        return Value::Null;
    }
    let before = sizes(old);
    let after = sizes(new);
    if before.is_empty() || before == after {
        return Value::Null;
    }
    Value::String(format!(
        r#"font size changed {before} → {after}; if the user did not ask to resize the text, resend setText with runs that carry only "text" so the original size is kept"#
    ))
}
