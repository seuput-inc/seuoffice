use jscompat::JsNum;
use pptx_engine::table_edit::{self, CellRef, TableStyleEdit};
use pptx_engine::table_style::{BUILTIN_TABLE_STYLES, resolve_builtin_table_style_id};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, ensure_op, field, ipc_obj, is_hex_digits, is_true, nonnull, num_field, obj, op_name,
    record, str_field, string, text, truthy,
};
use super::resolve;

type StyleParts = (TableStyleEdit, IpcValue, Option<(&'static str, String)>);

fn style(op: &IpcValue) -> Result<StyleParts, String> {
    let mut edit = TableStyleEdit::default();
    let mut after = Vec::new();
    let mut part = None;
    if nonnull(field(op, "styleName")) {
        let name = str_field(op, "styleName").unwrap_or("");
        let preset = table_edit::table_style_preset(name).ok_or_else(|| {
            format!(
                "op \"setTableStyle\": unknown styleName \"{name}\". Presets: {}.",
                table_edit::TABLE_STYLE_PRESETS
                    .iter()
                    .map(|p| p.0)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        edit.tbl_pr_xml = Some(preset.tbl_pr_xml.clone());
        edit.clear_direct_formatting = Some(true);
        after.extend([
            ("tblPrXml", text(&preset.tbl_pr_xml)),
            ("clearDirectFormatting", IpcValue::Bool(true)),
        ]);
        if let Some(border) = &preset.border {
            edit.border_preset = Some(Some("all".into()));
            edit.border_color = Some(border.color.into());
            edit.border_width_emu = Some(border.width_emu);
            after.extend([
                ("borderPreset", text("all")),
                ("borderColor", text(border.color)),
                ("borderWidthEmu", IpcValue::Number(border.width_emu.0)),
            ]);
        }
        if let (Some(id), Some(xml)) = (preset.style_id, preset.style_def_xml.as_ref()) {
            part = Some((id, xml.clone()));
        }
        return Ok((edit, obj(after), part));
    }
    const FIELDS: &[&str] = &[
        "styleId",
        "firstRow",
        "lastRow",
        "firstCol",
        "lastCol",
        "bandRow",
        "bandCol",
        "rtl",
        "shadingColor",
        "borderColor",
        "borderWidthPt",
        "borderPreset",
        "cells",
    ];
    ensure_op!(
        FIELDS.iter().any(|k| nonnull(field(op, k))),
        "op \"setTableStyle\" needs \"styleName\", \"styleId\" (a built-in style name or GUID) or at least one of firstRow, lastRow, firstCol, lastCol, bandRow, bandCol, shadingColor, borderColor, borderWidthPt, borderPreset."
    );
    if let Some(v) = field(op, "styleId").filter(|v| nonnull(Some(v))) {
        let s = string(v).filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            "op \"setTableStyle\": \"styleId\" must be a built-in style name or GUID.".to_owned()
        })?;
        let id = resolve_builtin_table_style_id(s).ok_or_else(|| {
            format!(
                "op \"setTableStyle\": unknown styleId \"{s}\". Built-in styles: {}.",
                BUILTIN_TABLE_STYLES
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        edit.style_id = Some(id.into());
        after.push(("styleId", text(id)));
        if !is_true(op, "keepFormatting") {
            edit.clear_direct_formatting = Some(true);
            after.push(("clearDirectFormatting", IpcValue::Bool(true)));
        }
    }
    for (key, slot) in [
        ("firstRow", &mut edit.first_row),
        ("lastRow", &mut edit.last_row),
        ("firstCol", &mut edit.first_col),
        ("lastCol", &mut edit.last_col),
        ("bandCol", &mut edit.band_col),
        ("bandRow", &mut edit.band_row),
        ("rtl", &mut edit.rtl),
    ] {
        if let Some(value) = field(op, key).filter(|v| nonnull(Some(v))) {
            let b = truthy(value);
            *slot = Some(b);
            after.push((key, IpcValue::Bool(b)));
        }
    }
    for key in ["shadingColor", "borderColor"] {
        if let Some(value) = field(op, key).filter(|v| nonnull(Some(v))) {
            let s = string(value).unwrap_or("").trim();
            ensure_op!(
                (s.starts_with('#') && is_hex_digits(s, false))
                    || (key == "shadingColor" && s == "none"),
                "op \"setTableStyle\": {key} must be #RRGGBB{}.",
                if key == "shadingColor" {
                    " or \"none\""
                } else {
                    ""
                }
            );
            if key == "shadingColor" {
                edit.shading_color = Some(Some(s.into()));
            } else {
                edit.border_color = Some(s.into());
            }
            after.push((key, text(s)));
        }
    }
    if let Some(v) = field(op, "borderWidthPt").filter(|v| nonnull(Some(v))) {
        let n = match v {
            IpcValue::Number(n) => *n,
            IpcValue::String(s) => s.trim().parse().unwrap_or(f64::NAN),
            IpcValue::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        };
        ensure_op!(
            n.is_finite() && n > 0.0 && n <= 1584.0,
            "op \"setTableStyle\": borderWidthPt must be a finite number > 0 and <= 1584."
        );
        let n = jscompat::math_round(n * 12700.0);
        edit.border_width_emu = Some(JsNum(n));
        after.push(("borderWidthEmu", IpcValue::Number(n)));
    }
    if let Some(v) = field(op, "borderPreset").filter(|v| nonnull(Some(v))) {
        let s = string(v)
            .filter(|s| *s == "all" || *s == "none")
            .ok_or_else(|| {
                "op \"setTableStyle\": borderPreset must be \"all\" or \"none\".".to_owned()
            })?;
        edit.border_preset = Some(Some(s.into()));
        after.push(("borderPreset", text(s)));
    }
    if let Some(v) = field(op, "cells").filter(|v| nonnull(Some(v))) {
        let IpcValue::Array(cells) = v else {
            return Err("op \"setTableStyle\": cells must be an array of { \"row\": number, \"col\": number } pairs.".into());
        };
        ensure_op!(
            cells.len() <= 4096,
            "op \"setTableStyle\": cells takes at most 4096 entries, got {}.",
            cells.len()
        );
        let mut refs = Vec::new();
        let mut values = Vec::new();
        for (i, cell) in cells.iter().enumerate() {
            ensure_op!(
                matches!(cell, IpcValue::Object(_) | IpcValue::Array(_)),
                "op \"setTableStyle\": cells[{i}] must be a {{ row, col }} object."
            );
            let (row, col) = (num_field(cell, "row"), num_field(cell, "col"));
            ensure_op!(
                row.is_some_and(|n| n.is_finite() && n.fract() == 0.0)
                    && col.is_some_and(|n| n.is_finite() && n.fract() == 0.0),
                "op \"setTableStyle\": cells[{i}] row and col must be integers."
            );
            let (row, col) = (row.unwrap_or_default(), col.unwrap_or_default());
            ensure_op!(
                row >= 0.0 && col >= 0.0,
                "op \"setTableStyle\": cells[{i}] row and col must be >= 0."
            );
            refs.push(CellRef { row, col });
            values
                .push(ipc_obj! { "row" => IpcValue::Number(row), "col" => IpcValue::Number(col) });
        }
        edit.cells = Some(refs);
        after.push(("cells", IpcValue::Array(values)));
    }
    Ok((edit, obj(after), part))
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    (op_name(op) == "setTableStyle").then(|| {
        resolve(ctx, op)?;
        style(op)?;
        Ok(())
    })
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    (op_name(op) == "setTableStyle").then(|| {
        let (target, id) = resolve(ctx, op)?;
        let (edit, after, part) = style(op)?;
        if let Some((id, xml)) = part {
            pptx_engine::deck::tables::ensure_table_style_part(ctx.opened, id, &xml);
        }
        ensure_op!(
            pptx_engine::deck::tables::edit_table_style(ctx.slide_mut(&target), &id, &edit),
            "op \"setTableStyle\": table \"{id}\" rejected the style edit."
        );
        let mut result = record(op);
        result.after = after;
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_cell_validation_reports_bad_coordinate() {
        let input = ipc_obj! {
            "cells" => IpcValue::Array(vec![ipc_obj! {
                "row" => IpcValue::Number(1.5), "col" => IpcValue::Number(0.0),
            }]),
        };
        assert!(
            style(&input)
                .unwrap_err()
                .contains("cells[0] row and col must be integers")
        );
    }

    #[test]
    fn preset_carries_direct_format_reset() {
        let (edit, _, _) = style(&ipc_obj! { "styleName" => text("lightGrid") }).unwrap();
        assert_eq!(edit.clear_direct_formatting, Some(true));
        assert_eq!(edit.border_preset, Some(Some("all".into())));
    }
}
