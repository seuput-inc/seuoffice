//! Spreadsheet functions used synchronously by the sheet renderer and the
//! workbook tools. The hosts share the pivot wire's number and blank markers.
use crate::wire::{Cell, js_number, num};
use jscompat::{to_number, trim};
use serde_json::{Value, json};

mod axes;
mod charts;
mod colors;
mod definition;
mod fill;
pub(crate) mod formula;
mod sort;

type Reply = Result<Value, String>;

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

pub fn call(name: &str, args: &[Value]) -> Reply {
    let a = arg(args, 0);
    let b = arg(args, 1);
    let c = arg(args, 2);
    match name {
        "domain.parsePivotDefinition" => definition::parse(text(a), text(b), c == true),
        "domain.offsetFormulaRefs" | "domain.shiftFormulaRefs" => formula::rewrite(name, args),
        "domain.offsetFormulaBatch" => formula::batch(text(a), array(b)),
        "domain.shiftSpecForOp" => formula::spec_json(a),
        "domain.shiftIndex" => formula::index(a, b),
        "domain.applyFlashFillTemplate" => fill::apply(array(a), array(b)).map(Value::String),
        "domain.inferFlashFillTemplate" => fill::infer(array(a)),
        "domain.computeSortedRowOrder" => sort::order(array(a), b, c),
        "domain.computeSortChanges" => sort::changes(array(a), array(b), c),
        "domain.applyTint" => Ok(Value::String(colors::tint(
            text(a),
            js_number(b).unwrap_or_default(),
        ))),
        "domain.normalizeStyleColor" => colors::normalize(a),
        "domain.scatterAxisBounds" => Ok(axes::scatter(a, b)),
        "domain.valueAxisScale" => Ok(axes::scale(a, b, c)),
        _ => charts::call(name, a, b, c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_and_deleting_distinguish_anchors_and_structured_references() -> Result<(), String> {
        let formula = json!(r#"=SUM($A$1:B3,Table1[[Q1],[Q2]],"A1",$3:5)"#);
        let shifted = call(
            "domain.shiftFormulaRefs",
            &[
                formula.clone(),
                json!({"op":"delete_rows","row":1,"count":2}),
                json!(true),
                json!("Data"),
            ],
        )?;
        assert_eq!(
            shifted["formula"],
            r#"=SUM($A$1:B1,Table1[[Q1],[Q2]],"A1",$1:3)"#
        );
        assert_eq!(shifted["hasRefError"], false);
        assert_eq!(
            call("domain.offsetFormulaRefs", &[formula, json!(-1), json!(2)])?,
            r#"=SUM($A$1:D2,Table1[[Q1],[Q2]],"A1",$3:4)"#
        );
        Ok(())
    }

    #[test]
    fn named_columns_keep_label_refs_even_when_reordered() -> Result<(), String> {
        let chart = call(
            "domain.buildChartVisual",
            &[json!({
                "id":"new","sheetName":"Bob's","sheetId":"sheet","dataRange":"B2:D4",
                "chartType":"line","columns":["D","B"],
                "values":[["Count","Other","Quarter"],[1,20,"Q1"],[2,30,"Q2"]]
            })],
        )?;
        let series = &chart["chart"]["series"][0];
        assert_eq!(series["categoriesRef"], "'Bob''s'!$D$3:$D$4");
        assert_eq!(series["valuesRef"], "'Bob''s'!$B$3:$B$4");
        assert_eq!(series["categories"], json!(["Q1", "Q2"]));
        Ok(())
    }

    #[test]
    fn copying_the_last_row_keeps_surviving_references() -> Result<(), String> {
        let moved = call(
            "domain.offsetFormulaRefs",
            &[json!("=A1048576+$A$1+XFD:XFD"), json!(1), json!(1)],
        )?;
        assert_eq!(moved, "=#REF!+$A$1+#REF!");
        Ok(())
    }

    #[test]
    fn a_repeated_field_cannot_allocate_an_unbounded_output() {
        let template = json!([{"kind":"field","index":0},{"kind":"field","index":0}]);
        let source = json!(["a".repeat(524_289)]);
        assert!(call("domain.applyFlashFillTemplate", &[template, source]).is_err());
    }

    #[test]
    fn a_microscopic_unit_stops_at_the_axis_limit() -> Result<(), String> {
        let scale = call(
            "domain.valueAxisScale",
            &[json!(10), json!({"majorUnit":1e-12,"max":10})],
        )?;
        assert_eq!(array(&scale["ticks"]).len(), 10_000);
        Ok(())
    }

    #[test]
    fn descending_sort_keeps_ties_in_source_order_and_blanks_last() -> Result<(), String> {
        let sorted = call(
            "domain.computeSortedRowOrder",
            &[
                json!([null, 1, "A", null, "a", 2, 2]),
                json!([0, 0, 1, 0, 1, 0, 0]),
                json!(false),
            ],
        )?;
        assert_eq!(sorted, json!([2, 4, 5, 6, 1, 0, 3]));
        Ok(())
    }
}
