use pptx_engine::chart_insert::{self, NewChartOptions};
use pptx_engine::smartart::{self, NewSmartArtOptions};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, array_field, field, is_hex_digits, nonempty_str, num_field, obj, op_name,
    parse_emu_rect, present, record, rect_ipc, resolve_slide, resolve_slide_index, str_field,
    string, text, truthy,
};

fn known(name: &str) -> bool {
    matches!(name, "addChart" | "addSmartArt")
}

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    resolve_slide(ctx, op, false)?;
    parse_emu_rect(op, "offset", false)?;
    if op_name(op) == "addSmartArt" {
        if str_field(op, "layout").is_none() || array_field(op, "items").is_none() {
            return Err("op \"addSmartArt\" needs \"layout\" and \"items\".".into());
        }
        return Ok(());
    }
    if str_field(op, "kind").is_none() {
        return Err("op \"addChart\" needs \"kind\".".into());
    }
    if array_field(op, "categories").is_none_or(|a| a.is_empty()) {
        return Err("op \"addChart\" needs \"categories\": at least one category label.".into());
    }
    if array_field(op, "series")
        .is_none_or(|a| a.is_empty() || a.iter().any(|s| array_field(s, "values").is_none()))
    {
        return Err("op \"addChart\" needs \"series\": at least one {name, values[]}.".into());
    }
    if let Some(value) = field(op, "colorScheme").filter(|v| present(Some(v))) {
        let IpcValue::Array(colors) = value else {
            return Err("op \"addChart\": \"colorScheme\" must be a non-empty array of \"#RRGGBB\" series colors (cycled over the series).".into());
        };
        if colors.is_empty() {
            return Err("op \"addChart\": \"colorScheme\" must be a non-empty array of \"#RRGGBB\" series colors (cycled over the series).".into());
        }
        for color in colors {
            if !string(color).is_some_and(|s| is_hex_digits(s.trim(), true)) {
                let got = match color {
                    IpcValue::String(s) => serde_json::to_string(s).unwrap_or_default(),
                    IpcValue::Null => "null".into(),
                    IpcValue::Bool(b) => b.to_string(),
                    IpcValue::Number(n) if n.is_finite() => jscompat::number_to_string(*n),
                    IpcValue::Number(_) => "null".into(),
                    IpcValue::Undefined => "undefined".into(),
                    _ => "[object Object]".into(),
                };
                return Err(format!(
                    "op \"addChart\": \"colorScheme[]\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\"), got {got}."
                ));
            }
        }
    }
    if present(field(op, "holeSizePct"))
        && !num_field(op, "holeSizePct").is_some_and(f64::is_finite)
    {
        return Err("op \"addChart\": \"holeSizePct\" must be a finite number.".into());
    }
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
                .ok_or_else(|| "op \"addSmartArt\": the diagram could not be inserted.".to_owned())?
                .element_id
                .map_or(IpcValue::Undefined, IpcValue::String)
        } else {
            let offset = parse_emu_rect(op, "offset", false)?;
            let mut fields = vec![
                ("kind", field(op, "kind").expect("validated kind").clone()),
                (
                    "categories",
                    field(op, "categories")
                        .expect("validated categories")
                        .clone(),
                ),
                (
                    "series",
                    field(op, "series").expect("validated series").clone(),
                ),
                ("offset", rect_ipc(offset)),
            ];
            if let Some(v) = field(op, "barDir").filter(|v| truthy(v)) {
                fields.push(("barDir", v.clone()));
            }
            if let Some(v) = nonempty_str(op, "title") {
                fields.push(("title", text(v)));
            }
            if let Some(v) = field(op, "colorScheme").filter(|v| {
                !matches!(
                    v,
                    IpcValue::Undefined | IpcValue::Null | IpcValue::Bool(false)
                )
            }) {
                fields.push(("colorScheme", v.clone()));
            }
            if let Some(n) = num_field(op, "holeSizePct") {
                fields.push(("holeSizePct", IpcValue::Number(n)));
            }
            let options: NewChartOptions = super::ipc_de::decode(&obj(fields))
                .map_err(|e| format!("TypeError: argument 2: {e}"))?;
            text(
                chart_insert::add_chart(ctx.opened, index, &options, &uuid)?.ok_or_else(|| {
                    "op \"addChart\": the chart could not be inserted.".to_owned()
                })?,
            )
        };
        result.created = Some(vec![id]);
        Ok(result)
    })
}
