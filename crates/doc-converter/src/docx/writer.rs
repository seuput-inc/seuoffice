//! Build rhwp payloads before the host resolves engine-specific font and list IDs.
use super::*;
use std::fmt::Write;

pub(super) fn prepare(plan: &mut V) -> Result<(), String> {
    let mut budget = MAX_OUTPUT;
    for k in ["body", "header", "footer"] {
        story(&mut plan[k], 0, &mut budget)?;
    }
    Ok(())
}

fn story(blocks: &mut V, depth: usize, budget: &mut usize) -> Result<(), String> {
    if depth > 9 {
        return Err(LIMIT.into());
    }
    let Some(blocks) = blocks.as_array_mut() else {
        return Ok(());
    };
    for b in blocks {
        if !b.is_object() {
            return Err("invalid_plan".into());
        }
        *budget = budget.checked_sub(512).ok_or(LIMIT)?;
        if b["kind"] == "table" {
            b["html"] = V::String(skeleton(b, budget)?);
            let repeat = b["repeatHeader"] == true;
            b["format"] = json!({
                "alignment": b["align"],
                "marginLeft": 0,
                "marginRight": 0,
                "indent": 0,
                "spacingBefore": 0,
                "spacingAfter": 0,
                "lineSpacingType": "Percent",
                "lineSpacing": 100,
                "pageBreakBefore": false,
                "tabStops": [],
                "headType": "None",
                "numberingId": 0,
                "paraLevel": 0,
            });
            if let Some(table) = b.as_object_mut() {
                table.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "kind" | "cells" | "repeatHeader" | "format" | "html"
                    )
                });
            }
            if let Some(cells) = b["cells"].as_array_mut() {
                for c in cells {
                    if !c.is_object() {
                        return Err("invalid_plan".into());
                    }
                    *budget = budget.checked_sub(256).ok_or(LIMIT)?;
                    let pad = &c["padding"];
                    let mut props = json!({
                        "verticalAlign": match s(&c["vAlign"]){"center" => 1,"bottom" => 2,_ => 0},
                        "paddingTop": pad["top"],
                        "paddingBottom": pad["bottom"],
                        "paddingLeft": pad["left"],
                        "paddingRight": pad["right"],
                        "applyInnerMargin": true,
                    });
                    if repeat && n(&c["row"]) == 0. {
                        props["isHeader"] = V::Bool(true)
                    }
                    if yes(&c["fill"]) {
                        props["fillType"] = json!("solid");
                        props["fillColor"] = c["fill"].clone();
                        props["patternType"] = json!(-1)
                    }
                    if let Some(cell) = c.as_object_mut() {
                        cell.retain(|key, _| matches!(key.as_str(), "row" | "col" | "body"));
                    }
                    c["properties"] = props;
                    story(&mut c["body"], depth + 1, budget)?;
                }
            }
        } else {
            b["format"] = para_format(&b["shape"]);
            if let Some(shape) = b["shape"].as_object_mut() {
                shape.retain(|key, _| key == "list");
            }
            if let Some(inlines) = b["inlines"].as_array_mut() {
                for i in inlines {
                    let chars = &i["chars"];
                    if chars.is_object() {
                        let ea = &chars["eastAsiaFace"];
                        let latin = &chars["latinFace"];
                        *budget = budget
                            .checked_sub(384 + s(ea).len() * 4 + s(latin).len() * 3)
                            .ok_or(LIMIT)?;
                        i["chars"] = json!({
                            "bold": chars["bold"],
                            "italic": chars["italic"],
                            "underline": chars["underline"],
                            "strikethrough": chars["strike"],
                            "textColor": chars["color"],
                            "shadeColor": chars["shade"].as_str().unwrap_or("#ffffff"),
                            "fontSize": chars["size"],
                            "superscript": chars["script"] == "superscript",
                            "subscript": chars["script"] == "subscript",
                            "faces": [ea,latin,ea,ea,latin,ea,latin],
                            "spacings": vec![n(&chars["spacing"]) as i64;7],
                            "ratios": vec![n(&chars["ratio"]) as i64;7],
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

fn para_format(shape: &V) -> V {
    let line = &shape["line"];
    let tabs = seq(&shape["tabStops"])
        .iter()
        .map(|tab| {
            json!({
                "position": tab["position"],
                "type": match s(&tab["align"]){"right" => 1,"center" => 2,"decimal" => 3,_ => 0},
                "fill": match s(&tab["leader"]){"solid" => 1,"dot" => 2,"dash" => 3,_ => 0},
            })
        })
        .collect::<Vec<_>>();
    json!({
        "alignment": shape["align"],
        "marginLeft": shape["marginLeft"],
        "marginRight": shape["marginRight"],
        "indent": shape["indent"],
        "spacingBefore": shape["before"],
        "spacingAfter": shape["after"],
        "lineSpacingType": match s(&line["kind"]){"fixed" => "Fixed","atLeast" => "Minimum",_ => "Percent"},
        "lineSpacing": or(&line["percent"], &line["value"]),
        "pageBreakBefore": shape["pageBreakBefore"],
        "keepWithNext": shape["keepWithNext"],
        "keepLines": shape["keepLines"],
        "widowOrphan": shape["widowOrphan"],
        "tabStops": tabs,
        "paraLevel": n(&shape["list"]["level"]) as usize,
    })
}

// Only generated span numbers and normalized border styles enter HTML.
// Cell contents and fills are applied separately through rhwp's cell API.
fn skeleton(table: &V, budget: &mut usize) -> Result<String, String> {
    let widths = seq(&table["colWidths"]);
    let mut cells = seq(&table["cells"]).iter().peekable();
    let mut html = String::from("<table style=\"border-collapse:collapse\">");
    for (r, h) in seq(&table["rowHeights"]).iter().enumerate() {
        *budget = budget.checked_sub(9).ok_or(LIMIT)?;
        html.push_str("<tr>");
        while let Some(c) = cells.next_if(|c| n(&c["row"]) as usize == r) {
            *budget = budget.checked_sub(384).ok_or(LIMIT)?;
            html.push_str("<td");
            for (key, attr) in [("colSpan", "colspan"), ("rowSpan", "rowspan")] {
                let count = n(&c[key]) as usize;
                if count > 1 {
                    let _ = write!(html, " {attr}=\"{count}\"");
                }
            }
            let start = n(&c["col"]) as usize;
            let count = n(&c["colSpan"]) as usize;
            if count > 16384 || start.saturating_add(count) > widths.len() {
                return Err(LIMIT.into());
            }
            let width: f64 = widths
                .iter()
                .skip(start)
                .take(count)
                .map(|w| n(w) / 100.)
                .sum();
            let _ = write!(html, " style=\"width:{width}pt");
            if yes(h) {
                let _ = write!(html, ";height:{}pt", n(h) / 100.);
            }
            for side in ["top", "right", "bottom", "left"] {
                let border = &c["borders"][side];
                let _ = write!(html, ";border-{side}:");
                let style = s(&border["style"]);
                let color = s(&border["color"]);
                if !matches!(style, "none" | "solid" | "double" | "dotted" | "dashed")
                    || !color.strip_prefix('#').is_some_and(|hex| {
                        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                {
                    return Err("invalid_plan".into());
                }
                if style == "none" {
                    html.push_str("none")
                } else {
                    let _ = write!(
                        html,
                        "{}pt {} {}",
                        n(&border["widthPt"]),
                        s(&border["style"]),
                        s(&border["color"])
                    );
                }
            }
            html.push_str("\"></td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    Ok(html)
}
