use jscompat::{JsNum, JsObject};
use pptx_engine::insert::{
    self, BodyAutoFit, BodyWrap, CellAnchor, NewElementBodyPr, NewElementOptions, NewStroke,
};
use pptx_engine::types::Insets;
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, ensure_op, field, map_str, nonempty_str, now_ms, num, num_field, op_name, opt_field,
    parse_emu_rect, record, resolve_slide, str_field, str_owned, string,
};

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    resolve_slide(ctx, op, true)?;
    parse_emu_rect(op, "offset", false)?;
    ensure_op!(
        nonempty_str(op, "kind").is_some(),
        "op \"addElement\" needs \"kind\": \"textbox\" or a preset geometry name."
    );
    if let Some(v) = opt_field(op, "adjustments") {
        let finite = |v| num(Some(v)).is_some_and(f64::is_finite);
        let valid = match v {
            IpcValue::Object(fields) => fields.iter().all(|(_, v)| finite(v)),
            IpcValue::Array(fields) => fields.iter().all(finite),
            _ => false,
        };
        ensure_op!(
            valid,
            "op \"addElement\": \"adjustments\" must map avLst guide names to finite numbers, e.g. {{adj: 25000}} for roundRect corner radius."
        );
    }
    if let Some(v) = field(op, "bodyPr").and_then(|v| opt_field(v, "autoFit")) {
        ensure_op!(
            matches!(string(v), Some("shrink" | "resize")),
            "op \"addElement\": \"bodyPr.autoFit\" must be \"shrink\" (fit text on overflow) or \"resize\" (grow the shape)."
        );
    }
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    (op_name(op) == "addElement").then(|| validate_inner(op, ctx))
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    (op_name(op) == "addElement").then(|| {
        validate_inner(op, ctx)?;
        let target = resolve_slide(ctx, op, true)?;
        let paragraphs = match field(op, "paragraphs") {
            Some(value @ IpcValue::Array(a)) if !a.is_empty() => {
                let parsed: Vec<pptx_engine::types::Paragraph> = super::ipc_de::decode(value)
                    .map_err(|e| format!("TypeError: argument 0: {e}"))?;
                Some(pptx_engine::generate::tag_hangul_paragraphs(&parsed).unwrap_or(parsed))
            }
            _ => None,
        };
        let adjustments = match field(op, "adjustments") {
            Some(IpcValue::Object(a)) => {
                let mut obj = JsObject::new();
                for (k, v) in a {
                    if let Some(n) = num(Some(v)) { obj.set(k, JsNum(n)); }
                }
                Some(obj)
            }
            Some(IpcValue::Array(a)) => {
                let mut obj = JsObject::new();
                for (i, v) in a.iter().enumerate() {
                    if let Some(n) = num(Some(v)) { obj.set(i.to_string(), JsNum(n)); }
                }
                Some(obj)
            }
            _ => None,
        };
        let body_pr = field(op, "bodyPr").map(|v| NewElementBodyPr {
            wrap: str_field(v, "wrap").and_then(|s| map_str!(s, "square" => BodyWrap::Square, "none" => BodyWrap::None)),
            anchor: str_field(v, "anchor").and_then(|s| map_str!(s, "t" => CellAnchor::T, "ctr" => CellAnchor::Ctr, "b" => CellAnchor::B)),
            insets_emu: field(v, "insetsEmu").and_then(|i| {
                Some(Insets {
                    l: JsNum(num_field(i, "l")?),
                    t: JsNum(num_field(i, "t")?),
                    r: JsNum(num_field(i, "r")?),
                    b: JsNum(num_field(i, "b")?),
                })
            }),
            auto_fit: str_field(v, "autoFit").and_then(|s| map_str!(s, "shrink" => BodyAutoFit::Shrink, "resize" => BodyAutoFit::Resize)),
        });
        let stroke = field(op, "stroke").and_then(|v| {
            Some(NewStroke {
                color: str_field(v, "color")?.into(),
                width_emu: JsNum(num_field(v, "widthEmu")?),
            })
        });
        let options = NewElementOptions {
            kind: str_field(op, "kind").unwrap_or("").into(),
            offset: parse_emu_rect(op, "offset", false)?,
            paragraphs,
            fill_color: str_owned(op, "fill"),
            stroke,
            body_pr,
            adjustments,
            flip_h: None,
            flip_v: None,
        };
        let el = insert::add_element(ctx.slide_mut(&target), &options, &jscompat::random_uuid(), now_ms()?)?;
        let mut result = record(op);
        result.created = Some(vec![el.id.as_ref().map_or(IpcValue::Undefined, |id| IpcValue::String(id.clone()))]);
        Ok(result)
    })
}
