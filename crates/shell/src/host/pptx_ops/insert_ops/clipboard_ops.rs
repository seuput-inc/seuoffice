use pptx_engine::deck::clipboard::{self, ElementClipboardItem, ShiftEmu};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, array_field, field, num_field, op_name, record, resolve_slide, resolve_slide_index,
};

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    resolve_slide(ctx, op, false)?;
    if array_field(op, "items").is_none_or(|items| items.is_empty()) {
        return Err("op \"pasteElements\" needs \"items\": copied element data.".into());
    }
    if num_field(op, "dx").is_none() || num_field(op, "dy").is_none() {
        return Err("op \"pasteElements\" needs \"dx\"/\"dy\" (EMU offsets).".into());
    }
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    (op_name(op) == "pasteElements").then(|| validate_inner(op, ctx))
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    (op_name(op) == "pasteElements").then(|| {
        validate_inner(op, ctx)?;
        let index = resolve_slide_index(ctx, op)?;
        let items: Vec<ElementClipboardItem> =
            super::ipc_de::decode(field(op, "items").expect("validated items"))
                .map_err(|e| format!("TypeError: argument 2: {e}"))?;
        let ids = clipboard::paste_elements(
            ctx.opened,
            index,
            &items,
            ShiftEmu {
                dx: num_field(op, "dx").unwrap_or_default(),
                dy: num_field(op, "dy").unwrap_or_default(),
            },
        )?
        .ok_or_else(|| {
            "op \"pasteElements\": the clipboard items could not be pasted.".to_owned()
        })?;
        let mut result = record(op);
        result.created = Some(ids.into_iter().map(IpcValue::String).collect());
        Ok(result)
    })
}
