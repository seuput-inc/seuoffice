use pptx_engine::chart_insert::{self, NewChartOptions};
use pptx_engine::smartart::{self, NewSmartArtOptions};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, array_field, check_hex, ensure_op, field, is_finite_field, nonempty_str, num_field,
    num_v, obj, op_name, opt_field, parse_emu_rect, present, push_opt, record, rect_ipc,
    resolve_slide, resolve_slide_index, str_field, text, truthy,
};

fn known(name: &str) -> bool {
    matches!(name, "addChart" | "addSmartArt")
}

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    resolve_slide(ctx, op, false)?;
    parse_emu_rect(op, "offset", false)?;
    if op_name(op) == "addSmartArt" {
        ensure_op!(
            str_field(op, "layout").is_some() && array_field(op, "items").is_some(),
            "op \"addSmartArt\" needs \"layout\" and \"items\"."
        );
        return Ok(());
    }
    ensure_op!(
        str_field(op, "kind").is_some(),
        "op \"addChart\" needs \"kind\"."
    );
    ensure_op!(
        array_field(op, "categories").is_some_and(|a| !a.is_empty()),
        "op \"addChart\" needs \"categories\": at least one category label."
    );
    ensure_op!(
        array_field(op, "series")
            .is_some_and(|a| !a.is_empty() && a.iter().all(|s| array_field(s, "values").is_some())),
        "op \"addChart\" needs \"series\": at least one {{name, values[]}}."
    );
    if let Some(value) = opt_field(op, "colorScheme") {
        let Some(IpcValue::Array(colors)) =
            Some(value).filter(|v| matches!(v, IpcValue::Array(a) if !a.is_empty()))
        else {
            return Err("op \"addChart\": \"colorScheme\" must be a non-empty array of \"#RRGGBB\" series colors (cycled over the series).".into());
        };
        for color in colors {
            check_hex(
                Some(color),
                "addChart",
                "colorScheme[]",
                Some(("[object Object]", "[object Object]")),
            )?;
        }
    }
    ensure_op!(
        !present(field(op, "holeSizePct")) || is_finite_field(op, "holeSizePct"),
        "op \"addChart\": \"holeSizePct\" must be a finite number."
    );
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    known(op_name(op)).then(|| validate_inner(op, ctx))
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    known(op_name(op)).then(|| {
        validate_inner(op, ctx)?;
        let index = resolve_slide_index(ctx, op)?;
        let uuid = jscompat::random_uuid();
        let mut result = record(op);
        let id = if op_name(op) == "addSmartArt" {
            let options = NewSmartArtOptions {
                layout: str_field(op, "layout").unwrap_or("").into(),
                items: super::ipc_de::decode(field(op, "items").expect("validated items"))
                    .map_err(|e| format!("TypeError: argument 2: {e}"))?,
                offset: parse_emu_rect(op, "offset", false)?,
            };
            smartart::add_smart_art(ctx.opened, index, &options, &uuid)?
                .ok_or("op \"addSmartArt\": the diagram could not be inserted.")?
                .element_id
                .map_or(IpcValue::Undefined, IpcValue::String)
        } else {
            let offset = parse_emu_rect(op, "offset", false)?;
            let mut fields = vec![
                ("kind", field(op, "kind").expect("validated kind").clone()),
                ("categories", field(op, "categories").expect("validated categories").clone()),
                ("series", field(op, "series").expect("validated series").clone()),
                ("offset", rect_ipc(offset)),
            ];
            push_opt!(fields,
                "barDir" => field(op, "barDir").filter(|v| truthy(v)).cloned(),
                "title" => nonempty_str(op, "title").map(text),
                "colorScheme" => field(op, "colorScheme").filter(|v| !matches!(v, IpcValue::Undefined | IpcValue::Null | IpcValue::Bool(false))).cloned(),
                "holeSizePct" => num_field(op, "holeSizePct").map(num_v),
            );
            let options: NewChartOptions = super::ipc_de::decode(&obj(fields))
                .map_err(|e| format!("TypeError: argument 2: {e}"))?;
            text(
                chart_insert::add_chart(ctx.opened, index, &options, &uuid)?
                    .ok_or("op \"addChart\": the chart could not be inserted.")?,
            )
        };
        result.created = Some(vec![id]);
        Ok(result)
    })
}
