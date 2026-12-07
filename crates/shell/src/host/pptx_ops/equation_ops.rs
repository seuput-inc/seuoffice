mod omml_linear;

use jscompat::JsNum;
use pptx_engine::insert::{NewElementOptions, add_element};
use pptx_engine::types::{EmuRect, Paragraph, SlideElement, TextAlign, TextBody, TextRun};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, ensure_op, ensure_text_element, field, ipc_obj, now_ms, num_field, num_v, op_name,
    opt_field, present, record, resolve_element, resolve_slide, str_field, text,
};

const M_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn latex(op: &IpcValue) -> Result<&str, String> {
    let name = op_name(op);
    let latex = str_field(op, "latex")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            format!("op \"{name}\" needs \"latex\": the formula, e.g. \"E = mc^2\" or \"\\\\frac{{a}}{{b}}\".")
        })?;
    omml::latex_to_omml(latex).map_err(|e| {
        format!("op \"{name}\": \"latex\" uses syntax the converter does not cover ({e}). Supported: \\\\frac, \\\\sqrt, ^, _, \\\\sum/\\\\int with limits, \\\\left( \\\\right), matrices, Greek letters, \\\\text{{}}.")
    })?;
    Ok(latex)
}

fn position(op: &IpcValue) -> Result<bool, String> {
    match opt_field(op, "position") {
        None => Ok(false),
        Some(IpcValue::String(s)) if s == "end" => Ok(false),
        Some(IpcValue::String(s)) if s == "start" => Ok(true),
        _ => Err(format!(
            "op \"{}\": \"position\" must be \"start\" or \"end\" (default end).",
            op_name(op)
        )),
    }
}

fn optional_box(op: &IpcValue) -> Result<Option<EmuRect>, String> {
    let Some(value) = opt_field(op, "box") else {
        return Ok(None);
    };
    let finite = |key| num_field(value, key).filter(|n| n.is_finite());
    let rect = finite("x")
        .zip(finite("y"))
        .zip(finite("cx").or_else(|| finite("w")))
        .zip(finite("cy").or_else(|| finite("h")));
    match rect {
        Some((((x, y), cx), cy)) if cx > 0.0 && cy > 0.0 => Ok(Some(EmuRect {
            x: JsNum(x),
            y: JsNum(y),
            cx: JsNum(cx),
            cy: JsNum(cy),
        })),
        _ => Err(format!(
            "op \"{}\": \"box\" must be an EMU rect {{x, y, cx, cy}} for the new text box.",
            op_name(op)
        )),
    }
}

fn equation_run(latex: &str) -> Result<TextRun, String> {
    let inner = omml::latex_to_omml(latex).map_err(|e| e.to_string())?;
    let math = format!("<m:oMath xmlns:m=\"{M_NS}\">{inner}</m:oMath>");
    let linear = omml_linear::omml_to_text(&math);
    let label = if linear.is_empty() {
        latex.trim().to_owned()
    } else {
        linear
    };
    let escaped = label
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let raw = format!(
        "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:a14=\"http://schemas.microsoft.com/office/drawing/2010/main\" Requires=\"a14\"><a14:m><m:oMathPara xmlns:m=\"{M_NS}\"><m:oMathParaPr><m:jc m:val=\"centerGroup\"/></m:oMathParaPr>{math}</m:oMathPara></a14:m></mc:Choice><mc:Fallback><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>{escaped}</a:t></a:r></mc:Fallback></mc:AlternateContent>"
    );
    let mut run = TextRun::default();
    run.text.set(label);
    run.raw_xml.set(raw);
    Ok(run)
}

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    latex(op)?;
    position(op)?;
    let has_el = present(field(op, "target").and_then(|v| field(v, "el")));
    if optional_box(op)?.is_some() {
        resolve_slide(ctx, op, false)?;
        ensure_op!(
            !has_el,
            "op \"{}\": give either target.el (existing text) or \"box\" (new text box), not both.",
            op_name(op)
        );
    } else {
        ensure_op!(
            has_el,
            "op \"{}\" needs target.el (a text or shape element) or \"box\": {{x, y, cx, cy}} to create a text box for the formula.",
            op_name(op)
        );
        let (target, i) = resolve_element(ctx, op, false)?;
        ensure_text_element(op, ctx.element(&target, i))?;
    }
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    (op_name(op) == "insertEquation").then(|| validate_inner(op, ctx))
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    (op_name(op) == "insertEquation").then(|| {
        let run = equation_run(latex(op)?)?;
        let label = run.text.as_deref().unwrap_or_default().to_owned();
        let start = position(op)?;
        let mut para = Paragraph::default();
        para.runs.set(vec![run]);
        para.align.set(TextAlign::Center);
        let mut result = record(op);
        if let Some(offset) = optional_box(op)? {
            let target = resolve_slide(ctx, op, false)?;
            let opts = NewElementOptions {
                kind: "textbox".into(),
                offset,
                paragraphs: Some(vec![para]),
                fill_color: None,
                stroke: None,
                body_pr: None,
                adjustments: None,
                flip_h: None,
                flip_v: None,
            };
            let element = add_element(
                ctx.slide_mut(&target),
                &opts,
                &jscompat::random_uuid(),
                now_ms()?,
            )?;
            result.created = Some(vec![text(element.id.as_deref().unwrap_or_default())]);
            result.after = ipc_obj! { "text" => text(label) };
        } else {
            let (target, i) = resolve_element(ctx, op, false)?;
            let SlideElement::Text(element) = ctx.element_mut(&target, i) else {
                return Err("equation target is not text".into());
            };
            if element.text.is_none() {
                let mut body = TextBody::default();
                body.paragraphs.set(Vec::new());
                element.text.set(body);
            }
            let body = element.text.as_mut().ok_or("missing text body")?;
            if body.paragraphs.is_none() {
                body.paragraphs.set(Vec::new());
            }
            let paragraphs = body.paragraphs.as_mut().ok_or("missing paragraphs")?;
            let only_mark = paragraphs.len() == 1
                && paragraphs[0]
                    .runs
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .all(|r| {
                        r.text.as_deref().unwrap_or("").is_empty()
                            && r.field.as_deref().unwrap_or("").is_empty()
                            && r.raw_xml.as_deref().unwrap_or("").is_empty()
                    });
            if only_mark {
                paragraphs[0] = para;
            } else if start {
                paragraphs.insert(0, para);
            } else {
                paragraphs.push(para);
            }
            let count = paragraphs.len();
            element.dirty.set(true);
            result.after = ipc_obj! { "text" => text(label), "paragraphs" => num_v(count as f64) };
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::super::registry::test_util::{deck, rect_v, slide0};
    use super::*;

    #[test]
    fn equation_has_typeset_math_and_readable_fallback() {
        let run = equation_run(r"\frac{a+b}{c}").unwrap();
        assert_eq!(run.text.as_deref(), Some("(a+b)/c"));
        let xml = run.raw_xml.as_deref().unwrap();
        assert!(xml.contains("<mc:Choice"));
        assert!(xml.contains("<m:f>"));
        assert!(xml.contains("<a:t>(a+b)/c</a:t>"));
    }

    #[test]
    fn validates_box_and_position() {
        let op = ipc_obj! {
            "op" => text("insertEquation"),
            "box" => ipc_obj! { "x" => num_v(0.0), "y" => num_v(1.0), "w" => num_v(2.0), "h" => num_v(3.0) },
        };
        assert_eq!(optional_box(&op).unwrap().unwrap().cx.0, 2.0);
        assert!(!position(&op).unwrap());
        assert!(optional_box(&ipc_obj! { "box" => IpcValue::Null }).is_err());
    }

    #[test]
    fn inserts_math_into_new_textbox_and_existing_text() {
        let mut opened = deck();
        let mut ctx = OpContext::new(&mut opened);
        let box_op = ipc_obj! {
            "op" => text("insertEquation"), "latex" => text(r"\frac{a}{b}"),
            "target" => slide0(), "box" => rect_v(0.0, 0.0, 10000.0, 10000.0),
        };
        validate(&box_op, &mut ctx).unwrap().unwrap();
        let created = apply(&box_op, &mut ctx).unwrap().unwrap();
        assert_eq!(str_field(&created.after, "text"), Some("a/b"));
        let id = created.created.unwrap().remove(0);
        let append = ipc_obj! {
            "op" => text("insertEquation"), "latex" => text("x^2"),
            "target" => ipc_obj! { "slide" => num_v(0.0), "el" => id },
        };
        validate(&append, &mut ctx).unwrap().unwrap();
        let edited = apply(&append, &mut ctx).unwrap().unwrap();
        assert_eq!(field(&edited.after, "paragraphs"), Some(&num_v(2.0)));
        let xml = pptx_engine::deck::patch_slide_xml(&mut ctx.opened.deck.slides[0]);
        assert!(xml.contains("<m:oMath"));
        assert!(xml.contains("x^2"));
    }
}
