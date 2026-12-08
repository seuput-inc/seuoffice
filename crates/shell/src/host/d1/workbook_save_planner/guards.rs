//! Cross-operation constraints applied before any workbook entry is changed.
use super::xml::JsonExt;
use serde_json::Value;
use std::collections::HashSet;

const SHEET_FIELDS: &str = "edits structuralOps filterStates hyperlinkEdits cfStates dvStates sheetProtections visualAdditions pageSetupStates noteStates tableAdditions pivotAdditions sparklineAdditions formulaValues protectedRangeStates bulkConstantFills tabColorStates tableEdits cellImageAdditions";

fn shifts_sheet(ops: &[Value], names: &HashSet<&str>) -> bool {
    ops.iter().any(|sheet| {
        sheet.str_f("sheetName").is_some_and(|n| names.contains(n))
            && sheet.arr_f("ops").is_some_and(|ops| !ops.is_empty())
    })
}

pub(super) fn validate(request: &Value) -> Result<(), String> {
    let structural = request.opt_arr("structuralOps")?;
    let pivots = request.opt_arr("pivotAdditions")?;
    let sheet_plan = request.get("sheetPlan");
    if !pivots.is_empty() {
        if sheet_plan.is_some() {
            return Err("A new pivot cannot be saved together with sheet management changes — save the pivot first.".into());
        }
        let names: HashSet<_> = pivots
            .iter()
            .flat_map(|p| [p.str_f("sheetName"), p.str_f("sourceSheetName")])
            .flatten()
            .collect();
        if shifts_sheet(structural, &names) {
            return Err("A new pivot cannot be saved together with row/column changes on its sheets — save the pivot first.".into());
        }
    }
    if request.non_null("slicerState").is_some() && sheet_plan.is_some() {
        return Err("Slicer changes cannot be saved together with sheet management changes — save the slicers first.".into());
    }
    let names: HashSet<_> = request
        .opt_arr("tableAdditions")?
        .iter()
        .filter_map(|t| t.str_f("sheetName"))
        .collect();
    if shifts_sheet(structural, &names) {
        return Err("A new table cannot be saved together with row/column changes on its sheet — save the table first.".into());
    }
    let names: HashSet<_> = request
        .opt_arr("tableEdits")?
        .iter()
        .filter(|e| e.get("area").is_some())
        .filter_map(|e| e.str_f("sheetName"))
        .collect();
    if shifts_sheet(structural, &names) {
        return Err("A resized table cannot be saved together with row/column changes on its sheet — save the table first.".into());
    }
    if request.non_null("definedNamesState").is_some()
        && (sheet_plan.is_some()
            || structural
                .iter()
                .any(|s| s.arr_f("ops").is_some_and(|ops| !ops.is_empty())))
    {
        return Err("Defined-name edits cannot be saved together with row/column or sheet changes — save one of them first.".into());
    }
    if let Some(plan) = sheet_plan {
        let (renames, additions, hidden) = (
            plan.opt_arr("renames")?,
            plan.opt_arr("additions")?,
            plan.opt_arr("hiddenChanges")?,
        );
        let renamed: HashSet<_> = renames
            .iter()
            .filter_map(|r| {
                let old = r.str_f("sheetName")?;
                (r.str_f("newName") != Some(old)).then_some(old)
            })
            .collect();
        let mut addressed = HashSet::new();
        for field in SHEET_FIELDS.split_ascii_whitespace() {
            addressed.extend(
                request
                    .opt_arr(field)?
                    .iter()
                    .filter_map(|s| s.str_f("sheetName")),
            );
        }
        addressed.extend(hidden.iter().filter_map(|s| s.str_f("sheetName")));
        addressed.extend(additions.iter().filter_map(|s| s.str_f("sourceSheetName")));
        for addition in additions {
            if let Some(name) = addition.str_f("name")
                && renamed.contains(name)
                && addressed.contains(name)
            {
                return Err(format!(
                    "Sheet \"{name}\" is renamed while a new sheet takes its old name in the same save — save with the new sheet under another name first, then rename it."
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refuses_shifting_a_new_pivot_source() {
        let request = json!({"pivotAdditions":[{"sheetName":"Output","sourceSheetName":"Data"}],"structuralOps":[{"sheetName":"Data","ops":[{"kind":"insertRows"}]}]});
        assert!(validate(&request).unwrap_err().contains("new pivot"));
    }
    #[test]
    fn renamed_sheet_may_not_share_old_name_with_addressed_addition() {
        let request = json!({"sheetPlan":{"renames":[{"sheetName":"Old","newName":"New"}],"additions":[{"name":"Old"}]},"edits":[{"sheetName":"Old"}]});
        assert!(validate(&request).unwrap_err().contains("renamed"));
    }
}
