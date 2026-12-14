use super::*;
use docx_engine::{
    generate::paragraph::{GenerateContext, generate_paragraph_xml},
    model::MapEntries,
};
use jscompat::JsNum;
use std::fmt::Write;

const MAX_CELLS: usize = 262144;
fn grouped<'a>(n: &'a XElement, kind: &str, out: &mut Vec<&'a XElement>) {
    for child in elements(n) {
        if child.name == kind {
            out.push(child);
        } else if matches!(
            child.name.as_str(),
            "table:table-header-columns"
                | "table:table-columns"
                | "table:table-header-rows"
                | "table:table-rows"
        ) {
            grouped(child, kind, out);
        }
    }
}
fn count(n: &XElement, key: &str, max: usize) -> usize {
    attr(n, key)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, max)
}
fn cell_content(
    node: &XElement,
    ctx: &mut Context<'_, '_>,
    out: &mut String,
    indent: bool,
) -> Result<(), String> {
    for n in elements(node) {
        match n.name.as_str() {
            "text:list" => {
                for item in elements(n).filter(|i| i.name == "text:list-item") {
                    cell_content(item, ctx, out, true)?;
                }
            }
            "table:table" if !indent => ctx.drops.add("nested-tables"),
            "text:p" | "text:h" if !indent || n.name == "text:p" => {
                let mut block = paragraph(n, ctx, false)?;
                if indent {
                    block["format"]["indentLeft"] =
                        json!(block["format"]["indentLeft"].as_f64().unwrap_or_default() + 720.);
                }
                let typed = serde_json::from_value(block).map_err(|e| e.to_string())?;
                let mut gen_ctx = GenerateContext {
                    heading_style_ids: &MapEntries(
                        (1..=6)
                            .map(|i| (JsNum(i as f64), format!("Heading{i}")))
                            .collect(),
                    ),
                    list_paragraph_style_id: None,
                    allocate_hyperlink_rel: &mut |_| String::new(),
                    allocate_bookmark_id: None,
                    allocate_revision_id: None,
                    part: None,
                };
                out.push_str(&generate_paragraph_xml(&typed, &mut gen_ctx)?);
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn render(
    node: &XElement,
    defs: &Definitions<'_>,
    ctx: &mut Context<'_, '_>,
) -> Result<String, String> {
    let mut cols = vec![];
    let mut rows = vec![];
    grouped(node, "table:table-column", &mut cols);
    grouped(node, "table:table-row", &mut rows);
    let mut widths = vec![];
    for col in cols {
        let width = attr(col, "table:style-name")
            .and_then(|s| defs.columns.get(s))
            .copied();
        widths.extend(std::iter::repeat_n(
            width,
            count(col, "table:number-columns-repeated", 1024),
        ));
        if widths.len() > MAX_CELLS {
            return Err("limits_exceeded".into());
        }
    }
    if widths.is_empty() {
        widths.push(None);
    }
    let size = widths.len();
    if rows.len() > MAX_CELLS / size {
        return Err("limits_exceeded".into());
    }
    ctx.charge(size * rows.len() * 128)?;
    let unknown = widths.iter().filter(|v| v.is_none()).count().max(1);
    let share =
        math_round((5943600. - widths.iter().flatten().sum::<f64>()) / unknown as f64).max(100000.);
    let widths = widths
        .into_iter()
        .map(|w| tw(w.unwrap_or(share)).max(1))
        .collect::<Vec<_>>();
    let mut out = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="{}" w:type="dxa"/><w:tblBorders>"#,
        widths.iter().sum::<i64>()
    );
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(
            out,
            r#"<w:{edge} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#
        );
    }
    out.push_str(r#"</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>"#);
    for w in &widths {
        let _ = write!(out, r#"<w:gridCol w:w="{w}"/>"#);
    }
    out.push_str("</w:tblGrid>");
    let mut active = vec![(0, 1); size];
    for (r, row) in rows.iter().enumerate() {
        out.push_str("<w:tr>");
        let mut col = 0;
        let mut cells = elements(row)
            .filter(|c| {
                matches!(
                    c.name.as_str(),
                    "table:table-cell" | "table:covered-table-cell"
                )
            })
            .flat_map(|n| std::iter::repeat_n(n, count(n, "table:number-columns-repeated", 64)));
        while col < size {
            let (end, span) = active[col];
            let continued = end > r;
            let cell = if continued {
                None
            } else {
                cells.next().filter(|c| c.name == "table:table-cell")
            };
            let span = if continued {
                span
            } else {
                cell.map_or(1, |c| count(c, "table:number-columns-spanned", size - col))
            };
            let height = cell.map_or(1, |c| count(c, "table:number-rows-spanned", rows.len() - r));
            let w = if continued {
                widths[col]
            } else {
                widths[col..col + span].iter().sum()
            };
            let _ = write!(out, r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>"#);
            if span > 1 {
                let _ = write!(out, r#"<w:gridSpan w:val="{span}"/>"#);
            }
            if continued {
                out.push_str("<w:vMerge/>");
            } else if height > 1 {
                active[col] = (r + height, span);
                out.push_str(r#"<w:vMerge w:val="restart"/>"#);
            }
            if let Some(fill) = cell
                .and_then(|n| attr(n, "table:style-name"))
                .and_then(|s| defs.fills.get(s))
            {
                let _ = write!(
                    out,
                    r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#
                );
            }
            out.push_str("</w:tcPr>");
            let start = out.len();
            if let Some(n) = cell {
                cell_content(n, ctx, &mut out, false)?;
            }
            if out.len() == start {
                out.push_str("<w:p/>");
            }
            if !ctx.images.is_empty() {
                ctx.drops.add("images");
                ctx.images.clear();
            }
            out.push_str("</w:tc>");
            col += span;
            if out.len() > 64 << 20 {
                return Err("limits_exceeded".into());
            }
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
    Ok(out)
}
