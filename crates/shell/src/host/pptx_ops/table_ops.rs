mod chart_edit;
mod style_edit;

use pptx_engine::deck::tables::{self, TableMergeOp, TableStructureOp};
use pptx_engine::types::ElementType;
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, SlideTarget, array_field, ipc_obj, is_true, nonneg_int, num_field, op_name,
    parse_text_anchor, record, resolve_typed_element, slide_elements, str_field, text,
};

fn resolve(ctx: &mut OpContext<'_>, op: &IpcValue) -> Result<(SlideTarget, String), String> {
    resolve_typed_element(ctx, op, ElementType::Table, "table")
}

fn known(name: &str) -> bool {
    matches!(
        name,
        "setTableCell"
            | "tableMerge"
            | "tableStructure"
            | "setTableRowHeight"
            | "setTableColWidth"
            | "setTableCellAnchor"
    )
}

fn validate_fields(op: &IpcValue) -> Result<(), String> {
    let has_num = |k| num_field(op, k).is_some();
    match op_name(op) {
        "setTableCell"
            if !has_num("row") || !has_num("col") || array_field(op, "paragraphs").is_none() =>
        {
            Err("op \"setTableCell\" needs \"row\", \"col\" and \"paragraphs\".".into())
        }
        "tableMerge" if str_field(op, "kind").is_none() || !has_num("row") || !has_num("col") => {
            Err("op \"tableMerge\" needs \"kind\", \"row\" and \"col\".".into())
        }
        "tableStructure" if str_field(op, "kind").is_none() || !has_num("index") => {
            Err("op \"tableStructure\" needs \"kind\" and \"index\".".into())
        }
        "setTableRowHeight" if !has_num("row") || !has_num("hEmu") => {
            Err("op \"setTableRowHeight\" needs \"row\" and \"hEmu\".".into())
        }
        "setTableColWidth" if !has_num("col") || !has_num("wEmu") => {
            Err("op \"setTableColWidth\" needs \"col\" and \"wEmu\".".into())
        }
        "setTableCellAnchor" if !has_num("row") || !has_num("col") => {
            Err("op \"setTableCellAnchor\" needs \"row\" and \"col\".".into())
        }
        "setTableCellAnchor" if parse_text_anchor(op).is_none() => {
            Err("op \"setTableCellAnchor\" needs \"anchor\": top/middle/bottom.".into())
        }
        _ => Ok(()),
    }
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    if !known(op_name(op)) {
        return chart_edit::validate(op, ctx).or_else(|| style_edit::validate(op, ctx));
    }
    Some((|| {
        resolve(ctx, op)?;
        validate_fields(op)
    })())
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    if !known(op_name(op)) {
        return chart_edit::apply(op, ctx).or_else(|| style_edit::apply(op, ctx));
    }
    Some((|| {
        let (target, id) = resolve(ctx, op)?;
        validate_fields(op)?;
        let mut result = record(op);
        let n = |key| num_field(op, key).unwrap_or(f64::NAN);
        match op_name(op) {
            "setTableRowHeight" => {
                if !tables::set_table_row_height(ctx.slide_mut(&target), &id, n("row"), n("hEmu")) {
                    return Err(format!(
                        "op \"setTableRowHeight\": row {} does not exist on \"{id}\".",
                        n("row")
                    ));
                }
            }
            "setTableColWidth" => {
                if !tables::set_table_col_width(ctx.slide_mut(&target), &id, n("col"), n("wEmu")) {
                    return Err(format!(
                        "op \"setTableColWidth\": column {} does not exist on \"{id}\".",
                        n("col")
                    ));
                }
            }
            "setTableCell" => {
                let edited = array_field(op, "paragraphs").unwrap_or(&[]);
                let old = slide_elements(ctx.slide(&target))
                    .iter()
                    .find(|el| el.id() == id)
                    .and_then(|el| match el {
                        pptx_engine::types::SlideElement::Table(table) => table
                            .rows
                            .as_ref()
                            .and_then(|rows| {
                                rows.get(nonneg_int(Some(&IpcValue::Number(n("row"))))?)
                            })
                            .and_then(|row| row.get(nonneg_int(Some(&IpcValue::Number(n("col"))))?))
                            .and_then(|cell| cell.text.as_ref())
                            .and_then(|text| text.paragraphs.as_ref()),
                        _ => None,
                    });
                let mut paragraphs =
                    super::edit_text::apply_edit_paragraphs(old.map_or(&[], Vec::as_slice), edited);
                for (index, patch) in super::edit_text::collect_paragraph_format_patches(edited) {
                    if let Some(paragraph) = paragraphs.get_mut(index) {
                        pptx_engine::deck::text::apply_paragraph_format(
                            std::slice::from_mut(paragraph),
                            &patch.patch,
                        );
                    }
                }
                if !tables::edit_table_cell_text(
                    ctx.slide_mut(&target),
                    &id,
                    n("row"),
                    n("col"),
                    &paragraphs,
                ) {
                    return Err(format!(
                        "op \"setTableCell\": cell ({}, {}) does not exist on table \"{id}\".",
                        n("row"),
                        n("col")
                    ));
                }
            }
            "setTableCellAnchor" => {
                let anchor =
                    parse_text_anchor(op).unwrap_or(pptx_engine::types::TextAnchor::Bottom);
                if !tables::set_table_cell_anchor(
                    ctx.slide_mut(&target),
                    &id,
                    n("row"),
                    n("col"),
                    anchor,
                ) {
                    return Err(format!(
                        "op \"setTableCellAnchor\": cell ({}, {}) does not exist on \"{id}\".",
                        n("row"),
                        n("col")
                    ));
                }
            }
            "tableMerge" => {
                let kind = str_field(op, "kind").unwrap_or("");
                let (row, col) = (n("row"), n("col"));
                let operation = match kind {
                    "merge-right" => Some(TableMergeOp::MergeRight { row, col }),
                    "merge-down" => Some(TableMergeOp::MergeDown { row, col }),
                    "split" => Some(TableMergeOp::Split { row, col }),
                    _ => None,
                };
                let SlideTarget::Slide(index) = target else {
                    unreachable!()
                };
                let changed = match operation {
                    Some(operation) => tables::merge_table_cells(ctx.opened, index, &id, &operation)?,
                    None => None,
                }
                .ok_or_else(|| format!("op \"tableMerge\": {kind} is not possible at ({row}, {col}) — check merge boundaries."))?;
                result.after = ipc_obj! { "elementId" => text(changed) };
            }
            "tableStructure" => {
                let kind = str_field(op, "kind").unwrap_or("");
                let ix = n("index");
                let before = is_true(op, "before").then_some(true);
                let operation = match kind {
                    "insert-row" => Some(TableStructureOp::InsertRow { index: ix, before }),
                    "delete-row" => Some(TableStructureOp::DeleteRow { index: ix }),
                    "insert-col" => Some(TableStructureOp::InsertCol { index: ix, before }),
                    "delete-col" => Some(TableStructureOp::DeleteCol { index: ix }),
                    _ => None,
                };
                let SlideTarget::Slide(index) = target else {
                    unreachable!()
                };
                let changed = match operation {
                    Some(operation) => tables::edit_table_structure(ctx.opened, index, &id, &operation)?,
                    None => None,
                }
                .ok_or_else(|| format!("op \"tableStructure\": {kind} at index {ix} failed (merges crossing the boundary?)."))?;
                result.after = ipc_obj! { "elementId" => text(changed) };
            }
            _ => unreachable!(),
        }
        Ok(result)
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_and_dimension_validation_keep_original_errors() {
        let merge = ipc_obj! { "op" => text("tableMerge"), "kind" => text("merge-right"), "row" => IpcValue::Number(0.0) };
        assert_eq!(
            validate_fields(&merge).unwrap_err(),
            "op \"tableMerge\" needs \"kind\", \"row\" and \"col\"."
        );
        let height = ipc_obj! { "op" => text("setTableRowHeight"), "row" => IpcValue::Number(1.0) };
        assert_eq!(
            validate_fields(&height).unwrap_err(),
            "op \"setTableRowHeight\" needs \"row\" and \"hEmu\"."
        );
    }
}
