//! Resolve a gallery preset or direct table formatting into the engine patch
//! plus any custom style part that must land in the package first.
use super::{Value, json};
use jscompat::{math_round, to_number, trim, value_to_string, value_truthy};
use pptx_engine::table_edit::{TABLE_STYLE_PRESETS, table_style_preset};
use pptx_engine::table_style::{BUILTIN_TABLE_STYLES, resolve_builtin_table_style_id};

fn cells(raw: &Value) -> Result<Value, String> {
    let Some(cells) = raw.as_array() else {
        return Err(r#"op "setTableStyle": cells must be an array of { "row": number, "col": number } pairs."#.into());
    };
    if cells.len() > 4096 {
        return Err(format!(
            r#"op "setTableStyle": cells takes at most 4096 entries, got {}."#,
            cells.len()
        ));
    }
    let mut output = Vec::new();
    for (i, cell) in cells.iter().enumerate() {
        if !cell.is_object() && !cell.is_array() {
            return Err(format!(
                r#"op "setTableStyle": cells[{i}] must be a {{ row, col }} object."#
            ));
        }
        let integer = |key: &str| {
            cell.get(key)
                .and_then(Value::as_f64)
                .filter(|n| n.fract() == 0.)
        };
        let (Some(row), Some(col)) = (integer("row"), integer("col")) else {
            return Err(format!(
                r#"op "setTableStyle": cells[{i}] row and col must be integers."#
            ));
        };
        if row < 0. || col < 0. {
            return Err(format!(
                r#"op "setTableStyle": cells[{i}] row and col must be >= 0."#
            ));
        }
        output.push(json!({"row":row,"col":col}));
    }
    Ok(Value::Array(output))
}

fn preset(name: &str) -> Result<Value, String> {
    let preset = table_style_preset(name).ok_or_else(|| {
        let names = TABLE_STYLE_PRESETS
            .iter()
            .map(|p| p.0)
            .collect::<Vec<_>>()
            .join(", ");
        format!(r#"op "setTableStyle": unknown styleName "{name}". Presets: {names}."#)
    })?;
    let mut edit = json!({"tblPrXml":preset.tbl_pr_xml,"clearDirectFormatting":true});
    if let Some(b) = &preset.border {
        edit["borderPreset"] = json!("all");
        edit["borderColor"] = json!(b.color);
        edit["borderWidthEmu"] = json!(b.width_emu.0);
    }
    let mut result = json!({"edit":edit});
    if let Some(id) = preset.style_id {
        result["stylePart"] = json!({"styleId":id,"styleDefXml":preset.style_def_xml});
    }
    Ok(result)
}

pub fn resolve(op: &Value) -> Result<Value, String> {
    let field = |k: &str| op.get(k).filter(|v| !v.is_null());
    if let Some(name) = field("styleName") {
        return preset(&value_to_string(Some(name)));
    }
    let mut edit = json!({});
    if let Some(value) = field("styleId") {
        let s = value
            .as_str()
            .filter(|s| !trim(s).is_empty())
            .ok_or(r#"op "setTableStyle": "styleId" must be a built-in style name or GUID."#)?;
        let id = resolve_builtin_table_style_id(s).ok_or_else(|| {
            let names = BUILTIN_TABLE_STYLES
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(r#"op "setTableStyle": unknown styleId "{s}". Built-in styles: {names}."#)
        })?;
        edit["styleId"] = json!(id);
        if op.get("keepFormatting") != Some(&Value::Bool(true)) {
            edit["clearDirectFormatting"] = Value::Bool(true)
        }
    }
    for key in [
        "firstRow", "lastRow", "firstCol", "lastCol", "bandCol", "bandRow", "rtl",
    ] {
        if let Some(v) = field(key) {
            edit[key] = Value::Bool(value_truthy(Some(v)));
        }
    }
    for key in ["shadingColor", "borderColor"] {
        if let Some(v) = field(key) {
            let raw = value_to_string(Some(v));
            let color = trim(&raw);
            let hex = color
                .strip_prefix('#')
                .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()));
            if !hex && !(key == "shadingColor" && v.as_str() == Some("none")) {
                let extra = if key == "shadingColor" {
                    r#" or "none""#
                } else {
                    ""
                };
                return Err(format!(
                    r#"op "setTableStyle": {key} must be #RRGGBB{extra}."#
                ));
            }
            edit[key] = json!(color);
        }
    }
    if let Some(v) = field("borderWidthPt") {
        let width = match v {
            Value::Bool(b) => f64::from(u8::from(*b)),
            _ => to_number(&value_to_string(Some(v))),
        };
        if !width.is_finite() || width <= 0. || width > 1584. {
            return Err(
                r#"op "setTableStyle": borderWidthPt must be a finite number > 0 and <= 1584."#
                    .into(),
            );
        }
        edit["borderWidthEmu"] = json!(math_round(width * 12700.));
    }
    if let Some(v) = field("borderPreset") {
        if !matches!(v.as_str(), Some("all" | "none")) {
            return Err(r#"op "setTableStyle": borderPreset must be "all" or "none"."#.into());
        }
        edit["borderPreset"] = v.clone();
    }
    if let Some(v) = field("cells") {
        edit["cells"] = cells(v)?;
    }
    if edit.as_object().is_none_or(|m| m.is_empty()) {
        return Err(r#"op "setTableStyle" needs "styleName", "styleId" (a built-in style name or GUID) or at least one of firstRow, lastRow, firstCol, lastCol, bandRow, bandCol, shadingColor, borderColor, borderWidthPt, borderPreset."#.into());
    }
    Ok(json!({"edit":edit}))
}
