//! Payload checks shared by both the planning pass and the op adapters.
use super::Value;
use jscompat::trim;

fn color(value: &Value, name: &str, field: &str) -> Result<(), String> {
    if value.as_str().is_some_and(|s| {
        let s = trim(s);
        let hex = s.strip_prefix('#').unwrap_or(s);
        matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }) {
        return Ok(());
    }
    Err(format!(
        r##"op "{name}": "{field}" must be a hex color "#RRGGBB" (or "#RRGGBBAA"), got {value}."##
    ))
}

fn finite(value: &Value, name: &str, field: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!(r#"op "{name}": "{field}" must be a finite number."#))
}

pub fn font(font: &Value) -> Result<(), String> {
    if !font.is_object() && !font.is_array() {
        return Err(r#"op "setFont" needs "font": an ElementFontPatch object."#.into());
    }
    if let Some(v) = font.get("color") {
        color(v, "setFont", "font.color")?;
    }
    if let Some(v) = font.get("highlight").filter(|v| !v.is_null()) {
        color(v, "setFont", "font.highlight")?;
    }
    if let Some(v) = font.get("letterSpacingPt").filter(|v| !v.is_null())
        && finite(v, "setFont", "font.letterSpacingPt")?.abs() > 4000.
    {
        return Err(r#"op "setFont": "font.letterSpacingPt" must be -4000..4000 (points)."#.into());
    }
    if let Some(v) = font.get("fontSizePt")
        && !(1.0..=4000.0).contains(&finite(v, "setFont", "font.fontSizePt")?)
    {
        return Err(r#"op "setFont": "font.fontSizePt" must be 1..4000 (points)."#.into());
    }
    if let Some(step) = font.get("fontSizeStep")
        && (font.get("fontSizePt").is_some()
            || !matches!(step.get("dir").and_then(Value::as_f64), Some(1. | -1.))
            || !matches!(
                step.get("mode").and_then(Value::as_str),
                Some("ladder" | "point")
            ))
    {
        return Err(r#"op "setFont": "font.fontSizeStep" must be { dir: 1 | -1, mode: "ladder" | "point" } and cannot be combined with "font.fontSizePt"."#.into());
    }
    Ok(())
}

pub fn paragraph(fmt: &Value) -> Result<(), String> {
    if !fmt.is_object() && !fmt.is_array() {
        return Err(
            r#"op "setParagraphFormat" needs "format": a ParagraphFormatPatch object."#.into(),
        );
    }
    for (field, min, max) in [
        ("lineSpacingPct", 0., 13200.),
        ("spaceBeforePt", 0., 1584.),
        ("spaceAfterPt", 0., 1584.),
        ("bulletSizePct", 25., 400.),
        ("bulletHangEmu", 0., 51206400.),
    ] {
        if let Some(v) = fmt.get(field)
            && !(min..=max).contains(&finite(
                v,
                "setParagraphFormat",
                &format!("format.{field}"),
            )?)
        {
            return Err(format!(
                r#"op "setParagraphFormat": "format.{field}" must be {min}..{max}."#
            ));
        }
    }
    if let Some(v) = fmt.get("bulletColor") {
        color(v, "setParagraphFormat", "format.bulletColor")?;
    }
    for field in ["bulletChar", "bulletFont", "numType"] {
        if fmt.get(field).is_some_and(|v| !v.is_string()) {
            return Err(format!(
                r#"op "setParagraphFormat": "format.{field}" must be a string."#
            ));
        }
    }
    if let Some(v) = fmt.get("startAt") {
        let n = finite(v, "setParagraphFormat", "format.startAt")?;
        if n < 1. || n.fract() != 0. {
            return Err(
                r#"op "setParagraphFormat": "format.startAt" must be an integer >= 1."#.into(),
            );
        }
    }
    if fmt.get("bullet").and_then(Value::as_str) == Some("blip")
        && !(fmt
            .pointer("/bulletImage/base64")
            .is_some_and(Value::is_string)
            && fmt
                .pointer("/bulletImage/ext")
                .is_some_and(Value::is_string))
    {
        return Err(r#"op "setParagraphFormat": bullet "blip" needs "format.bulletImage": { base64, ext }."#.into());
    }
    if fmt.get("rtl").is_some_and(|v| !v.is_boolean()) {
        return Err(r#"op "setParagraphFormat": "format.rtl" must be a boolean."#.into());
    }
    Ok(())
}

fn required_color(value: Option<&Value>, name: &str, field: &str) -> Result<(), String> {
    match value {
        Some(v) => color(v, name, field),
        None => Err(format!(
            r##"op "{name}": "{field}" must be a hex color "#RRGGBB" (or "#RRGGBBAA"), got undefined."##
        )),
    }
}

fn gradient(patch: &Value, name: &str) -> Result<(), String> {
    let stops = super::items(patch.get("stops"));
    if stops.len() < 2 {
        return Err(format!(
            r#"op "{name}": a gradient needs "stops": at least two {{pos, color}}."#
        ));
    }
    for stop in stops {
        let n = finite(stop.get("pos").unwrap_or(&Value::Null), name, "stops[].pos")?;
        if !(0.0..=1.0).contains(&n) {
            return Err(format!(
                r#"op "{name}": "stops[].pos" must be a fraction 0..1."#
            ));
        }
        required_color(stop.get("color"), name, "stops[].color")?;
    }
    Ok(())
}

fn fill(op: &Value) -> Result<(), String> {
    match op.get("fill"){
        Some(v) if v.as_str()==Some("none")=>Ok(()),
        Some(v) if v.is_string()=>color(v,"setFill","fill"),
        Some(v) if v.is_object() || v.is_array()=>{
            gradient(v,"setFill")?;
            if let Some(angle)=v.get("angle"){finite(angle,"setFill","angle")?;}
            Ok(())
        }
        _=>Err(r##"op "setFill" needs "fill": "none", a "#RRGGBB" color, or a gradient patch object."##.into())
    }
}

fn stroke(op: &Value) -> Result<(), String> {
    let v=match op.get("stroke"){
        Some(Value::Null)=>return Ok(()),
        Some(v) if v.is_object()=>v,
        _=>return Err(r#"op "setStroke" needs "stroke": a stroke patch object, or null to remove the outline."#.into())
    };
    required_color(v.get("color"), "setStroke", "stroke.color")?;
    if finite(
        v.get("widthEmu").unwrap_or(&Value::Null),
        "setStroke",
        "stroke.widthEmu",
    )? <= 0.
    {
        return Err(r#"op "setStroke": "stroke.widthEmu" must be > 0 (12700 EMU = 1pt)."#.into());
    }
    if let Some(g) = v.get("gradient") {
        gradient(g, "setStroke")?;
        finite(
            g.get("angle").unwrap_or(&Value::Null),
            "setStroke",
            "gradient.angle",
        )?;
    }
    Ok(())
}

fn element(op: &Value) -> Result<(), String> {
    if !op
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return Err(r#"op "addElement" needs "kind": "textbox" or a preset geometry name."#.into());
    }
    if let Some(adj) = op.get("adjustments") {
        let valid = match adj {
            Value::Array(items) => items.iter().all(Value::is_number),
            Value::Object(fields) => fields.values().all(Value::is_number),
            _ => false,
        };
        if !valid {
            return Err(r#"op "addElement": "adjustments" must map avLst guide names to finite numbers, e.g. {adj: 25000} for roundRect corner radius."#.into());
        }
    }
    if let Some(v) = op.pointer("/bodyPr/autoFit")
        && !matches!(v.as_str(), Some("shrink" | "resize"))
    {
        return Err(r#"op "addElement": "bodyPr.autoFit" must be "shrink" (fit text on overflow) or "resize" (grow the shape)."#.into());
    }
    Ok(())
}

fn table(op: &Value) -> Result<(), String> {
    use pptx_engine::insert::MAX_INSERT_TABLE_DIM;
    let dimension = |key: &str| {
        op.get(key)
            .and_then(Value::as_f64)
            .filter(|n| n.fract() == 0. && (1.0..=MAX_INSERT_TABLE_DIM).contains(n))
    };
    let (Some(rows), Some(cols)) = (dimension("rows"), dimension("cols")) else {
        return Err(format!(
            r#"op "addTable" needs integer "rows" and "cols" (1..{MAX_INSERT_TABLE_DIM})."#
        ));
    };
    for (key, count, dim) in [
        ("colWidthsEmu", cols, "column"),
        ("rowHeightsEmu", rows, "row"),
    ] {
        if let Some(v) = op.get(key) {
            let list = super::items(Some(v));
            if list.len() != count as usize
                || list.iter().any(|v| v.as_f64().is_none_or(|n| n <= 0.))
            {
                return Err(format!(
                    r#"op "addTable": "{key}" must list exactly {count} positive EMU values (one per {dim})."#
                ));
            }
        }
    }
    if op.get("cellProps").is_some_and(|v| !v.is_array()) {
        return Err(r#"op "addTable": "cellProps" must be a row-major array of per-cell {gridSpan?,rowSpan?,hMerge?,vMerge?,anchor?}."#.into());
    }
    Ok(())
}

fn chart(op: &Value) -> Result<(), String> {
    if !op.get("kind").is_some_and(Value::is_string) {
        return Err(r#"op "addChart" needs "kind"."#.into());
    }
    if super::items(op.get("categories")).is_empty() {
        return Err(r#"op "addChart" needs "categories": at least one category label."#.into());
    }
    let series = super::items(op.get("series"));
    if series.is_empty()
        || series
            .iter()
            .any(|s| !s.get("values").is_some_and(Value::is_array))
    {
        return Err(r#"op "addChart" needs "series": at least one {name, values[]}."#.into());
    }
    if let Some(scheme) = op.get("colorScheme") {
        let colors = super::items(Some(scheme));
        if colors.is_empty() {
            return Err(r##"op "addChart": "colorScheme" must be a non-empty array of "#RRGGBB" series colors (cycled over the series)."##.into());
        }
        for v in colors {
            color(v, "addChart", "colorScheme[]")?;
        }
    }
    if let Some(v) = op.get("holeSizePct") {
        finite(v, "addChart", "holeSizePct")?;
    }
    Ok(())
}

pub fn payload(op: &Value) -> Result<(), String> {
    match op.get("op").and_then(Value::as_str) {
        Some(
            "setTableCell" | "tableMerge" | "tableStructure" | "setTableRowHeight"
            | "setTableCellAnchor" | "setTableColWidth" | "setChart",
        ) => table_edit(op),
        Some("setFill") => fill(op),
        Some("setStroke") => stroke(op),
        Some("addElement") => element(op),
        Some("addTable") => table(op),
        Some("addChart") => chart(op),
        Some("addSmartArt") => {
            if op.get("layout").is_some_and(Value::is_string)
                && op.get("items").is_some_and(Value::is_array)
            {
                Ok(())
            } else {
                Err(r#"op "addSmartArt" needs "layout" and "items"."#.into())
            }
        }
        _ => Err("no validation schema for this operation".into()),
    }
}

pub fn link(req: &Value) -> Result<(), String> {
    use pptx_engine::named_action::NAMED_ACTIONS;
    let name = req.get("name").and_then(Value::as_str).unwrap_or_default();
    let field = req.get("field").and_then(Value::as_str).unwrap_or("link");
    let usage = || {
        format!(
            r#"op "{name}" "{field}" must be {{kind:"url",url}}, {{kind:"slide",slideIndex}}, {{kind:"action",action}} or null."#
        )
    };
    let link = req.get("link").ok_or_else(usage)?;
    if link.is_null() {
        return Ok(());
    }
    match link.get("kind").and_then(Value::as_str) {
        Some("url")
            if link
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()) =>
        {
            Ok(())
        }
        Some("slide")
            if link
                .get("slideIndex")
                .and_then(Value::as_f64)
                .is_some_and(|n| n >= 0. && n.fract() == 0.) =>
        {
            Ok(())
        }
        Some("action") => {
            if link
                .get("action")
                .and_then(Value::as_str)
                .is_some_and(|s| NAMED_ACTIONS.contains(&s))
            {
                return Ok(());
            }
            let action = link
                .get("action")
                .map(ToString::to_string)
                .unwrap_or_else(|| "undefined".into());
            Err(format!(
                r#"op "{name}" "{field}.action" must be one of {} (got {action})."#,
                NAMED_ACTIONS.join(", ")
            ))
        }
        _ => Err(usage()),
    }
}

fn table_edit(op: &Value) -> Result<(), String> {
    let number = |key: &str| op.get(key).is_some_and(Value::is_number);
    let cell = number("row") && number("col");
    let kind = op.get("kind").is_some_and(Value::is_string);
    let error = match op.get("op").and_then(Value::as_str) {
        Some("setTableCell") if !cell || !op.get("paragraphs").is_some_and(Value::is_array) => {
            r#"op "setTableCell" needs "row", "col" and "paragraphs"."#
        }
        Some("tableMerge") if !kind || !cell => r#"op "tableMerge" needs "kind", "row" and "col"."#,
        Some("tableStructure") if !kind || !number("index") => {
            r#"op "tableStructure" needs "kind" and "index"."#
        }
        Some("setTableRowHeight") if !number("row") || !number("hEmu") => {
            r#"op "setTableRowHeight" needs "row" and "hEmu"."#
        }
        Some("setTableCellAnchor") if !cell => r#"op "setTableCellAnchor" needs "row" and "col"."#,
        Some("setTableCellAnchor")
            if !matches!(
                jscompat::value_to_string(op.get("anchor")).as_str(),
                "top" | "middle" | "bottom"
            ) =>
        {
            r#"op "setTableCellAnchor" needs "anchor": top/middle/bottom."#
        }
        Some("setTableColWidth") if !number("col") || !number("wEmu") => {
            r#"op "setTableColWidth" needs "col" and "wEmu"."#
        }
        Some("setChart")
            if !op
                .get("patch")
                .is_some_and(|v| v.is_object() || v.is_array()) =>
        {
            r#"op "setChart" needs "patch": a chart edit object."#
        }
        _ => return Ok(()),
    };
    Err(error.into())
}
