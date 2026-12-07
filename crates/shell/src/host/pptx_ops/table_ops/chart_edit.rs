use pptx_engine::deck::charts::{self, ChartEditPatch};
use pptx_engine::types::ElementType;
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, ensure_op, field, is_obj_or_arr, op_name, record, resolve_typed_element,
};

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    (op_name(op) == "setChart").then(|| {
        resolve_typed_element(ctx, op, ElementType::Chart, "chart")?;
        ensure_op!(
            is_obj_or_arr(field(op, "patch")),
            "op \"setChart\" needs \"patch\": a chart edit object."
        );
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    (op_name(op) == "setChart").then(|| {
        let (target, id) = resolve_typed_element(ctx, op, ElementType::Chart, "chart")?;
        let index = target.index();
        let value =
            field(op, "patch").ok_or("op \"setChart\" needs \"patch\": a chart edit object.")?;
        let patch: ChartEditPatch = super::super::insert_ops::ipc_de::decode(value)
            .map_err(|e| format!("TypeError: argument 3: {e}"))?;
        charts::mark_chart_editable(&mut ctx.opened.deck.slides[index], &id);
        ensure_op!(
            charts::edit_chart_element(ctx.opened, index, &id, &patch)?,
            "op \"setChart\": chart \"{id}\" rejected the edit."
        );
        let mut result = record(op);
        result.after = value.clone();
        Ok(result)
    })
}
