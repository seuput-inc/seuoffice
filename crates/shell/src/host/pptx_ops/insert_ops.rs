mod chart_ops;
mod clipboard_ops;
pub(super) mod ipc_de;
mod media_ops;
mod shape_ops;

use jscompat::JsNum;
use pptx_engine::insert::{CellAnchor, MAX_INSERT_TABLE_DIM, NewTableCellProps, NewTableOptions};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::registry::{
    OpContext, bool_field, field, num, num_field, op_name, parse_emu_rect, record, resolve_slide,
    resolve_slide_index, str_field, text,
};

fn dimensions(op: &IpcValue) -> Result<(f64, f64), String> {
    let valid =
        |n: f64| n.is_finite() && n.fract() == 0.0 && (1.0..=MAX_INSERT_TABLE_DIM).contains(&n);
    match (num_field(op, "rows"), num_field(op, "cols")) {
        (Some(r), Some(c)) if valid(r) && valid(c) => Ok((r, c)),
        _ => Err(format!(
            "op \"addTable\" needs integer \"rows\" and \"cols\" (1..{MAX_INSERT_TABLE_DIM})."
        )),
    }
}

fn sizes(op: &IpcValue, key: &str, count: f64, unit: &str) -> Result<Option<Vec<JsNum>>, String> {
    match field(op, key) {
        None | Some(IpcValue::Undefined) => Ok(None),
        Some(IpcValue::Array(items))
            if items.len() == count as usize
                && items
                    .iter()
                    .all(|v| num(Some(v)).is_some_and(|n| n.is_finite() && n > 0.0)) =>
        {
            Ok(Some(
                items
                    .iter()
                    .filter_map(|v| num(Some(v)).map(JsNum))
                    .collect(),
            ))
        }
        _ => Err(format!(
            "op \"addTable\": \"{key}\" must list exactly {count} positive EMU values (one per {unit})."
        )),
    }
}

fn props(op: &IpcValue) -> Result<Option<Vec<Vec<Option<NewTableCellProps>>>>, String> {
    let Some(value) = field(op, "cellProps").filter(|v| !matches!(v, IpcValue::Undefined)) else {
        return Ok(None);
    };
    let IpcValue::Array(rows) = value else {
        return Err("op \"addTable\": \"cellProps\" must be a row-major array of per-cell {gridSpan?,rowSpan?,hMerge?,vMerge?,anchor?}.".into());
    };
    Ok(Some(
        rows.iter()
            .map(|row| match row {
                IpcValue::Array(cells) => cells
                    .iter()
                    .map(|cell| {
                        if matches!(cell, IpcValue::Null | IpcValue::Undefined) {
                            return None;
                        }
                        Some(NewTableCellProps {
                            grid_span: num_field(cell, "gridSpan").map(JsNum),
                            row_span: num_field(cell, "rowSpan").map(JsNum),
                            h_merge: bool_field(cell, "hMerge"),
                            v_merge: bool_field(cell, "vMerge"),
                            anchor: match str_field(cell, "anchor") {
                                Some("t") => Some(CellAnchor::T),
                                Some("ctr") => Some(CellAnchor::Ctr),
                                Some("b") => Some(CellAnchor::B),
                                _ => None,
                            },
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect(),
    ))
}

fn options(op: &IpcValue) -> Result<NewTableOptions, String> {
    let offset = parse_emu_rect(op, "offset", false)?;
    let (rows, cols) = dimensions(op)?;
    Ok(NewTableOptions {
        rows: JsNum(rows),
        cols: JsNum(cols),
        offset,
        col_widths_emu: sizes(op, "colWidthsEmu", cols, "column")?,
        row_heights_emu: sizes(op, "rowHeightsEmu", rows, "row")?,
        cell_props: props(op)?,
    })
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    if op_name(op) != "addTable" {
        return media_ops::validate(op, ctx)
            .or_else(|| chart_ops::validate(op, ctx))
            .or_else(|| clipboard_ops::validate(op, ctx))
            .or_else(|| shape_ops::validate(op, ctx));
    }
    Some((|| {
        resolve_slide(ctx, op, false)?;
        options(op)?;
        Ok(())
    })())
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    if op_name(op) != "addTable" {
        return media_ops::apply(op, ctx)
            .or_else(|| chart_ops::apply(op, ctx))
            .or_else(|| clipboard_ops::apply(op, ctx))
            .or_else(|| shape_ops::apply(op, ctx));
    }
    Some((|| {
        let index = resolve_slide_index(ctx, op)?;
        let opts = options(op)?;
        let id = pptx_engine::deck::add_table(ctx.opened, index, &opts)?
            .ok_or_else(|| "op \"addTable\": the table could not be inserted.".to_owned())?;
        let mut result = record(op);
        result.created = Some(vec![text(id)]);
        Ok(result)
    })())
}

#[cfg(test)]
mod tests {
    use super::super::registry::{ipc_obj, obj};
    use super::*;

    fn op(fields: Vec<(&str, IpcValue)>) -> IpcValue {
        let mut values = vec![("op", text("addTable"))];
        values.extend(fields);
        obj(values)
    }

    fn sample_table() -> IpcValue {
        op(vec![
            (
                "offset",
                ipc_obj! {
                    "x" => IpcValue::Number(0.0), "y" => IpcValue::Number(0.0),
                    "cx" => IpcValue::Number(100.0), "cy" => IpcValue::Number(100.0),
                },
            ),
            ("rows", IpcValue::Number(1.0)),
            ("cols", IpcValue::Number(2.0)),
            (
                "colWidthsEmu",
                IpcValue::Array(vec![IpcValue::Number(40.0), IpcValue::Number(60.0)]),
            ),
            (
                "cellProps",
                IpcValue::Array(vec![IpcValue::Array(vec![
                    ipc_obj! { "gridSpan" => IpcValue::Number(2.0) },
                    ipc_obj! { "hMerge" => IpcValue::Bool(true) },
                ])]),
            ),
        ])
    }

    #[test]
    fn table_dimensions_and_cell_merges_are_preserved() {
        let opts = options(&sample_table()).unwrap();
        assert_eq!(
            opts.col_widths_emu
                .unwrap()
                .iter()
                .map(|v| v.0)
                .collect::<Vec<_>>(),
            vec![40.0, 60.0]
        );
        let cells = opts.cell_props.unwrap();
        assert_eq!(cells[0][0].as_ref().unwrap().grid_span.unwrap().0, 2.0);
        assert_eq!(cells[0][1].as_ref().unwrap().h_merge, Some(true));
    }

    #[test]
    fn invalid_grid_width_reports_source_field() {
        let input = op(vec![(
            "colWidthsEmu",
            IpcValue::Array(vec![IpcValue::Number(f64::INFINITY)]),
        )]);
        assert!(
            sizes(&input, "colWidthsEmu", 1.0, "column")
                .unwrap_err()
                .contains("colWidthsEmu")
        );
    }

    #[test]
    fn inserted_table_xml_preserves_grid_spans() {
        let slide = pptx_engine::types::Slide::default();
        let xml = pptx_engine::insert::build_table_xml(
            &slide,
            &options(&sample_table()).unwrap(),
            "00000000-0000-4000-8000-000000000000",
        );
        assert!(xml.contains("gridSpan=\"2\""));
        assert!(xml.contains("hMerge=\"1\""));
        assert!(xml.contains("w=\"40\""));
        assert!(xml.contains("w=\"60\""));
    }
}
