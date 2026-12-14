//! Recover editable table geometry, including merged rows.
use super::*;
use text::{pitch, runs};
fn row_height(row: &[TableCell]) -> Option<f64> {
    row.iter()
        .filter(|c| c.v_merge.is_none())
        .map(|c| c.bounds.height())
        .reduce(f64::min)
        .map(|h| tw(h).max(1.))
}
pub(super) fn heights(t: &TableBlock) -> Vec<Option<f64>> {
    let mut heights: Vec<_> = t
        .rows
        .iter()
        .map(|r| row_height(r).map(|v| v / 20.))
        .collect();
    if heights.iter().any(Option::is_none)
        && let Some(ys) = t.row_boundaries()
    {
        let intervals: Vec<_> = ys
            .windows(2)
            .filter_map(|pair| match pair {
                [a, b] => Some((a - b).max(1.)),
                _ => None,
            })
            .collect();
        let h = t.bounds.height();
        if intervals.len() == heights.len()
            && (intervals.iter().sum::<f64>() - h).abs() <= (h * 0.02).max(4.)
        {
            for (value, bound) in heights.iter_mut().zip(intervals) {
                value.get_or_insert(bound);
            }
        }
    }
    heights
}
fn squeeze(t: &TableBlock, scale: f64) -> f64 {
    if t.separator_rule.is_some() || t.rows.iter().flatten().any(|c| c.v_merge.is_some()) {
        return 1.;
    }
    let target = t.bounds.height() * 20. * scale;
    let emitted: f64 = t
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| {
                    c.blocks
                        .iter()
                        .map(|b| pitch(b, scale) * b.lines.len().max(1) as f64)
                        .sum::<f64>()
                })
                .fold(row_height(row).unwrap_or_default() * scale, f64::max)
        })
        .sum();
    if emitted <= target + (target * 0.02).max(60.) {
        1.
    } else {
        (target / emitted).max(0.55)
    }
}
fn cell_model(
    cell: &TableCell,
    t: &TableBlock,
    scale: f64,
    width: f64,
    measure: &Measure,
) -> Result<V> {
    let mut paras = Vec::new();
    let mut rich = Vec::new();
    for (i, block) in cell.blocks.iter().enumerate() {
        let mut b = block.clone();
        fit(&mut b, width, t.separator_rule.is_some(), measure)?;
        let mut f = text::format(&b, scale);
        if let Some(gap) = b.spacing_before_pt.filter(|x| *x > 0.) {
            let space = tw(gap) - (pitch(&b, scale) - tw(b.bounds.height())).max(0.);
            if space > 0. {
                f["spaceBefore"] = json!(space)
            }
        }
        if t.confidence.is_none()
            && f.get("align").is_none()
            && let Some(align) = pdf_analyzer::analyze::cell_alignment(cell.bounds, &b.lines)
        {
            f["align"] = json!(align)
        }
        let mut rs = runs(&b, false);
        if t.form
            && i + 1 == cell.blocks.len()
            && let Some(last) = rs.last_mut()
        {
            let s = string(&last["text"]);
            if !s.is_empty() && !s.ends_with(is_js_space) {
                last["text"] = json!(format!("{s} "))
            }
        }
        paras.push(rs.iter().map(|r| string(&r["text"])).collect::<String>());
        f["runs"] = V::Array(rs);
        rich.push(f);
    }
    if paras.is_empty() {
        paras.push(String::new());
        rich.push(json!({"spaceAfter":0,"lineRule":"exact","lineRawTwips":20,"runs":[]}))
    }
    let mut v = json!({"paras":paras,"richParas":rich});
    if cell.grid_span > 1 {
        v["colSpan"] = json!(cell.grid_span)
    }
    for (key, val) in [
        ("vMerge", &cell.v_merge),
        ("fill", &cell.fill),
        ("vAlign", &cell.v_align),
    ] {
        if let Some(s) = val {
            v[key] = json!(s)
        }
    }
    if t.confidence.is_none()
        && let Some(edges) = &cell.soft_edges
    {
        let mut borders = json!({});
        for (k, yes) in [
            ("left", edges.left),
            ("right", edges.right),
            ("top", edges.top),
            ("bottom", edges.bottom),
        ] {
            if yes {
                borders[k] = json!({"style":"none"})
            }
        }
        v["borders"] = borders;
    }
    Ok(v)
}
pub(super) fn save(
    t: &TableBlock,
    scale: f64,
    indent: f64,
    shave: f64,
    float_height: Option<f64>,
    measure: &Measure,
) -> Result<V> {
    let scale = scale * squeeze(t, scale);
    let mut rows = Vec::new();
    let mut count = 0usize;
    for row in &t.rows {
        let mut start = 0usize;
        let mut cells = Vec::new();
        for c in row {
            count = count.saturating_add(c.grid_span.max(1));
            if count > 250_000 {
                return Err("PDF table exceeds cell limit".into());
            }
            let end = start + c.grid_span.max(1);
            let width = t
                .col_widths_pt
                .get(start..end.min(t.col_widths_pt.len()))
                .unwrap_or_default()
                .iter()
                .sum::<f64>();
            cells.push(cell_model(c, t, scale, width - 1.5, measure)?);
            start = end;
        }
        rows.push(cells);
    }
    let border = if t.confidence.is_none() { 10. } else { 0. };
    let shave = round(shave * 20. / t.rows.len().max(1) as f64);
    let heights: Vec<_> = heights(t)
        .into_iter()
        .map(|h| h.map(|n| (round(tw(n).max(1.) * scale) - border - shave).max(1.)))
        .collect();
    let widths: Vec<_> = t.col_widths_pt.iter().map(|&n| tw(n).max(1.)).collect();
    let mut v = json!({"cellMarTwips":{"left":15,"right":15},"rows":rows,"colWidthsTwips":widths,"rowHeightsTwips":heights});
    if let Some(h) = float_height {
        v["floatPos"] = json!({"xTwips":tw(t.bounds.x0),"yTwips":tw(h-t.bounds.y1)})
    }
    if indent >= 2. {
        v["indentTwips"] = json!(tw(indent))
    }
    if t.confidence.is_some() || t.border_color.is_some() {
        for key in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            v["borders"][key] = if t.confidence.is_none() {
                json!({"style":"single","szEighths":4,"color":t.border_color})
            } else if key == "insideV" && t.separator_rule.is_some() {
                json!({"style":t.separator_rule,"szEighths":4})
            } else {
                json!({"style":"none"})
            }
        }
    }
    let model = serde_json::from_value(v).map_err(|e| format!("PDF Word table: {e}"))?;
    docx_engine::generate::table::generate_table_model_xml(&model, None, None)
        .map(xml)
        .map_err(|e| e.to_string())
}
