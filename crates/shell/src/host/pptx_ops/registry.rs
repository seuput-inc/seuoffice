use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use jscompat::JsNum;
use pptx_engine::deck::OpenedPptx;
use pptx_engine::hyperlink::LinkTarget;
use pptx_engine::identity::{element_durable_id, matches_element_ref, slide_durable_id};
use pptx_engine::master_edit::{list_master_parts, parse_master_part};
use pptx_engine::types::{ElementType, EmuRect, Slide, SlideElement, TextAlign, TextAnchor};
use shell_contract::{BytesKind, IpcValue};
use shell_ipc_d1::slides::engine::TxnRecord;

pub(in crate::host::pptx_ops) struct OpContext<'a> {
    pub opened: &'a mut OpenedPptx,
    pub parts: HashMap<String, Slide>,
    pub touched_parts: Vec<String>,
    pub withhold: bool,
}

#[derive(Clone, Debug)]
pub(in crate::host::pptx_ops) enum SlideTarget {
    Slide(usize),
    Part(String),
}

impl<'a> OpContext<'a> {
    #[cfg(test)]
    pub fn new(opened: &'a mut OpenedPptx) -> Self {
        Self {
            opened,
            parts: HashMap::new(),
            touched_parts: Vec::new(),
            withhold: false,
        }
    }

    pub fn slide(&self, target: &SlideTarget) -> &Slide {
        match target {
            SlideTarget::Slide(index) => &self.opened.deck.slides[*index],
            SlideTarget::Part(path) => &self.parts[path],
        }
    }

    pub fn slide_mut(&mut self, target: &SlideTarget) -> &mut Slide {
        match target {
            SlideTarget::Slide(index) => &mut self.opened.deck.slides[*index],
            SlideTarget::Part(path) => {
                if !self.touched_parts.contains(path) {
                    self.touched_parts.push(path.clone());
                }
                self.parts.get_mut(path).expect("resolved master part")
            }
        }
    }
}

macro_rules! ipc_obj {
    ($($k:expr => $v:expr),* $(,)?) => {
        shell_contract::IpcValue::Object(vec![$(($k.into(), $v)),*])
    };
}
pub(in crate::host::pptx_ops) use ipc_obj;

macro_rules! ensure_op {
    ($cond:expr, $($arg:tt)*) => {{
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        let ok = $cond;
        if !ok {
            return Err(format!($($arg)*));
        }
    }};
}
pub(in crate::host::pptx_ops) use ensure_op;

pub(in crate::host::pptx_ops) fn field<'a>(
    value: &'a IpcValue,
    name: &str,
) -> Option<&'a IpcValue> {
    match value {
        IpcValue::Object(fields) => fields.iter().find(|(k, _)| k == name).map(|(_, v)| v),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn field_clone(value: &IpcValue, name: &str) -> IpcValue {
    field(value, name).cloned().unwrap_or(IpcValue::Undefined)
}

pub(in crate::host::pptx_ops) fn string(value: &IpcValue) -> Option<&str> {
    match value {
        IpcValue::String(value) => Some(value),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn str_field<'a>(value: &'a IpcValue, name: &str) -> Option<&'a str> {
    field(value, name).and_then(string)
}

pub(in crate::host::pptx_ops) fn nonempty_str<'a>(
    value: &'a IpcValue,
    name: &str,
) -> Option<&'a str> {
    str_field(value, name).filter(|s| !s.is_empty())
}

pub(in crate::host::pptx_ops) fn num(value: Option<&IpcValue>) -> Option<f64> {
    match value {
        Some(IpcValue::Number(n)) => Some(*n),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn num_field(value: &IpcValue, name: &str) -> Option<f64> {
    num(field(value, name))
}

pub(in crate::host::pptx_ops) fn finite_num(
    value: Option<&IpcValue>,
    op: &str,
    field_name: &str,
) -> Result<f64, String> {
    num(value)
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("op \"{op}\": \"{field_name}\" must be a finite number."))
}

fn bool_val(value: Option<&IpcValue>) -> Option<bool> {
    match value {
        Some(IpcValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn bool_field(value: &IpcValue, name: &str) -> Option<bool> {
    bool_val(field(value, name))
}

pub(in crate::host::pptx_ops) fn is_true(value: &IpcValue, name: &str) -> bool {
    matches!(field(value, name), Some(IpcValue::Bool(true)))
}

pub(in crate::host::pptx_ops) fn array_field<'a>(
    value: &'a IpcValue,
    name: &str,
) -> Option<&'a [IpcValue]> {
    match field(value, name) {
        Some(IpcValue::Array(items)) => Some(items),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn present(value: Option<&IpcValue>) -> bool {
    !matches!(value, None | Some(IpcValue::Undefined))
}

pub(in crate::host::pptx_ops) fn nonnull(value: Option<&IpcValue>) -> bool {
    !matches!(value, None | Some(IpcValue::Undefined | IpcValue::Null))
}

pub(in crate::host::pptx_ops) fn truthy(value: &IpcValue) -> bool {
    match value {
        IpcValue::Undefined | IpcValue::Null | IpcValue::Bool(false) => false,
        IpcValue::Number(n) => *n != 0.0 && !n.is_nan(),
        IpcValue::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub(in crate::host::pptx_ops) fn has_group(op: &IpcValue) -> bool {
    field(op, "group").is_some_and(truthy)
}

pub(in crate::host::pptx_ops) fn nonneg_int(value: Option<&IpcValue>) -> Option<usize> {
    let n = num(value)?;
    (n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n < usize::MAX as f64).then_some(n as usize)
}

pub(in crate::host::pptx_ops) fn obj(fields: Vec<(&str, IpcValue)>) -> IpcValue {
    IpcValue::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub(in crate::host::pptx_ops) fn text(value: impl Into<String>) -> IpcValue {
    IpcValue::String(value.into())
}

pub(in crate::host::pptx_ops) fn now_ms() -> Result<f64, String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as f64)
}

pub(in crate::host::pptx_ops) fn op_name(op: &IpcValue) -> &str {
    str_field(op, "op").unwrap_or("(none)")
}

fn target_el(op: &IpcValue) -> &str {
    field(op, "target")
        .and_then(|t| str_field(t, "el"))
        .unwrap_or("")
}

pub(in crate::host::pptx_ops) fn is_hex_digits(raw: &str, allow_alpha: bool) -> bool {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    let ok_len = hex.len() == 6 || (allow_alpha && hex.len() == 8);
    ok_len && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(in crate::host::pptx_ops) fn js_string(value: &IpcValue) -> String {
    match value {
        IpcValue::String(s) => s.clone(),
        IpcValue::Number(n) => jscompat::number_to_string(*n),
        IpcValue::Bool(b) => b.to_string(),
        IpcValue::Null => "null".into(),
        IpcValue::Undefined => "undefined".into(),
        IpcValue::Object(_) => "[object Object]".into(),
        IpcValue::Array(values) => values
            .iter()
            .map(|v| match v {
                IpcValue::Null | IpcValue::Undefined => String::new(),
                _ => js_string(v),
            })
            .collect::<Vec<_>>()
            .join(","),
        IpcValue::Bytes(_, bytes) => bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(","),
        IpcValue::Date(_) => "[object Date]".into(),
    }
}

pub(in crate::host::pptx_ops) fn element_type_name(ty: Option<ElementType>) -> &'static str {
    match ty {
        Some(ElementType::Text) => "text",
        Some(ElementType::Shape) => "shape",
        Some(ElementType::Picture) => "picture",
        Some(ElementType::Group) => "group",
        Some(ElementType::Table) => "table",
        Some(ElementType::Chart) => "chart",
        Some(ElementType::Passthrough) => "passthrough",
        None => "undefined",
    }
}

pub(in crate::host::pptx_ops) fn parse_text_align(value: &IpcValue) -> Option<TextAlign> {
    match str_field(value, "align")? {
        "left" => Some(TextAlign::Left),
        "center" => Some(TextAlign::Center),
        "right" => Some(TextAlign::Right),
        "justify" => Some(TextAlign::Justify),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn parse_text_anchor(op: &IpcValue) -> Option<TextAnchor> {
    match str_field(op, "anchor")? {
        "top" => Some(TextAnchor::Top),
        "middle" => Some(TextAnchor::Middle),
        "bottom" => Some(TextAnchor::Bottom),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn parse_emu_rect(
    op: &IpcValue,
    key: &str,
    round: bool,
) -> Result<EmuRect, String> {
    let value = field(op, key);
    let mut v = [0.0; 4];
    let parts = ["x", "y", "cx", "cy"];
    for (i, part) in parts.iter().enumerate() {
        let Some(n) = value.and_then(|b| num_field(b, part)) else {
            return Err(format!(
                "op \"{}\" needs \"{key}\": an EMU rect {{x, y, cx, cy}}.",
                op_name(op)
            ));
        };
        v[i] = n;
    }
    for (i, part) in parts.iter().enumerate() {
        ensure_op!(
            v[i].is_finite(),
            "op \"{}\": \"{key}.{part}\" must be a finite number.",
            op_name(op)
        );
    }
    ensure_op!(
        v[2] >= 0.0 && v[3] >= 0.0,
        "op \"{}\": \"{key}.cx/cy\" must be >= 0 (EMU).",
        op_name(op)
    );
    if round {
        v = v.map(jscompat::math_round);
    }
    Ok(EmuRect {
        x: JsNum(v[0]),
        y: JsNum(v[1]),
        cx: JsNum(v[2]),
        cy: JsNum(v[3]),
    })
}

pub(in crate::host::pptx_ops) fn rect_ipc(rect: EmuRect) -> IpcValue {
    ipc_obj! {
        "x" => IpcValue::Number(rect.x.0),
        "y" => IpcValue::Number(rect.y.0),
        "cx" => IpcValue::Number(rect.cx.0),
        "cy" => IpcValue::Number(rect.cy.0),
    }
}

fn mime_to_ext(mime: &str, allow_av: bool) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/bmp" => Some("bmp"),
        "image/webp" => Some("webp"),
        "image/tiff" => Some("tif"),
        "video/mp4" if allow_av => Some("mp4"),
        "video/quicktime" if allow_av => Some("mov"),
        "video/webm" if allow_av => Some("webm"),
        "audio/mpeg" if allow_av => Some("mp3"),
        "audio/wav" if allow_av => Some("wav"),
        "audio/mp4" if allow_av => Some("m4a"),
        _ => None,
    }
}

pub(in crate::host::pptx_ops) fn infer_data_url_ext(
    raw: &str,
    allow_av: bool,
) -> Option<&'static str> {
    let data = raw.strip_prefix("data:")?;
    mime_to_ext(data.split([';', ',']).next()?, allow_av)
}

pub(in crate::host::pptx_ops) fn strip_base64_payload(raw: &str) -> Option<(String, usize)> {
    let encoded = if let Some(rest) = raw.strip_prefix("data:") {
        rest.split_once(',').map_or(raw, |(_, body)| body)
    } else {
        raw
    };
    let clean: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let unpadded = clean.trim_end_matches('=');
    let unpadded_len = unpadded.len();
    let pad = clean.len() - unpadded_len;
    if unpadded.is_empty()
        || pad > 2
        || !unpadded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return None;
    }
    Some((clean, unpadded_len))
}

pub(in crate::host::pptx_ops) fn decode_media_bytes(
    value: Option<&IpcValue>,
    op: &str,
    field_name: &str,
) -> Result<Vec<u8>, String> {
    let err = || {
        format!(
            "op \"{op}\" needs \"{field_name}\": image/media bytes (base64 string, data URL, or Uint8Array)."
        )
    };
    match value {
        Some(IpcValue::Bytes(BytesKind::Uint8Array, b)) if !b.is_empty() => Ok(b.clone()),
        Some(IpcValue::String(s)) if !s.is_empty() => {
            let (clean, unpadded_len) = strip_base64_payload(s).ok_or_else(err)?;
            let decoded = base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(&clean[..unpadded_len])
                .map_err(|_| err())?;
            (!decoded.is_empty()).then_some(decoded).ok_or_else(err)
        }
        _ => Err(err()),
    }
}

pub(in crate::host::pptx_ops) fn resolve_media_ext(
    bytes_val: Option<&IpcValue>,
    ext_val: Option<&IpcValue>,
    allow_av: bool,
) -> Option<String> {
    ext_val
        .and_then(string)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            bytes_val
                .and_then(string)
                .and_then(|s| infer_data_url_ext(s, allow_av))
        })
        .map(str::to_owned)
}

pub(in crate::host::pptx_ops) fn parse_link_value(
    value: &IpcValue,
    op_name_str: &str,
    field_label: &str,
) -> Result<Option<LinkTarget>, String> {
    let usage = || {
        format!(
            "op \"{op_name_str}\" \"{field_label}\" must be {{kind:\"url\",url}}, {{kind:\"slide\",slideIndex}}, {{kind:\"action\",action}} or null."
        )
    };
    if matches!(value, IpcValue::Null) {
        return Ok(None);
    }
    let tooltip = str_field(value, "tooltip").map(str::to_owned);
    Ok(Some(match str_field(value, "kind") {
        Some("url") => LinkTarget::Url {
            url: nonempty_str(value, "url").ok_or_else(usage)?.to_owned(),
            tooltip,
        },
        Some("slide") => {
            let n = num_field(value, "slideIndex")
                .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)
                .ok_or_else(usage)?;
            LinkTarget::Slide {
                slide_index: JsNum(n),
                tooltip,
            }
        }
        Some("action") => {
            let action = str_field(value, "action");
            if !action.is_some_and(|s| pptx_engine::named_action::NAMED_ACTIONS.contains(&s)) {
                let got = action
                    .map(|s| serde_json::to_string(s).unwrap_or_default())
                    .unwrap_or_else(|| "undefined".to_owned());
                return Err(format!(
                    "op \"{op_name_str}\" \"{field_label}.action\" must be one of {} (got {got}).",
                    pptx_engine::named_action::NAMED_ACTIONS.join(", ")
                ));
            }
            LinkTarget::Action {
                action: action.unwrap().to_owned(),
                tooltip,
            }
        }
        _ => return Err(usage()),
    }))
}

pub(in crate::host::pptx_ops) fn record(op: &IpcValue) -> TxnRecord {
    TxnRecord {
        op: op.clone(),
        slide_id: None,
        created: None,
        before: IpcValue::Undefined,
        after: IpcValue::Undefined,
    }
}

pub(in crate::host::pptx_ops) fn slide_elements(slide: &Slide) -> &[SlideElement] {
    slide.elements.as_deref().unwrap_or(&[])
}

pub(in crate::host::pptx_ops) fn available_elements(slide: &Slide) -> String {
    slide_elements(slide)
        .iter()
        .map(|el| {
            let id = el.id();
            match element_durable_id(el) {
                Ok(Some(durable)) => format!("{id} ({durable})"),
                _ => id.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(in crate::host::pptx_ops) fn resolve_slide(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
    allow_part: bool,
) -> Result<SlideTarget, String> {
    let name = op_name(op);
    let target = field(op, "target");
    if let Some(part) = target.and_then(|t| nonempty_str(t, "part")) {
        ensure_op!(
            allow_part,
            "op \"{name}\" cannot target a master/layout part — address a slide via target.slide."
        );
        if !ctx.parts.contains_key(part) {
            let known = list_master_parts(&ctx.opened.archive)?;
            ensure_op!(
                known.iter().any(|p| p.part_path == part),
                "op \"{name}\": no master/layout part \"{part}\". Available: [{}].",
                known
                    .iter()
                    .map(|p| p.part_path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let slide = parse_master_part(&ctx.opened.archive, part, &ctx.opened.uids)?
                .ok_or_else(|| format!("op \"{name}\": part \"{part}\" could not be parsed."))?;
            ctx.parts.insert(part.to_owned(), slide);
        }
        return Ok(SlideTarget::Part(part.to_owned()));
    }
    let slides = &ctx.opened.deck.slides;
    match target.and_then(|t| field(t, "slide")) {
        Some(IpcValue::String(id)) => slides
            .iter()
            .position(|s| slide_durable_id(s) == *id)
            .map(SlideTarget::Slide)
            .ok_or_else(|| {
                let available = slides
                    .iter()
                    .map(slide_durable_id)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("op \"{name}\": no slide \"{id}\". Available: [{available}].")
            }),
        Some(IpcValue::Number(n))
            if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n < slides.len() as f64 =>
        {
            Ok(SlideTarget::Slide(*n as usize))
        }
        Some(IpcValue::Number(n)) => Err(format!(
            "op \"{name}\": slide index {n} is out of range (0-{}).",
            slides.len() as isize - 1
        )),
        _ => Err(format!(
            "op \"{name}\" needs target.slide (a 0-based index or a durable \"s_<n>\" id; this deck has {} slide(s)).",
            slides.len()
        )),
    }
}

pub(in crate::host::pptx_ops) fn resolve_slide_index(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
) -> Result<usize, String> {
    match resolve_slide(ctx, op, false)? {
        SlideTarget::Slide(i) => Ok(i),
        SlideTarget::Part(_) => unreachable!(),
    }
}

pub(in crate::host::pptx_ops) fn resolve_element(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
    allow_part: bool,
) -> Result<(SlideTarget, usize), String> {
    let target = resolve_slide(ctx, op, allow_part)?;
    let name = op_name(op);
    let id = field(op, "target")
        .and_then(|t| nonempty_str(t, "el"))
        .ok_or_else(|| format!("op \"{name}\" needs target.el (an element id)."))?;
    let slide = ctx.slide(&target);
    for (index, el) in slide_elements(slide).iter().enumerate() {
        if matches_element_ref(el, id)? {
            return Ok((target, index));
        }
    }
    Err(format!(
        "op \"{name}\": no element \"{id}\". Available: [{}].",
        available_elements(slide)
    ))
}

pub(in crate::host::pptx_ops) fn resolve_element_id(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
    allow_part: bool,
) -> Result<(SlideTarget, usize, String), String> {
    let (target, index) = resolve_element(ctx, op, allow_part)?;
    let id = slide_elements(ctx.slide(&target))[index].id().to_owned();
    Ok((target, index, id))
}

pub(in crate::host::pptx_ops) fn ensure_text_element(
    op: &IpcValue,
    el: &SlideElement,
) -> Result<(), String> {
    ensure_op!(
        matches!(el, SlideElement::Text(_)),
        "op \"{}\" targets a {} element — it only works on text/shape elements.",
        op_name(op),
        element_type_name(el.element_type())
    );
    Ok(())
}

pub(in crate::host::pptx_ops) fn resolve_typed_element(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
    expected: ElementType,
    label: &str,
) -> Result<(SlideTarget, String), String> {
    let (target, index) = resolve_element(ctx, op, false)?;
    let el = &slide_elements(ctx.slide(&target))[index];
    ensure_op!(
        el.element_type() == Some(expected),
        "op \"{}\" targets a {} element — it only works on {label} elements.",
        op_name(op),
        element_type_name(el.element_type())
    );
    Ok((target, el.id().to_owned()))
}

pub(in crate::host::pptx_ops) fn resolve_group(
    op: &IpcValue,
    target: &SlideTarget,
    slide: &Slide,
) -> Result<String, String> {
    let name = op_name(op);
    let group = nonempty_str(op, "group")
        .ok_or_else(|| format!("op \"{name}\": \"group\" must be the group element's id."))?;
    let mut available = Vec::new();
    for el in slide_elements(slide) {
        if matches!(el, SlideElement::Group(_)) {
            if matches_element_ref(el, group)? {
                return Ok(el.id().to_owned());
            }
            available.push(match element_durable_id(el)? {
                Some(durable) => format!("{} ({durable})", el.id()),
                None => el.id().to_owned(),
            });
        }
    }
    let index = match target {
        SlideTarget::Slide(index) => *index as isize,
        SlideTarget::Part(_) => -1,
    };
    Err(format!(
        "op \"{name}\": no group \"{group}\" on slide {index}. Available groups: [{}].",
        available.join(", ")
    ))
}

pub(in crate::host::pptx_ops) fn resolve_group_child_id(
    slide: &Slide,
    group_id: &str,
    reference: &str,
) -> Result<String, String> {
    for element in slide_elements(slide) {
        if element.id() != group_id {
            continue;
        }
        if let SlideElement::Group(group) = element {
            for child in group.children.as_deref().unwrap_or(&[]) {
                if matches_element_ref(child, reference)?
                    || pptx_engine::identity::group_child_durable_id(element, child)?.as_deref()
                        == Some(reference)
                {
                    return Ok(child.id().to_owned());
                }
            }
        }
        break;
    }
    Ok(reference.to_owned())
}

pub(in crate::host::pptx_ops) fn resolve_group_child(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
) -> Result<(SlideTarget, String, String), String> {
    let target = resolve_slide(ctx, op, false)?;
    let slide = ctx.slide(&target);
    let group = resolve_group(op, &target, slide)?;
    let child = resolve_group_child_id(slide, &group, target_el(op))?;
    Ok((target, group, child))
}
