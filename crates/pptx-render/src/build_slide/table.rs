//! Measure content first, then lay out merged and right-to-left cells.
use super::*;
use pptx_engine::table_grid::{GridCell, table_row_grid_cols};

fn cumulative(steps: &[f64]) -> Vec<f64> {
    let mut out = vec![0.];
    let mut end = 0.;
    for step in steps {
        end += step;
        out.push(end)
    }
    out
}
fn span(edges: &[f64], start: usize, count: usize) -> (f64, f64) {
    let x = edges.get(start).copied().unwrap_or_default();
    let end = start
        .saturating_add(count)
        .min(edges.len().saturating_sub(1));
    (x, edges.get(end).copied().unwrap_or(x) - x)
}
struct Cell<'a> {
    value: &'a Value,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
    x: f64,
    w: f64,
    has_text: bool,
}

impl Slide<'_> {
    pub(super) fn table(&self, el: &Value, mut b: Value) -> ResultNode {
        let sizes = |dim: &str, key: &str, values: &str| {
            let extent = px(n(&el["transform"]["offset"][dim]), self.scale);
            let scale = if extent > 0. { n(&b[key]) / extent } else { 1. };
            array(&el[values])
                .iter()
                .map(|v| px(n(v), self.scale) * scale)
                .collect::<Vec<_>>()
        };
        let xs = cumulative(&sizes("cx", "w", "colWidths"));
        let mut heights = sizes("cy", "h", "rowHeights");
        let mut cells = vec![];
        for (row, r) in array(&el["rows"]).iter().enumerate() {
            let items = array(r);
            if items.len() > 4096 || cells.len().saturating_add(items.len()) > 65536 {
                return Err("table exceeds cell limit".into());
            }
            let grid: Vec<_> = items
                .iter()
                .map(|v| GridCell {
                    grid_span: v["gridSpan"].as_f64(),
                    merged: v["merged"].as_bool(),
                })
                .collect();
            for (col, (v, start)) in items.iter().zip(table_row_grid_cols(&grid)).enumerate() {
                if v["merged"] == true {
                    continue;
                }
                let [rows, cols] =
                    ["rowSpan", "gridSpan"].map(|k| v[k].as_f64().unwrap_or(1.) as usize);
                let (x, w) = span(&xs, start as usize, cols);
                cells.push(Cell {
                    value: v,
                    row,
                    col,
                    rows,
                    cols,
                    x,
                    w,
                    has_text: !array(&v["text"]["paragraphs"]).is_empty(),
                });
            }
        }
        for merged in [false, true] {
            for c in cells
                .iter()
                .filter(|c| c.has_text && (c.rows > 1) == merged)
            {
                let end = c.row.saturating_add(c.rows).min(heights.len());
                let Some(slice) = heights.get_mut(c.row..end).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let h = slice.iter().sum();
                let t = self.layout(&c.value["text"], c.w, h, true, false)?;
                let needed = t["inkBottom"].as_f64().unwrap_or(n(&t["contentHeight"]))
                    + n(&t["insets"]["t"])
                    + n(&t["insets"]["b"]);
                if needed > h {
                    let extra = (needed - h) / slice.len() as f64;
                    for row in slice {
                        *row = if merged { *row + extra } else { needed }
                    }
                }
            }
        }
        let ys = cumulative(&heights);
        let total_w = xs.last().copied().unwrap_or_default();
        let total_h = ys.last().copied().unwrap_or_default();
        if (total_w - n(&b["w"])).abs() > 0.5 {
            b["w"] = json!(total_w)
        }
        if total_h > n(&b["h"]) + 0.5 {
            b["h"] = json!(total_h)
        }
        let rtl = el["rtl"] == true;
        let mut output = Vec::with_capacity(cells.len());
        for c in cells {
            let v = c.value;
            let (y, h) = span(&ys, c.row, c.rows);
            let x = if rtl { total_w - c.x - c.w } else { c.x };
            let frame = json!({"x":-x,"y":-y,"w":total_w,"h":total_h});
            let fill = self.fill(&v["fill"], &frame)?;
            let mut cell = json!({"x":x,"y":y,"w":c.w,"h":h,"row":c.row,"col":c.col,"fill":fill});
            if c.cols > 1 {
                cell["gridSpan"] = json!(c.cols)
            }
            if c.rows > 1 {
                cell["rowSpan"] = json!(c.rows)
            }
            let bevel = &v["bevel"];
            if fill["kind"] == "solid" && bevel.is_object() {
                let bw = px(n(&bevel["widthEmu"]), self.scale)
                    .min(c.w / 2.)
                    .min(h / 2.);
                if bw >= 0.5 {
                    cell["bevel"] = call(
                        "buildCellBevel",
                        &[
                            fill["color"].clone(),
                            json!(bw),
                            bevel["preset"].clone(),
                            bevel["lightDir"].clone(),
                        ],
                        self.host,
                    )?;
                    cell["fill"]["color"] = call(
                        "bevelFaceColor",
                        std::slice::from_ref(&fill["color"]),
                        self.host,
                    )?;
                }
            }
            let mut borders = json!({});
            for edge in ["l", "r", "t", "b"] {
                let border = &v["borders"][edge];
                if border.is_null() {
                    continue;
                }
                let dest = match (rtl, edge) {
                    (true, "l") => "r",
                    (true, "r") => "l",
                    _ => edge,
                };
                set(
                    &mut borders,
                    dest,
                    call(
                        "resolveStroke",
                        &[border.clone(), self.vp.clone()],
                        self.host,
                    )?,
                );
            }
            if borders.as_object().is_some_and(|o| !o.is_empty()) {
                cell["borders"] = borders
            }
            if c.has_text {
                cell["text"] = self.layout(&v["text"], c.w, h, true, false)?
            }
            let mut remaining = self.remaining.get();
            crate::wire::charge(&cell, &mut remaining, 0)?;
            self.remaining.set(remaining);
            output.push(cell);
        }
        let mut node = base(el, &b, "table");
        node["gridX"] = json!(xs);
        node["gridY"] = json!(ys);
        node["cells"] = Value::Array(output);
        if el["bgFill"].is_object() {
            node["bgFill"] = self.fill(&el["bgFill"], &Value::Null)?
        }
        copy(&mut node, el, &["rtl", "styleFlags"]);
        Ok(node)
    }
}
