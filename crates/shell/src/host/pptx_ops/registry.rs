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

    pub fn element(&self, target: &SlideTarget, index: usize) -> &SlideElement {
        &slide_elements(self.slide(target))[index]
    }

    pub fn element_mut(&mut self, target: &SlideTarget, index: usize) -> &mut SlideElement {
        &mut self
            .slide_mut(target)
            .elements
            .as_mut()
            .expect("resolved element")[index]
    }
}

impl SlideTarget {
    pub fn index(&self) -> usize {
        let SlideTarget::Slide(index) = self else {
            unreachable!()
        };
        *index
    }
}

macro_rules! ipc_obj {
    ($($k:expr => $v:expr),* $(,)?) => {
        shell_contract::IpcValue::Object(vec![$(($k.into(), $v)),*])
    };
}
pub(in crate::host::pptx_ops) use ipc_obj;

macro_rules! push_opt {
    ($v:expr, $($k:expr => $opt:expr),* $(,)?) => {
        $(if let Some(val) = $opt { $v.push(($k, val)); })*
    };
}
pub(in crate::host::pptx_ops) use push_opt;

macro_rules! map_str {
    ($val:expr, $($k:pat $(if $guard:expr)? => $v:expr),* $(,)?) => {
        match $val { $($k $(if $guard)? => Option::Some($v),)* _ => Option::None }
    };
}
pub(in crate::host::pptx_ops) use map_str;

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

pub(in crate::host::pptx_ops) fn str_owned(value: &IpcValue, name: &str) -> Option<String> {
    str_field(value, name).map(str::to_owned)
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

pub(in crate::host::pptx_ops) fn is_finite_field(value: &IpcValue, name: &str) -> bool {
    num_field(value, name).is_some_and(f64::is_finite)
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

pub(in crate::host::pptx_ops) fn bool_field(value: &IpcValue, name: &str) -> Option<bool> {
    match field(value, name) {
        Some(IpcValue::Bool(b)) => Some(*b),
        _ => None,
    }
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

pub(in crate::host::pptx_ops) fn opt_field<'a>(
    value: &'a IpcValue,
    name: &str,
) -> Option<&'a IpcValue> {
    field(value, name).filter(|v| present(Some(v)))
}

pub(in crate::host::pptx_ops) fn nonnull_field<'a>(
    value: &'a IpcValue,
    name: &str,
) -> Option<&'a IpcValue> {
    field(value, name).filter(|v| nonnull(Some(v)))
}

pub(in crate::host::pptx_ops) fn is_obj_or_arr(value: Option<&IpcValue>) -> bool {
    matches!(value, Some(IpcValue::Object(_) | IpcValue::Array(_)))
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

pub(in crate::host::pptx_ops) fn is_nonneg_int(n: f64) -> bool {
    n.is_finite() && n >= 0.0 && n.fract() == 0.0
}

pub(in crate::host::pptx_ops) fn nonneg_int(value: Option<&IpcValue>) -> Option<usize> {
    num(value)
        .filter(|n| is_nonneg_int(*n) && *n < usize::MAX as f64)
        .map(|n| n as usize)
}

pub(in crate::host::pptx_ops) fn obj(fields: Vec<(&str, IpcValue)>) -> IpcValue {
    IpcValue::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub(in crate::host::pptx_ops) fn text(value: impl Into<String>) -> IpcValue {
    IpcValue::String(value.into())
}

pub(in crate::host::pptx_ops) fn num_v(n: f64) -> IpcValue {
    IpcValue::Number(n)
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

pub(in crate::host::pptx_ops) fn op_in(name: &str, list: &str) -> bool {
    list.split(' ').any(|s| s == name)
}

pub(in crate::host::pptx_ops) fn is_hex_digits(raw: &str, allow_alpha: bool) -> bool {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    (hex.len() == 6 || (allow_alpha && hex.len() == 8))
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(in crate::host::pptx_ops) fn check_hex(
    value: Option<&IpcValue>,
    op: &str,
    label: &str,
    got_style: Option<(&str, &str)>,
) -> Result<String, String> {
    if let Some(s) = value
        .and_then(string)
        .filter(|s| is_hex_digits(s.trim(), true))
    {
        return Ok(s.to_owned());
    }
    let Some((obj_str, arr_str)) = got_style else {
        return Err(format!(
            "op \"{op}\": \"{label}\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\")."
        ));
    };
    let got = match value {
        Some(IpcValue::String(s)) => serde_json::to_string(s).unwrap_or_default(),
        Some(IpcValue::Number(n)) if n.is_finite() => jscompat::number_to_string(*n),
        Some(IpcValue::Bool(b)) => b.to_string(),
        Some(IpcValue::Null | IpcValue::Number(_)) => "null".into(),
        None | Some(IpcValue::Undefined) => "undefined".into(),
        Some(IpcValue::Array(_)) => arr_str.into(),
        _ => obj_str.into(),
    };
    Err(format!(
        "op \"{op}\": \"{label}\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\"), got {got}."
    ))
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
    use ElementType as E;
    match ty {
        Some(E::Text) => "text",
        Some(E::Shape) => "shape",
        Some(E::Picture) => "picture",
        Some(E::Group) => "group",
        Some(E::Table) => "table",
        Some(E::Chart) => "chart",
        Some(E::Passthrough) => "passthrough",
        None => "undefined",
    }
}

pub(in crate::host::pptx_ops) fn parse_text_align(value: &IpcValue) -> Option<TextAlign> {
    map_str!(str_field(value, "align")?, "left" => TextAlign::Left, "center" => TextAlign::Center, "right" => TextAlign::Right, "justify" => TextAlign::Justify)
}

pub(in crate::host::pptx_ops) fn parse_text_anchor(op: &IpcValue) -> Option<TextAnchor> {
    map_str!(str_field(op, "anchor")?, "top" => TextAnchor::Top, "middle" => TextAnchor::Middle, "bottom" => TextAnchor::Bottom)
}

pub(in crate::host::pptx_ops) fn parse_emu_rect(
    op: &IpcValue,
    key: &str,
    round: bool,
) -> Result<EmuRect, String> {
    let (value, name) = (field(op, key), op_name(op));
    let mut v = [0.0; 4];
    let parts = ["x", "y", "cx", "cy"];
    for (i, part) in parts.iter().enumerate() {
        v[i] = value.and_then(|b| num_field(b, part)).ok_or_else(|| {
            format!("op \"{name}\" needs \"{key}\": an EMU rect {{x, y, cx, cy}}.")
        })?;
    }
    for (i, part) in parts.iter().enumerate() {
        ensure_op!(
            v[i].is_finite(),
            "op \"{name}\": \"{key}.{part}\" must be a finite number."
        );
    }
    ensure_op!(
        v[2] >= 0.0 && v[3] >= 0.0,
        "op \"{name}\": \"{key}.cx/cy\" must be >= 0 (EMU)."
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
        "x" => num_v(rect.x.0), "y" => num_v(rect.y.0),
        "cx" => num_v(rect.cx.0), "cy" => num_v(rect.cy.0),
    }
}

pub(in crate::host::pptx_ops) fn infer_data_url_ext(
    raw: &str,
    allow_av: bool,
) -> Option<&'static str> {
    let mime = raw.strip_prefix("data:")?.split([';', ',']).next()?;
    map_str!(mime,
        "image/png" => "png", "image/jpeg" => "jpg", "image/gif" => "gif",
        "image/bmp" => "bmp", "image/webp" => "webp", "image/tiff" => "tif",
        "video/mp4" if allow_av => "mp4", "video/quicktime" if allow_av => "mov",
        "video/webm" if allow_av => "webm", "audio/mpeg" if allow_av => "mp3",
        "audio/wav" if allow_av => "wav", "audio/mp4" if allow_av => "m4a",
    )
}

pub(in crate::host::pptx_ops) fn strip_base64_payload(raw: &str) -> Option<(String, usize)> {
    let encoded = raw
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(',').map(|(_, body)| body))
        .unwrap_or(raw);
    let clean: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let unpadded = clean.trim_end_matches('=');
    let len = unpadded.len();
    if unpadded.is_empty()
        || clean.len() - len > 2
        || !unpadded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return None;
    }
    Some((clean, len))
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
            let (clean, len) = strip_base64_payload(s).ok_or_else(err)?;
            let decoded = base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(&clean[..len])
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
    let tooltip = str_owned(value, "tooltip");
    Ok(Some(match str_field(value, "kind") {
        Some("url") => LinkTarget::Url {
            url: nonempty_str(value, "url").ok_or_else(usage)?.to_owned(),
            tooltip,
        },
        Some("slide") => {
            let n = num_field(value, "slideIndex")
                .filter(|n| is_nonneg_int(*n))
                .ok_or_else(usage)?;
            LinkTarget::Slide {
                slide_index: JsNum(n),
                tooltip,
            }
        }
        Some("action") => {
            let action = str_field(value, "action");
            ensure_op!(
                action.is_some_and(|s| pptx_engine::named_action::NAMED_ACTIONS.contains(&s)),
                "op \"{op_name_str}\" \"{field_label}.action\" must be one of {} (got {}).",
                pptx_engine::named_action::NAMED_ACTIONS.join(", "),
                action
                    .map(|s| serde_json::to_string(s).unwrap_or_default())
                    .unwrap_or_else(|| "undefined".to_owned())
            );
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
        .map(|el| match element_durable_id(el) {
            Ok(Some(durable)) => format!("{} ({durable})", el.id()),
            _ => el.id().to_owned(),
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
                let avail = slides
                    .iter()
                    .map(slide_durable_id)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("op \"{name}\": no slide \"{id}\". Available: [{avail}].")
            }),
        Some(IpcValue::Number(n)) if is_nonneg_int(*n) && *n < slides.len() as f64 => {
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
    Ok(resolve_slide(ctx, op, false)?.index())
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
    let id = ctx.element(&target, index).id().to_owned();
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
    let el = ctx.element(&target, index);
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
    if let Some(el) = slide_elements(slide).iter().find(|e| e.id() == group_id)
        && let SlideElement::Group(group) = el
    {
        for child in group.children.as_deref().unwrap_or(&[]) {
            if matches_element_ref(child, reference)?
                || pptx_engine::identity::group_child_durable_id(el, child)?.as_deref()
                    == Some(reference)
            {
                return Ok(child.id().to_owned());
            }
        }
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
    let el = field(op, "target")
        .and_then(|t| str_field(t, "el"))
        .unwrap_or("");
    let child = resolve_group_child_id(slide, &group, el)?;
    Ok((target, group, child))
}

pub(in crate::host::pptx_ops) fn locate(
    ctx: &mut OpContext<'_>,
    op: &IpcValue,
    allow_part: bool,
) -> Result<(SlideTarget, Option<String>, String), String> {
    if has_group(op) {
        let (target, group, id) = resolve_group_child(ctx, op)?;
        Ok((target, Some(group), id))
    } else {
        let (target, _, id) = resolve_element_id(ctx, op, allow_part)?;
        Ok((target, None, id))
    }
}

#[cfg(test)]
pub(in crate::host::pptx_ops) mod test_util {
    use super::*;
    use shell_ipc_d1::slides::engine::{TxnRequest, TxnResult};

    pub fn deck() -> OpenedPptx {
        pptx_engine::deck::open_pptx(&pptx_engine::blank::create_blank_pptx(0.0).unwrap()).unwrap()
    }
    pub fn run(opened: &mut OpenedPptx, ops: Vec<IpcValue>) -> TxnResult {
        super::super::run_txn(opened, &mut HashMap::new(), &TxnRequest::atomic(ops))
    }
    pub fn slide0() -> IpcValue {
        ipc_obj! { "slide" => num_v(0.0) }
    }
    pub fn target(id: &str) -> IpcValue {
        ipc_obj! { "slide" => num_v(0.0), "el" => text(id) }
    }
    pub fn rect_v(x: f64, y: f64, cx: f64, cy: f64) -> IpcValue {
        ipc_obj! { "x" => num_v(x), "y" => num_v(y), "cx" => num_v(cx), "cy" => num_v(cy) }
    }
    pub fn add_box(x: f64, cx: f64, label: &str) -> IpcValue {
        ipc_obj! {
            "op" => text("addElement"), "target" => slide0(), "kind" => text("textbox"),
            "offset" => rect_v(x, 0.0, cx, 1000000.0),
            "paragraphs" => IpcValue::Array(vec![ipc_obj! {
                "runs" => IpcValue::Array(vec![ipc_obj! { "text" => text(label) }])
            }]),
        }
    }
    pub fn created_id(result: TxnResult) -> String {
        assert!(result.applied, "{:?}", result.failures);
        let IpcValue::String(id) = result.records.unwrap()[0].created.as_ref().unwrap()[0].clone()
        else {
            panic!("expected element id");
        };
        id
    }
    pub fn fixture(label: &str) -> (OpenedPptx, String) {
        let mut opened = deck();
        let id = created_id(run(&mut opened, vec![add_box(0.0, 2000000.0, label)]));
        (opened, id)
    }
}
