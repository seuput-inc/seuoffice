//! The slides op layer, ported from `packages/pptx-ops/src`.
//!
//! The host keeps the open deck, archive buffers, snapshots and registered
//! implementations. Only operation indices and validation results cross the
//! transaction boundary, so media never needs a second copy.
use serde_json::{Value, json};

mod animation;
mod arrange;
mod edit;
mod element;
mod equation;
mod font;
mod script;
mod slide;
mod table;
mod target;
mod transaction;
mod units;
mod validate;
mod withhold;

type Callback<'a> = dyn Fn(&str, Value) -> Result<Value, String> + 'a;

fn items(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn charge(v: &Value, budget: &mut usize, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("operation nesting exceeds limit".into());
    }
    let mut spend = |n| -> Result<(), String> {
        *budget = budget
            .checked_sub(n)
            .ok_or("operation data exceeds limit")?;
        Ok(())
    };
    spend(64)?;
    match v {
        Value::String(s) => spend(s.len())?,
        Value::Array(arr) => {
            for x in arr {
                charge(x, budget, depth + 1)?;
            }
        }
        Value::Object(obj) => {
            for (key, x) in obj {
                *budget = budget
                    .checked_sub(key.len())
                    .ok_or("operation data exceeds limit")?;
                charge(x, budget, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn call(name: &str, args: &[Value], callback: &Callback<'_>) -> Result<Value, String> {
    // Bound the work before deserializing model types or cloning payloads.
    let mut budget = 64 * 1024 * 1024;
    for arg in args {
        charge(arg, &mut budget, 0)?;
    }
    let first = args.first().unwrap_or(&Value::Null);
    let second = args.get(1).unwrap_or(&Value::Null);
    match name {
        "resolveSlide" => Ok(target::slide(first, second).unwrap_or_else(Value::String)),
        "resolveElement" => Ok(target::element(first, second).unwrap_or_else(Value::String)),
        "resolveChild" => target::child(first, second, args.get(2).unwrap_or(&Value::Null)),
        "withheldLabel" => Ok(json!(withhold::label(first))),
        "withholdScope" => Ok(json!(withhold::scope(first.as_str().unwrap_or_default()))),
        "guardWithheld" => withhold::check(first.as_str().unwrap_or_default(), second, callback),
        "slidePlan" => Ok(slide::plan(first, second).unwrap_or_else(Value::String)),
        "layoutPath" => Ok(slide::layout(first, second).unwrap_or_else(Value::String)),
        "animationItems" => Ok(slide::animations(first, second).unwrap_or_else(Value::String)),
        "backdropIndexes" => Ok(slide::backdrops(first, second)),
        "elementPlan" => Ok(element::plan(first, second).unwrap_or_else(Value::String)),
        "insertOffset" => Ok(element::rect(first, "offset").unwrap_or_else(Value::String)),
        "validatePayload" => Ok(json!(validate::payload(first).err())),
        "validateLink" => Ok(json!(validate::link(first).err())),
        "validateFont" => Ok(json!(validate::font(first).err())),
        "validateParagraph" => Ok(json!(validate::paragraph(first).err())),
        "isLengthKey" => Ok(Value::Bool(units::is_length(
            first.as_str().unwrap_or_default(),
            second.as_str(),
        ))),
        "resolveTableStyle" => Ok(table::resolve(first).unwrap_or_else(Value::String)),
        "timeline" => {
            Ok(animation::timeline(first, second, args.get(2)).unwrap_or_else(Value::String))
        }
        "equationRun" => equation::equation(
            first.as_str().unwrap_or_default(),
            second.as_str().unwrap_or_default(),
        ),
        "distributeOnSlide" => arrange::distribute(
            first,
            second,
            args.get(2).and_then(Value::as_bool).unwrap_or(false),
        ),
        "connectorGeometry" => Ok(arrange::connector(first, second, args)),
        "resolveConnectorWidthEmu" => Ok(arrange::width(first)),
        "applyEditParagraphs" => edit::paragraphs(items(Some(first)), items(Some(second))),
        "levelsChanged" => Ok(edit::levels(items(Some(first)), items(Some(second)))),
        "collectParagraphFormatPatches" => Ok(edit::patches(items(Some(first)))),
        "fontSizeDriftNote" => Ok(edit::drift(
            items(Some(first)),
            items(Some(second)),
            items(args.get(2)),
        )),
        "mapScriptOps" => script::map(first, second),
        "applyFontSizeStep" => Ok(json!(font::step(first, second, items(args.get(2))))),
        "runTxn" => transaction::execute(first, callback),
        "parseLength" => Ok(json!(first.as_str().and_then(units::parse))),
        _ => Err(format!("unknown slides operation: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_bounded_before_dispatch() {
        let mut nested = Value::Null;
        for _ in 0..70 {
            nested = Value::Array(vec![nested]);
        }
        let error = call("applyEditParagraphs", &[nested], &|_, _| unreachable!());
        assert_eq!(error, Err("operation nesting exceeds limit".into()));
        let mut budget = 80;
        assert!(charge(&json!({"text":"a"}), &mut budget, 0).is_err());
    }

    #[test]
    fn indexed_template_runs_preserve_live_fields_and_clear_only_explicit_marks() {
        let old = json!({"runs":[{"text":"x","redact":"label","underlineImplicit":true,"hyperlink":"slide:0","hyperlinkRId":"rId1"}]});
        let edited = json!({"runs":[{"text":"abc","srcRun":0},{"text":"def","srcRun":0,"link":null,"redact":null}]});
        let result = edit::paragraphs(&[old], &[edited]);
        assert_eq!(
            result,
            Ok(json!([{"runs":[
                {"text":"abc","redact":"label","underlineImplicit":true,"hyperlink":"slide:0","hyperlinkRId":"rId1"},
                {"text":"def","underline":false}
            ]}]))
        );
    }

    #[test]
    fn timeline_defers_position_bounds_until_apply() {
        let op = json!({"op":"reorderAnimation","seq":1,"to":0});
        assert!(animation::timeline(&op, &Value::Null, None).is_ok());
        assert!(animation::timeline(&op, &Value::Null, Some(&json!([]))).is_err());
        assert_eq!(
            animation::timeline(&op, &Value::Null, Some(&json!([{"spid":1},{"spid":2}]))),
            Ok(json!({"items":[{"spid":2},{"spid":1}],"after":{"seq":0,"count":2}}))
        );
    }

    #[test]
    fn oversized_and_deep_formulas_are_refused_before_the_tree_walk() {
        assert!(equation::omml_to_text(&"<m:e>".repeat(70)).is_err());
        assert!(equation::omml_to_text(&"x".repeat(2 * 1024 * 1024 + 1)).is_err());
    }
}
