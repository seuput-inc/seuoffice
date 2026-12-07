use super::package::PackageEditor;
use super::state::PlannerState;
use super::xml::{
    JsonExt, escape, escape_quot, escape_text, find_cap, find_last_end, find_span, insert_at,
    max_u64_cap, regex, regex_flags, remove_matches, splice,
};
use serde_json::Value;
use std::collections::HashSet;

fn rgb_hex(color: &str) -> String {
    color.strip_prefix('#').unwrap_or(color).to_uppercase()
}
fn val_el(tag: &str, val: &str) -> String {
    format!("<c:{tag} val=\"{val}\"/>")
}
fn val_pat(tag: &str) -> String {
    format!(r#"<c:{tag} val="[^"]*"/>"#)
}
fn replace_or_insert(
    xml: &str,
    pat: &str,
    element: &str,
    fallback: impl FnOnce() -> Result<usize, String>,
) -> Result<String, String> {
    if let Some((a, b)) = find_span(xml, pat)? {
        Ok(splice(xml, a, b, element))
    } else {
        Ok(insert_at(xml, fallback()?, element))
    }
}
fn patch_span(
    xml: &str,
    pat: &str,
    err: &str,
    f: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    let (a, b) = find_span(xml, pat)?.ok_or_else(|| err.to_owned())?;
    Ok(splice(xml, a, b, &f(&xml[a..b])?))
}
fn label_pos(v: &str) -> &str {
    match v {
        "center" => "ctr",
        "inside-end" => "inEnd",
        "outside-end" => "outEnd",
        _ => v,
    }
}
fn legend_pos(v: &str) -> Option<&'static str> {
    match v {
        "right" => Some("r"),
        "bottom" => Some("b"),
        "top" => Some("t"),
        "left" => Some("l"),
        _ => None,
    }
}
fn labels_block(prefix: &str, mode: &str) -> String {
    format!(
        "<c:dLbls>{prefix}<c:showLegendKey val=\"0\"/><c:showVal val=\"{}\"/><c:showCatName val=\"{}\"/><c:showSerName val=\"0\"/><c:showPercent val=\"{}\"/><c:showBubbleSize val=\"0\"/></c:dLbls>",
        u8::from(mode == "value"),
        u8::from(mode == "category-percent"),
        u8::from(mode == "percent" || mode == "category-percent")
    )
}
fn secondary_axes_xml(cid: &str, vid: &str) -> String {
    format!(
        "<c:valAx><c:axId val=\"{vid}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"r\"/><c:crossAx val=\"{cid}\"/><c:crosses val=\"max\"/></c:valAx><c:catAx><c:axId val=\"{cid}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"1\"/><c:axPos val=\"b\"/><c:crossAx val=\"{vid}\"/></c:catAx>"
    )
}
fn title_xml(text: &str) -> String {
    format!(
        "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>"
    )
}

fn set_title(xml: &str, title: &str) -> Result<String, String> {
    let text = escape_text(title);
    let xml = xml.replacen(
        "<c:autoTitleDeleted val=\"1\"/>",
        "<c:autoTitleDeleted val=\"0\"/>",
        1,
    );
    let end = find_span(&xml, r"<c:plotArea[\s>]")?.map_or(xml.len(), |m| m.0);
    if let Some((a, b)) = find_span(&xml[..end], r"<c:title>[\s\S]*?</c:title>")? {
        let found = &xml[a..b];
        let runs = regex(r"<a:t>[\s\S]*?</a:t>|<a:t/>")?;
        let (mut next, mut last, mut count) = (String::new(), 0, 0);
        for run in runs.try_find_iter(found) {
            let run = run.map_err(|e| e.to_string())?;
            next.push_str(&found[last..run.start()]);
            next.push_str("<a:t>");
            if count == 0 {
                next.push_str(&text);
            }
            next.push_str("</a:t>");
            count += 1;
            last = run.end();
        }
        if count == 0 {
            next = title_xml(&text);
        } else {
            next.push_str(&found[last..]);
        }
        return Ok(splice(&xml, a, b, &next));
    }
    let at = xml
        .find("<c:chart>")
        .ok_or("Chart part has no c:chart element.")?
        + "<c:chart>".len();
    let auto = if xml.contains("<c:autoTitleDeleted ") {
        ""
    } else {
        "<c:autoTitleDeleted val=\"0\"/>"
    };
    Ok(insert_at(&xml, at, &format!("{}{auto}", title_xml(&text))))
}

fn set_gridlines(xml: &str, on: bool) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:valAx>[\s\S]*?</c:valAx>",
        "Chart has no value axis.",
        |axis| {
            let grid = find_span(
                axis,
                r"<c:majorGridlines/>|<c:majorGridlines>[\s\S]*?</c:majorGridlines>",
            )?;
            Ok(match (on, grid) {
                (false, Some((a, b))) => splice(axis, a, b, ""),
                (false, None) | (true, Some(_)) => axis.to_owned(),
                (true, None) => {
                    let anchor = find_span(axis, &val_pat("axPos"))?
                        .or(find_span(axis, &val_pat("delete"))?)
                        .ok_or("Chart axis is missing its position element.")?;
                    insert_at(axis, anchor.1, "<c:majorGridlines/>")
                }
            })
        },
    )
}

fn set_gap_width(xml: &str, pct: &str) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:barChart>[\s\S]*?</c:barChart>",
        "Only bar charts have a gap width.",
        |plot| {
            replace_or_insert(plot, &val_pat("gapWidth"), &val_el("gapWidth", pct), || {
                find_last_end(plot, r"</c:ser>|</c:dLbls>")?
                    .ok_or_else(|| "This chart has no series.".into())
            })
        },
    )
}

fn set_hole_size(xml: &str, pct: &str) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:doughnutChart>[\s\S]*?</c:doughnutChart>",
        "Only doughnut charts have a hole size.",
        |plot| {
            replace_or_insert(plot, &val_pat("holeSize"), &val_el("holeSize", pct), || {
                Ok(find_span(plot, r"<c:extLst[\s/>]")?
                    .map_or(plot.len() - "</c:doughnutChart>".len(), |m| m.0))
            })
        },
    )
}

fn set_grouping(xml: &str, grouping: &str) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:(barChart|lineChart|areaChart)>[\s\S]*?</c:\1>",
        "Only bar, line, and area charts support stacking.",
        |plot| {
            let kind = if plot.starts_with("<c:barChart>") {
                "barChart"
            } else if plot.starts_with("<c:lineChart>") {
                "lineChart"
            } else {
                "areaChart"
            };
            let value = if grouping == "clustered" && kind != "barChart" {
                "standard"
            } else {
                grouping
            };
            let (open, close) = (format!("<c:{kind}>"), format!("</c:{kind}>"));
            let inner = &plot[open.len()..plot.len() - close.len()];
            let mut inner = replace_or_insert(
                inner,
                &val_pat("grouping"),
                &val_el("grouping", value),
                || Ok(find_span(inner, &val_pat("barDir"))?.map_or(0, |m| m.1)),
            )?;
            if kind == "barChart" {
                let overlap = if grouping == "clustered" {
                    "-27"
                } else {
                    "100"
                };
                inner = replace_or_insert(
                    &inner,
                    &val_pat("overlap"),
                    &val_el("overlap", overlap),
                    || {
                        find_span(&inner, r#"<c:axId val="[0-9]+"/>"#)?
                            .map(|m| m.0)
                            .ok_or_else(|| "Chart has no axes for a stacking edit.".into())
                    },
                )?;
            }
            Ok(format!("{open}{inner}{close}"))
        },
    )
}

fn set_value_axis(xml: &str, bounds: &Value) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:valAx>[\s\S]*?</c:valAx>",
        "Chart has no value axis.",
        |axis| {
            patch_span(
                axis,
                r"<c:scaling>[\s\S]*?</c:scaling>",
                "Chart value axis has no scaling element.",
                |block| {
                    let mut scaling =
                        block["<c:scaling>".len()..block.len() - "</c:scaling>".len()].to_owned();
                    for name in ["max", "min"] {
                        let Some(value) = bounds.get(name) else {
                            continue;
                        };
                        let pat = val_pat(name);
                        if value.is_null() {
                            if let Some((a, b)) = find_span(&scaling, &pat)? {
                                scaling = splice(&scaling, a, b, "");
                            }
                            continue;
                        }
                        let n = value.as_number().ok_or("Invalid chart axis bound.")?;
                        let after = if name == "max" {
                            r#"<c:logBase val="[^"]*"/>|<c:orientation val="[^"]*"/>"#
                        } else {
                            r#"<c:logBase val="[^"]*"/>|<c:orientation val="[^"]*"/>|<c:max val="[^"]*"/>"#
                        };
                        scaling = replace_or_insert(
                            &scaling,
                            &pat,
                            &val_el(name, &n.to_string()),
                            || Ok(find_last_end(&scaling, after)?.unwrap_or(0)),
                        )?;
                    }
                    Ok(format!("<c:scaling>{scaling}</c:scaling>"))
                },
            )
        },
    )
}

fn set_legend(xml: &str, legend: &str) -> Result<String, String> {
    let xml = match find_span(xml, r"<c:legend>[\s\S]*?</c:legend>")? {
        Some((a, b)) => splice(xml, a, b, ""),
        None => xml.to_owned(),
    };
    if legend == "none" {
        return Ok(xml);
    }
    let pos = legend_pos(legend).ok_or("Invalid chart legend position.")?;
    let at = xml
        .find("</c:plotArea>")
        .ok_or("Chart part has no plot area.")?
        + "</c:plotArea>".len();
    Ok(insert_at(
        &xml,
        at,
        &format!("<c:legend><c:legendPos val=\"{pos}\"/><c:overlay val=\"0\"/></c:legend>"),
    ))
}

fn set_axis_title(xml: &str, axis: &str, title: Option<&str>) -> Result<String, String> {
    let mut found = find_span(xml, &format!(r"<c:{axis}>[\s\S]*?</c:{axis}>"))?;
    if found.is_none() && axis == "catAx" {
        found = find_span(xml, r"<c:dateAx>[\s\S]*?</c:dateAx>")?;
    }
    let (start, end) = found.ok_or_else(|| {
        format!(
            "Chart has no {} axis.",
            if axis == "catAx" { "category" } else { "value" }
        )
    })?;
    let axis_xml = &xml[start..end];
    let stripped = match find_span(axis_xml, r"<c:title>[\s\S]*?</c:title>")? {
        Some((a, b)) => splice(axis_xml, a, b, ""),
        None => axis_xml.to_owned(),
    };
    let Some(title) = title else {
        return Ok(splice(xml, start, end, &stripped));
    };
    let at = find_last_end(
        &stripped,
        r#"<c:minorGridlines/>|<c:minorGridlines>[\s\S]*?</c:minorGridlines>|<c:majorGridlines/>|<c:majorGridlines>[\s\S]*?</c:majorGridlines>|<c:axPos val="[^"]*"/>"#,
    )?
    .ok_or("Chart axis is missing its position element.")?;
    Ok(splice(
        xml,
        start,
        end,
        &insert_at(&stripped, at, &title_xml(&escape_text(title))),
    ))
}

fn plot_span(xml: &str) -> Result<(usize, usize), String> {
    find_span(
        xml,
        r"<c:(barChart|lineChart|areaChart|pieChart|doughnutChart)>[\s\S]*?</c:\1>",
    )?
    .ok_or_else(|| "This chart type does not support data labels.".into())
}

fn set_labels(xml: &str, mode: &str) -> Result<String, String> {
    let (a, b) = plot_span(xml)?;
    let plot = &xml[a..b];
    let mut plot = match find_span(plot, r"</c:ser><c:dLbls>[\s\S]*?</c:dLbls>")? {
        Some((s, e)) => splice(plot, s, e, "</c:ser>"),
        None => plot.to_owned(),
    };
    if mode != "none" {
        let at = plot
            .rfind("</c:ser>")
            .ok_or("This chart has no series to label.")?
            + "</c:ser>".len();
        plot = insert_at(&plot, at, &labels_block("", mode));
    }
    Ok(splice(xml, a, b, &plot))
}

fn set_label_detail(
    xml: &str,
    position: Option<&str>,
    format: Option<&str>,
) -> Result<String, String> {
    let (a, b) = plot_span(xml)?;
    let plot = &xml[a..b];
    let num = format.map(|v| {
        format!(
            "<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
            escape_quot(v)
        )
    });
    let pos = position.map(|v| val_el("dLblPos", label_pos(v)));
    let next = if let Some((start, end)) = find_span(plot, r"</c:ser><c:dLbls>[\s\S]*?</c:dLbls>")?
    {
        let mut labels =
            plot[start + "</c:ser><c:dLbls>".len()..end - "</c:dLbls>".len()].to_owned();
        if let Some(num) = &num {
            labels = replace_or_insert(&labels, r"<c:numFmt [^>]*/>", num, || Ok(0))?;
        }
        if let Some(pos) = &pos {
            labels = replace_or_insert(&labels, &val_pat("dLblPos"), pos, || {
                Ok(find_span(&labels, r"<c:show|<c:separator[>/]")?.map_or(labels.len(), |m| m.0))
            })?;
        }
        splice(
            plot,
            start,
            end,
            &format!("</c:ser><c:dLbls>{labels}</c:dLbls>"),
        )
    } else {
        let at = plot
            .rfind("</c:ser>")
            .ok_or("This chart has no series to label.")?
            + "</c:ser>".len();
        let prefix = format!("{}{}", num.unwrap_or_default(), pos.unwrap_or_default());
        insert_at(plot, at, &labels_block(&prefix, "value"))
    };
    Ok(splice(xml, a, b, &next))
}

fn series_span(xml: &str, index: usize) -> Result<(usize, usize), String> {
    let found = regex_flags(r"<c:ser>[\s\S]*?</c:ser>", "g")?
        .try_find_iter(xml)
        .nth(index)
        .transpose()
        .map_err(|e| e.to_string())?;
    found
        .map(|m| (m.start(), m.end()))
        .ok_or_else(|| format!("Chart has no series with index {index}."))
}

fn set_series_color(xml: &str, index: usize, color: &str) -> Result<String, String> {
    let (a, b) = series_span(xml, index)?;
    let series = &xml[a..b];
    let rgb = rgb_hex(color);
    let fill = format!(
        "<c:spPr><a:solidFill><a:srgbClr val=\"{rgb}\"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val=\"{rgb}\"/></a:solidFill></a:ln></c:spPr>"
    );
    let end = series.find("<c:dPt>").unwrap_or(series.len());
    let next = if let Some((x, y)) = find_span(&series[..end], r"<c:spPr>[\s\S]*?</c:spPr>")? {
        splice(series, x, y, &fill)
    } else {
        let anchor = find_span(series, r"<c:tx>[\s\S]*?</c:tx>")?
            .or(find_span(series, r#"<c:order val="[0-9]+"/>"#)?)
            .ok_or("Chart series is missing idx/order structure.")?;
        insert_at(series, anchor.1, &fill)
    };
    Ok(splice(xml, a, b, &next))
}

fn patch_pie_series(
    xml: &str,
    err: &str,
    f: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    patch_span(
        xml,
        r"<c:(pieChart|doughnutChart)>[\s\S]*?</c:\1>",
        err,
        |plot| {
            patch_span(
                plot,
                r"<c:ser>[\s\S]*?</c:ser>",
                "This chart has no series.",
                f,
            )
        },
    )
}

fn set_series_explosion(xml: &str, pct: &str) -> Result<String, String> {
    patch_pie_series(
        xml,
        "Only pie and doughnut charts support explosion.",
        |series| {
            let element = val_el("explosion", pct);
            let dp = find_span(series, r"<c:dPt[>/]")?.map(|x| x.0);
            if let Some((x, y)) =
                find_span(&series[..dp.unwrap_or(series.len())], &val_pat("explosion"))?
            {
                return Ok(splice(series, x, y, &element));
            }
            let at = match dp {
                Some(at) => at,
                None => find_span(series, r"<c:dLbls[>/]|<c:cat[>/]|<c:val[>/]")?
                    .map_or(series.len() - "</c:ser>".len(), |m| m.0),
            };
            Ok(insert_at(series, at, &element))
        },
    )
}

fn point_spans(series: &str) -> Result<Vec<(usize, usize, Option<usize>)>, String> {
    let re = regex_flags(r"<c:dPt>[\s\S]*?</c:dPt>", "g")?;
    let mut out = Vec::new();
    for point in re.try_find_iter(series) {
        let point = point.map_err(|e| e.to_string())?;
        let index =
            find_cap(point.as_str(), r#"<c:idx val="([0-9]+)"/>"#, 1)?.and_then(|s| s.parse().ok());
        out.push((point.start(), point.end(), index));
    }
    Ok(out)
}

fn point_insertion(
    series: &str,
    points: &[(usize, usize, Option<usize>)],
    index: usize,
) -> Result<usize, String> {
    let mut at = None;
    for &(start, end, i) in points {
        if i.is_some_and(|i| i > index) {
            return Ok(start);
        }
        at = Some(end);
    }
    if let Some(at) = at {
        return Ok(at);
    }
    Ok(
        find_span(series, r"<c:dLbls[>/]|<c:cat[>/]|<c:val[>/]|<c:xVal[>/]")?
            .ok_or("Chart series has no data element to anchor a point.")?
            .0,
    )
}

fn upsert_point(
    series: &str,
    index: usize,
    on_existing: impl FnOnce(&str) -> Result<String, String>,
    new_inner: &str,
) -> Result<String, String> {
    let points = point_spans(series)?;
    if let Some(&(a, b, _)) = points.iter().find(|(_, _, i)| *i == Some(index)) {
        return Ok(splice(series, a, b, &on_existing(&series[a..b])?));
    }
    let at = point_insertion(series, &points, index)?;
    Ok(insert_at(
        series,
        at,
        &format!("<c:dPt><c:idx val=\"{index}\"/><c:bubble3D val=\"0\"/>{new_inner}</c:dPt>"),
    ))
}

fn set_point_color(series: &str, index: usize, color: &str) -> Result<String, String> {
    let fill = format!(
        "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
        rgb_hex(color)
    );
    upsert_point(
        series,
        index,
        |point| {
            if let Some((x, y)) = find_span(point, r"<c:spPr>[\s\S]*?</c:spPr>")? {
                let inner = &point[x + "<c:spPr>".len()..y - "</c:spPr>".len()];
                let line = find_span(inner, r"<a:ln[\s>]")?.map_or(inner.len(), |m| m.0);
                let head = &inner[..line];
                let pat = r"<a:noFill/>|<a:solidFill>[\s\S]*?</a:solidFill>|<a:gradFill[\s\S]*?</a:gradFill>|<a:pattFill[\s\S]*?</a:pattFill>|<a:blipFill[\s\S]*?</a:blipFill>|<a:grpFill/>";
                let head = replace_or_insert(head, pat, &fill, || Ok(head.len()))?;
                Ok(splice(
                    point,
                    x,
                    y,
                    &format!("<c:spPr>{head}{}</c:spPr>", &inner[line..]),
                ))
            } else {
                let at = find_span(point, r"<c:pictureOptions[\s/>]|<c:extLst[\s/>]")?
                    .map_or(point.len() - "</c:dPt>".len(), |m| m.0);
                Ok(insert_at(point, at, &format!("<c:spPr>{fill}</c:spPr>")))
            }
        },
        &format!("<c:spPr>{fill}</c:spPr>"),
    )
}

fn set_point_explosion(series: &str, index: usize, pct: &str) -> Result<String, String> {
    let element = val_el("explosion", pct);
    upsert_point(
        series,
        index,
        |point| {
            replace_or_insert(point, &val_pat("explosion"), &element, || {
                Ok(find_span(
                    point,
                    r"<c:spPr[\s/>]|<c:pictureOptions[\s/>]|<c:extLst[\s/>]",
                )?
                .map_or(point.len() - "</c:dPt>".len(), |m| m.0))
            })
        },
        &element,
    )
}

fn sorted_entries(value: &Value) -> Result<Vec<(usize, &Value)>, String> {
    let mut entries = value
        .as_object()
        .ok_or("Invalid chart point map.")?
        .iter()
        .map(|(k, v)| {
            k.parse::<usize>()
                .map(|i| (i, v))
                .map_err(|_| "Invalid chart point index.".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|(i, _)| *i);
    Ok(entries)
}

fn set_point_colors(xml: &str, series_index: usize, points: &Value) -> Result<String, String> {
    let (a, b) = series_span(xml, series_index)?;
    let mut series = xml[a..b].to_owned();
    for (index, color) in sorted_entries(points)? {
        series = set_point_color(
            &series,
            index,
            color.as_str().ok_or("Invalid chart point color.")?,
        )?;
    }
    Ok(splice(xml, a, b, &series))
}

fn set_point_explosions(xml: &str, points: &Value) -> Result<String, String> {
    patch_pie_series(
        xml,
        "Only pie and doughnut charts support per-slice explosion.",
        |ser| {
            let mut series = ser.to_owned();
            for (index, pct) in sorted_entries(points)? {
                let n = pct.as_number().ok_or("Invalid chart point explosion.")?;
                series = set_point_explosion(&series, index, &n.to_string())?;
            }
            Ok(series)
        },
    )
}

fn inner_xml(xml: &str, tag: &str) -> Option<String> {
    let (open, close) = (format!("<c:{tag}>"), format!("</c:{tag}>"));
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].to_owned())
}

fn points(values: &[String]) -> String {
    let mut result = format!("<c:ptCount val=\"{}\"/>", values.len());
    for (index, value) in values.iter().enumerate() {
        result.push_str(&format!("<c:pt idx=\"{index}\"><c:v>{value}</c:v></c:pt>"));
    }
    result
}

fn numeric_data(reference: Option<&str>, values: &[String]) -> String {
    let entries = points(values);
    match reference {
        Some(r) => format!(
            "<c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>General</c:formatCode>{entries}</c:numCache></c:numRef>",
            escape_text(r)
        ),
        None => format!("<c:numLit>{entries}</c:numLit>"),
    }
}

fn string_values(value: &Value) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or("Invalid chart categories.")?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Invalid chart category.".into())
        })
        .collect()
}

fn number_values(value: &Value) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or("Invalid chart values.")?
        .iter()
        .map(|v| {
            v.as_number()
                .map(ToString::to_string)
                .ok_or_else(|| "Invalid chart value.".into())
        })
        .collect()
}

fn build_series(entry: &Value, index: usize, scatter: bool) -> Result<String, String> {
    let name = escape_text(entry.req_str("name", "Invalid chart series name.")?);
    let values = number_values(entry.get("values").ok_or("Invalid chart series values.")?)?;
    let categories = entry
        .get("categories")
        .map(string_values)
        .transpose()?
        .unwrap_or_default();
    let categories = &categories[..categories.len().min(values.len())];
    let sp = entry
        .str_f("color")
        .map(|s| {
            let fill = format!(
                "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
                rgb_hex(s)
            );
            if scatter {
                format!("<c:spPr><a:ln>{fill}</a:ln></c:spPr>")
            } else {
                format!("<c:spPr>{fill}</c:spPr>")
            }
        })
        .unwrap_or_default();
    let val_ref = entry.str_f("valuesRef");
    let data = if scatter {
        let numbers: Vec<_> = categories.iter().map(|s| jscompat::to_number(s)).collect();
        let numeric = categories.len() == values.len()
            && !categories.is_empty()
            && numbers.iter().all(|n| n.is_finite());
        let x: Vec<String> = if numeric {
            numbers
                .iter()
                .map(|v| jscompat::number_to_string(*v))
                .collect()
        } else {
            (0..values.len()).map(|n| n.to_string()).collect()
        };
        let cat_ref = numeric.then(|| entry.str_f("categoriesRef")).flatten();
        format!(
            "<c:xVal>{}</c:xVal><c:yVal>{}</c:yVal><c:smooth val=\"0\"/>",
            numeric_data(cat_ref, &x),
            numeric_data(val_ref, &values)
        )
    } else {
        let cat = if categories.is_empty() {
            String::new()
        } else {
            let cats: Vec<_> = categories.iter().map(|v| escape_text(v)).collect();
            let p = points(&cats);
            match entry.str_f("categoriesRef") {
                Some(r) => format!(
                    "<c:cat><c:strRef><c:f>{}</c:f><c:strCache>{p}</c:strCache></c:strRef></c:cat>",
                    escape_text(r)
                ),
                None => format!("<c:cat><c:strLit>{p}</c:strLit></c:cat>"),
            }
        };
        format!("{cat}<c:val>{}</c:val>", numeric_data(val_ref, &values))
    };
    Ok(format!(
        "<c:ser><c:idx val=\"{index}\"/><c:order val=\"{index}\"/><c:tx><c:v>{name}</c:v></c:tx>{sp}{data}</c:ser>"
    ))
}

fn data_ref(entry: &Value, field: &str, existing: &str) -> Option<String> {
    entry
        .str_f(field)
        .map(escape_text)
        .or_else(|| inner_xml(existing, "f"))
}

fn data_block(
    tag: &str,
    numeric: bool,
    reference: Option<&str>,
    format: &str,
    values: &[String],
) -> String {
    let prefix = if numeric {
        format!("<c:formatCode>{format}</c:formatCode>")
    } else {
        String::new()
    };
    let (pts, kind) = (points(values), if numeric { "num" } else { "str" });
    match reference {
        Some(r) => format!(
            "<c:{tag}><c:{kind}Ref><c:f>{r}</c:f><c:{kind}Cache>{prefix}{pts}</c:{kind}Cache></c:{kind}Ref></c:{tag}>"
        ),
        None => format!("<c:{tag}><c:{kind}Lit>{prefix}{pts}</c:{kind}Lit></c:{tag}>"),
    }
}

fn set_series_data(xml: &str, entry: &Value) -> Result<String, String> {
    let index = entry.req_u64("index", "Invalid chart series index.")? as usize;
    let (a, b) = series_span(xml, index)?;
    let mut series = xml[a..b].to_owned();
    let scatter = find_span(xml, r"<c:scatterChart[\s>]")?.is_some();
    if let Some(name) = entry.str_f("name") {
        let tx = format!("<c:tx><c:v>{}</c:v></c:tx>", escape_text(name));
        series = replace_or_insert(&series, r"<c:tx>[\s\S]*?</c:tx>", &tx, || {
            find_span(&series, r#"<c:order val="[0-9]+"/>"#)?
                .map(|m| m.1)
                .ok_or_else(|| "Chart series is missing idx/order structure.".into())
        })?;
    }
    if let Some(cats) = entry.get("categories") {
        let categories = string_values(cats)?;
        let tag = if scatter { "xVal" } else { "cat" };
        let existing_span =
            find_span(&series, &format!(r"<c:{tag}/>|<c:{tag}>[\s\S]*?</c:{tag}>"))?;
        let previous = existing_span.map_or("", |(s, e)| &series[s..e]);
        let reference = data_ref(entry, "categoriesRef", previous);
        let numeric = scatter
            || (find_span(previous, r"<c:num(?:Ref|Lit)[\s>]")?.is_some()
                && !categories.is_empty()
                && categories
                    .iter()
                    .all(|v| !v.trim().is_empty() && jscompat::to_number(v).is_finite()));
        let values: Vec<_> = if scatter {
            categories
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let n = jscompat::to_number(v);
                    if !v.trim().is_empty() && n.is_finite() {
                        jscompat::number_to_string(n)
                    } else {
                        i.to_string()
                    }
                })
                .collect()
        } else if numeric {
            categories
                .iter()
                .map(|v| jscompat::number_to_string(jscompat::to_number(v)))
                .collect()
        } else {
            categories.iter().map(|v| escape_text(v)).collect()
        };
        let fmt = if scatter {
            "General".into()
        } else {
            inner_xml(previous, "formatCode").unwrap_or_else(|| "General".into())
        };
        let block = data_block(tag, numeric, reference.as_deref(), &fmt, &values);
        series = if let Some((s, e)) = existing_span {
            splice(&series, s, e, &block)
        } else if scatter {
            let at = find_span(&series, r"<c:yVal[>/]|<c:smooth[\s/>]")?
                .map_or(series.len() - "</c:ser>".len(), |m| m.0);
            insert_at(&series, at, &block)
        } else {
            let at = find_span(&series, r"<c:val/>|<c:val>")?
                .ok_or("Chart series has no value element.")?
                .0;
            insert_at(&series, at, &block)
        };
    }
    if let Some(values) = entry.get("values") {
        let values = number_values(values)?;
        let tag = if scatter { "yVal" } else { "val" };
        let (s, e) = find_span(&series, &format!(r"<c:{tag}/>|<c:{tag}>[\s\S]*?</c:{tag}>"))?
            .ok_or("Chart series has no value element.")?;
        let previous = &series[s..e];
        let reference = data_ref(entry, "valuesRef", previous);
        let fmt = inner_xml(previous, "formatCode").unwrap_or_else(|| "General".into());
        series = splice(
            &series,
            s,
            e,
            &data_block(tag, true, reference.as_deref(), &fmt, &values),
        );
    }
    Ok(splice(xml, a, b, &series))
}

#[derive(Clone)]
struct Plot {
    start: usize,
    end: usize,
    family: String,
    inner: String,
}

fn plots(xml: &str) -> Result<Vec<Plot>, String> {
    regex_flags(
        r"<c:(barChart|lineChart|areaChart|bar3DChart|line3DChart|area3DChart|pieChart|pie3DChart|doughnutChart|scatterChart|radarChart)>([\s\S]*?)</c:\1>",
        "g",
    )?
    .try_find_iter(xml)
    .map(|m| {
        let m = m.map_err(|e| e.to_string())?;
        Ok(Plot {
            start: m.start(),
            end: m.end(),
            family: m.get(1).unwrap_or("").into(),
            inner: m.get(2).unwrap_or("").into(),
        })
    })
    .collect()
}

fn replace_plots(xml: &str, plots: &[Plot], replacement: &str) -> String {
    let mut out = xml.to_owned();
    for plot in plots.iter().rev() {
        out.replace_range(plot.start..plot.end, "");
    }
    out.insert_str(plots[0].start, replacement);
    out
}

fn replace_series(xml: &str, entries: &[Value]) -> Result<String, String> {
    let plots = plots(xml)?;
    let plot = plots
        .first()
        .ok_or("This chart type does not support series replacement.")?;
    if plots.len() > 1 || entries.iter().any(|v| v.get("plot").is_some()) {
        return replace_combo_series(xml, &plots, entries);
    }
    if ![
        "barChart",
        "lineChart",
        "areaChart",
        "pieChart",
        "doughnutChart",
        "radarChart",
        "scatterChart",
    ]
    .contains(&plot.family.as_str())
    {
        return Err(format!(
            "Replacing series on a {} is not supported.",
            plot.family
        ));
    }
    let at = plot
        .inner
        .find("<c:ser>")
        .ok_or("This chart has no series.")?;
    let built = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| build_series(entry, i, plot.family == "scatterChart"))
        .collect::<Result<String, _>>()?;
    let rest = remove_matches(&plot.inner[at..], r"<c:ser>[\s\S]*?</c:ser>")?;
    Ok(splice(
        xml,
        plot.start,
        plot.end,
        &format!(
            "<c:{}>{}{built}{rest}</c:{}>",
            plot.family,
            &plot.inner[..at],
            plot.family
        ),
    ))
}

#[derive(Clone)]
struct Axis {
    xml: String,
    is_value: bool,
    id: Option<String>,
    cross: Option<String>,
    right: bool,
}

fn attribute_value(xml: &str, tag: &str) -> Result<Option<String>, String> {
    find_cap(xml, &format!(r#"<c:{tag} val="([^"]*)"/>"#), 1)
}

fn axis_matches(xml: &str) -> Result<Vec<Axis>, String> {
    regex_flags(r"<c:(catAx|dateAx|valAx)>([\s\S]*?)</c:\1>", "g")?
        .try_find_iter(xml)
        .map(|m| {
            let m = m.map_err(|e| e.to_string())?;
            let s = m.as_str();
            let is_value = m.get(1) == Some("valAx");
            Ok(Axis {
                xml: s.into(),
                is_value,
                id: attribute_value(s, "axId")?,
                cross: attribute_value(s, "crossAx")?,
                right: is_value
                    && (s.contains("<c:axPos val=\"r\"/>")
                        || s.contains("<c:crosses val=\"max\"/>")),
            })
        })
        .collect()
}

#[allow(clippy::type_complexity)]
fn axes_selection(
    axes: &[Axis],
) -> (
    Option<usize>,
    Option<usize>,
    Option<usize>,
    Option<usize>,
    Vec<usize>,
) {
    let val = axes
        .iter()
        .position(|a| a.is_value && !a.right && a.id.is_some())
        .or_else(|| axes.iter().position(|a| a.is_value));
    let cat = val.and_then(|v| {
        axes.iter()
            .position(|a| !a.is_value && a.cross == axes[v].id)
            .or_else(|| axes.iter().position(|a| !a.is_value))
    });
    let rest: Vec<_> = (0..axes.len())
        .filter(|i| Some(*i) != val && Some(*i) != cat)
        .collect();
    let second_val = rest
        .iter()
        .copied()
        .find(|i| axes[*i].is_value && axes[*i].right);
    let second_cat = second_val.and_then(|v| {
        rest.iter()
            .copied()
            .find(|i| !axes[*i].is_value && axes[*i].cross == axes[v].id)
            .or_else(|| rest.iter().copied().find(|i| !axes[*i].is_value))
    });
    let leftovers = rest
        .into_iter()
        .filter(|i| Some(*i) != second_val && Some(*i) != second_cat)
        .collect();
    (cat, val, second_cat, second_val, leftovers)
}

fn area_remainder(inner: &str, plots: &[Plot], axes: &[Axis]) -> Result<(String, String), String> {
    let mut rest = inner.to_owned();
    for plot in plots {
        rest = rest.replacen(
            &format!("<c:{}>{}</c:{}>", plot.family, plot.inner, plot.family),
            "",
            1,
        );
    }
    for axis in axes {
        rest = rest.replacen(&axis.xml, "", 1);
    }
    rest = remove_matches(&rest, r"<c:(?:catAx|dateAx|valAx|serAx)/>")?;
    Ok(
        match find_span(&rest, r"<c:layout/>|<c:layout>[\s\S]*?</c:layout>")? {
            Some((a, b)) => (rest[a..b].into(), splice(&rest, a, b, "")),
            None => (String::new(), rest),
        },
    )
}

fn axis_pair(
    inner: &str,
    axes: &[Axis],
) -> Result<(usize, usize, Option<usize>, Option<usize>), String> {
    if find_span(inner, r"<c:serAx[>/]")?.is_some() {
        return Err("This chart has series axes this edit cannot rebuild.".into());
    }
    let (cat, val, second_cat, second_val, leftovers) = axes_selection(axes);
    let (Some(cat), Some(val)) = (cat, val) else {
        return Err("Combo chart is missing its primary axes.".into());
    };
    if axes[cat].id.is_none() || axes[val].id.is_none() {
        return Err("Combo chart is missing its primary axes.".into());
    }
    if !leftovers.is_empty() {
        return Err("This chart has more axes than this edit can rebuild.".into());
    }
    Ok((cat, val, second_cat, second_val))
}

fn replace_combo_series(xml: &str, plots: &[Plot], entries: &[Value]) -> Result<String, String> {
    if plots
        .iter()
        .any(|p| p.family != "barChart" && p.family != "lineChart")
    {
        return Err("Only bar + line combos support series replacement.".into());
    }
    let (a, b) = find_span(xml, r"<c:plotArea>[\s\S]*?</c:plotArea>")?
        .ok_or("Chart part has no plot area.")?;
    let inner = &xml[a + "<c:plotArea>".len()..b - "</c:plotArea>".len()];
    let axes = axis_matches(inner)?;
    let (cat, val, secondary_cat, secondary_val) = axis_pair(inner, &axes)?;
    let (primary_cat, primary_val) = (
        axes[cat].id.as_deref().unwrap(),
        axes[val].id.as_deref().unwrap(),
    );
    let (sec_cat, sec_val, sec_xml) = if entries.iter().any(|v| v.is_true("secondaryAxis")) {
        if let (Some(c), Some(v)) = (secondary_cat, secondary_val)
            && let (Some(cid), Some(vid)) = (&axes[c].id, &axes[v].id)
        {
            (
                cid.clone(),
                vid.clone(),
                format!("{}{}", axes[v].xml, axes[c].xml),
            )
        } else {
            synth_secondary(inner)?
        }
    } else {
        (String::new(), String::new(), String::new())
    };
    let default = if plots[0].family == "lineChart" {
        "lineChart"
    } else {
        "barChart"
    };
    let mut groups = String::new();
    for secondary in [false, true] {
        for family in ["barChart", "lineChart"] {
            let selected: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    e.str_f("plot").unwrap_or(default) == family
                        && e.is_true("secondaryAxis") == secondary
                })
                .collect();
            if selected.is_empty() {
                continue;
            }
            let series = selected
                .into_iter()
                .map(|(i, e)| build_series(e, i, false))
                .collect::<Result<String, _>>()?;
            let old = plots
                .iter()
                .rev()
                .find(|p| p.family == family)
                .map_or("", |p| p.inner.as_str());
            let labels = find_span(old, r"</c:ser><c:dLbls>[\s\S]*?</c:dLbls>")?
                .map_or("", |(s, e)| &old[s + "</c:ser>".len()..e]);
            let grouping = attribute_value(old, "grouping")?.unwrap_or_else(|| {
                if family == "barChart" {
                    "clustered"
                } else {
                    "standard"
                }
                .into()
            });
            let (cid, vid) = if secondary {
                (sec_cat.as_str(), sec_val.as_str())
            } else {
                (primary_cat, primary_val)
            };
            let ids = format!("<c:axId val=\"{cid}\"/><c:axId val=\"{vid}\"/>");
            if family == "barChart" {
                let dir = attribute_value(old, "barDir")?.unwrap_or_else(|| "col".into());
                let gap = find_span(old, &val_pat("gapWidth"))?.map_or("", |(s, e)| &old[s..e]);
                let overlap = find_span(old, &val_pat("overlap"))?.map_or("", |(s, e)| &old[s..e]);
                groups.push_str(&format!("<c:barChart><c:barDir val=\"{dir}\"/><c:grouping val=\"{grouping}\"/><c:varyColors val=\"0\"/>{series}{labels}{gap}{overlap}{ids}</c:barChart>"));
            } else {
                let marker = find_span(old, &val_pat("marker"))?
                    .map_or("<c:marker val=\"1\"/>", |(s, e)| &old[s..e]);
                groups.push_str(&format!("<c:lineChart><c:grouping val=\"{grouping}\"/><c:varyColors val=\"0\"/>{series}{labels}{marker}{ids}</c:lineChart>"));
            }
        }
    }
    let (layout, rest) = area_remainder(inner, plots, &axes)?;
    Ok(splice(
        xml,
        a,
        b,
        &format!(
            "<c:plotArea>{layout}{groups}{}{}{sec_xml}{rest}</c:plotArea>",
            axes[cat].xml, axes[val].xml
        ),
    ))
}

fn synth_secondary(inner: &str) -> Result<(String, String, String), String> {
    let max = max_u64_cap(inner, r#"<c:axId val="([0-9]+)"/>"#, 0)?;
    let (c, v) = ((max + 1).to_string(), (max + 2).to_string());
    let xml = secondary_axes_xml(&c, &v);
    Ok((c, v, xml))
}

fn convert_type(xml: &str, target: &str) -> Result<String, String> {
    let plots = plots(xml)?;
    let first = plots
        .first()
        .ok_or("This chart type cannot be converted.")?;
    let combo = plots.len() > 1;
    if combo
        && plots
            .iter()
            .any(|p| !["barChart", "lineChart", "areaChart"].contains(&p.family.as_str()))
    {
        return Err("Only bar, line, and area combos can be converted.".into());
    }
    if !combo
        && ![
            "barChart",
            "lineChart",
            "areaChart",
            "pieChart",
            "doughnutChart",
        ]
        .contains(&first.family.as_str())
    {
        return Err(format!("Converting a {} is not supported.", first.family));
    }
    let target_family = match target {
        "column" | "bar" => "barChart",
        "line" => "lineChart",
        "area" => "areaChart",
        "pie" => "pieChart",
        "doughnut" => "doughnutChart",
        _ => return Err("Invalid chart type.".into()),
    };
    let from_pie = !combo && matches!(first.family.as_str(), "pieChart" | "doughnutChart");
    let to_pie = matches!(target_family, "pieChart" | "doughnutChart");
    if !combo && first.family == "barChart" && target_family == "barChart" {
        return Ok(match find_span(xml, &val_pat("barDir"))? {
            Some((a, b)) => splice(
                xml,
                a,
                b,
                &val_el("barDir", if target == "column" { "col" } else { "bar" }),
            ),
            None => xml.into(),
        });
    }
    if !combo && first.family == target_family {
        return Ok(xml.into());
    }
    let inner = plots.iter().map(|p| p.inner.as_str()).collect::<String>();
    let (mut series, mut count) = (String::new(), 0);
    for m in regex_flags(r"<c:ser>[\s\S]*?</c:ser>", "g")?.try_find_iter(&inner) {
        let mut s = m.map_err(|e| e.to_string())?.as_str().to_owned();
        for p in [
            r#"<c:invertIfNegative val="[^"]*"/>"#,
            r"<c:marker>[\s\S]*?</c:marker>",
            r#"<c:smooth val="[^"]*"/>"#,
            r#"<c:shape val="[^"]*"/>"#,
            r#"<c:explosion val="[^"]*"/>"#,
        ] {
            s = remove_matches(&s, p)?;
        }
        if to_pie {
            s = remove_matches(&s, r"<c:trendline>[\s\S]*?</c:trendline>")?;
        }
        series.push_str(&s);
        count += 1;
    }
    if count == 0 {
        return Err("This chart has no series to convert.".into());
    }
    let mut parts = String::new();
    if target_family == "barChart" {
        parts.push_str(&val_el(
            "barDir",
            if target == "bar" { "bar" } else { "col" },
        ));
    }
    if !to_pie {
        let group = attribute_value(&inner, "grouping")?
            .filter(|g| g == "stacked" || g == "percentStacked")
            .unwrap_or_else(|| {
                if target_family == "barChart" {
                    "clustered"
                } else {
                    "standard"
                }
                .into()
            });
        parts.push_str(&val_el("grouping", &group));
    }
    parts.push_str(&format!(
        "<c:varyColors val=\"{}\"/>{series}",
        u8::from(to_pie)
    ));
    if let Some((a, b)) = find_span(&inner, r"</c:ser><c:dLbls>[\s\S]*?</c:dLbls>")? {
        parts.push_str(&remove_matches(
            &inner[a + "</c:ser>".len()..b],
            &val_pat("dLblPos"),
        )?);
    }
    if target_family == "barChart" {
        parts.push_str("<c:gapWidth val=\"150\"/>");
    } else if target_family == "lineChart" {
        parts.push_str("<c:marker val=\"1\"/>");
    }
    if to_pie {
        parts.push_str("<c:firstSliceAng val=\"0\"/>");
        if target_family == "doughnutChart" {
            parts.push_str("<c:holeSize val=\"50\"/>");
        }
        let rebuilt = replace_plots(
            xml,
            &plots,
            &format!("<c:{target_family}>{parts}</c:{target_family}>"),
        );
        return remove_matches(
            &rebuilt,
            r"<c:(catAx|valAx|dateAx|serAx)>[\s\S]*?</c:\1>|<c:(?:catAx|valAx|dateAx|serAx)/>",
        );
    }
    if !from_pie && !combo {
        let mut count = 0;
        for m in regex_flags(r#"<c:axId val="[0-9]+"/>"#, "g")?.try_find_iter(&inner) {
            parts.push_str(m.map_err(|e| e.to_string())?.as_str());
            count += 1;
        }
        if count == 0 {
            return Err("This chart has no axes to convert.".into());
        }
        return Ok(replace_plots(
            xml,
            &plots,
            &format!("<c:{target_family}>{parts}</c:{target_family}>"),
        ));
    }
    if combo {
        let (a, b) = find_span(xml, r"<c:plotArea>[\s\S]*?</c:plotArea>")?
            .ok_or("Chart part has no plot area.")?;
        let inner = &xml[a + "<c:plotArea>".len()..b - "</c:plotArea>".len()];
        if find_span(inner, r"<c:serAx[>/]")?.is_some() {
            return Err("This combo has series axes this conversion cannot keep.".into());
        }
        let axes = axis_matches(inner)?;
        let (cat, val, _, _, leftover) = axes_selection(&axes);
        let (Some(cat), Some(val)) = (cat, val) else {
            return Err("This combo has axes this conversion cannot keep.".into());
        };
        if !leftover.is_empty() || axes[cat].id.is_none() || axes[val].id.is_none() {
            return Err("This combo has axes this conversion cannot keep.".into());
        }
        let (cid, vid) = (
            axes[cat].id.as_deref().unwrap(),
            axes[val].id.as_deref().unwrap(),
        );
        parts.push_str(&format!("<c:axId val=\"{cid}\"/><c:axId val=\"{vid}\"/>"));
        let retag = |s: &str, partner: &str| -> Result<String, String> {
            Ok(match find_span(s, r#"<c:crossAx val="[0-9]+"/>"#)? {
                Some((x, y)) => splice(s, x, y, &val_el("crossAx", partner)),
                None => s.into(),
            })
        };
        let kept = format!(
            "{}{}",
            retag(&axes[cat].xml, vid)?,
            retag(&axes[val].xml, cid)?
        );
        let (layout, rest) = area_remainder(inner, &plots, &axes)?;
        return Ok(splice(
            xml,
            a,
            b,
            &format!(
                "<c:plotArea>{layout}<c:{target_family}>{parts}</c:{target_family}>{kept}{rest}</c:plotArea>"
            ),
        ));
    }
    let (cid, vid) = ("900000001", "900000002");
    parts.push_str(&format!("<c:axId val=\"{cid}\"/><c:axId val=\"{vid}\"/>"));
    let (cat, val) = if target == "bar" {
        ("l", "b")
    } else {
        ("b", "l")
    };
    let axes = format!(
        "<c:catAx><c:axId val=\"{cid}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{cat}\"/><c:crossAx val=\"{vid}\"/></c:catAx><c:valAx><c:axId val=\"{vid}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{val}\"/><c:majorGridlines/><c:crossAx val=\"{cid}\"/></c:valAx>"
    );
    Ok(splice(
        xml,
        first.start,
        first.end,
        &format!("<c:{target_family}>{parts}</c:{target_family}>{axes}"),
    ))
}

fn apply_edit(xml: &str, edit: &Value) -> Result<String, String> {
    let mut next = xml.to_owned();
    if let Some(v) = edit.get("seriesSet") {
        next = replace_series(&next, v.as_array().ok_or("Invalid chart series set.")?)?;
    }
    if let Some(v) = edit.get("chartType") {
        next = convert_type(&next, v.as_str().ok_or("Invalid chart type.")?)?;
    }
    if let Some(v) = edit.get("title") {
        next = set_title(&next, v.as_str().ok_or("Invalid chart title.")?)?;
    }
    if let Some(v) = edit.get("seriesColors") {
        for (i, c) in sorted_entries(v)? {
            next = set_series_color(&next, i, c.as_str().ok_or("Invalid chart series color.")?)?;
        }
    }
    if let Some(v) = edit.get("pointColors") {
        for (i, pts) in sorted_entries(v)? {
            next = set_point_colors(&next, i, pts)?;
        }
    }
    if let Some(v) = edit.get("legend") {
        next = set_legend(&next, v.as_str().ok_or("Invalid chart legend.")?)?;
    }
    if let Some(v) = edit.get("dataLabels") {
        next = set_labels(&next, v.as_str().ok_or("Invalid chart labels.")?)?;
    }
    if edit.str_f("dataLabels") != Some("none")
        && (edit.get("dataLabelPosition").is_some() || edit.get("dataLabelFormat").is_some())
    {
        next = set_label_detail(
            &next,
            edit.str_f("dataLabelPosition"),
            edit.str_f("dataLabelFormat"),
        )?;
    }
    if let Some(titles) = edit.get("axisTitles") {
        for (key, kind) in [("category", "catAx"), ("value", "valAx")] {
            if let Some(title) = titles.get(key) {
                next = set_axis_title(&next, kind, title.as_str())?;
            }
        }
    }
    if let Some(v) = edit.get("grouping") {
        next = set_grouping(&next, v.as_str().ok_or("Invalid chart grouping.")?)?;
    }
    if let Some(v) = edit.get("gridlines") {
        next = set_gridlines(&next, v.as_bool().ok_or("Invalid chart gridlines.")?)?;
    }
    if let Some(v) = edit.get("valueAxis") {
        next = set_value_axis(&next, v)?;
    }
    for (key, err, apply_fn) in [
        (
            "gapWidthPct",
            "Invalid chart gap width.",
            set_gap_width as fn(&str, &str) -> Result<String, String>,
        ),
        ("holeSizePct", "Invalid chart hole size.", set_hole_size),
        (
            "explosionPct",
            "Invalid chart explosion.",
            set_series_explosion,
        ),
    ] {
        if let Some(v) = edit.get(key) {
            next = apply_fn(&next, &v.as_number().ok_or(err)?.to_string())?;
        }
    }
    if let Some(v) = edit.get("pointExplosions") {
        next = set_point_explosions(&next, v)?;
    }
    if let Some(v) = edit.get("series") {
        for entry in v.as_array().ok_or("Invalid chart series.")? {
            next = set_series_data(&next, entry)?;
        }
    }
    Ok(next)
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    _state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if let Some(edits) = resolved.arr_f("chartEdits") {
        for edit in edits {
            let path = edit.req_str("chartPath", "Invalid chart path.")?;
            let xml = pkg.read_text(path)?;
            pkg.write_touched(path, apply_edit(&xml, edit)?, touched)?;
        }
    }
    Ok(())
}

pub(super) fn build_new_chart(chart: &Value) -> Result<String, String> {
    let kind = chart.req_str("chartType", "Invalid chart type.")?;
    let entries = chart.req_arr("series", "Invalid chart series.")?;
    let pie = matches!(kind, "pie" | "doughnut");
    let (labels_mode, position, fmt) = (
        chart.str_f("dataLabels"),
        chart.str_f("dataLabelPosition"),
        chart.str_f("dataLabelFormat"),
    );
    let labels = if labels_mode == Some("none")
        || (labels_mode.is_none() && position.is_none() && fmt.is_none())
    {
        String::new()
    } else {
        let num = fmt
            .map(|s| {
                format!(
                    "<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
                    escape(s)
                )
            })
            .unwrap_or_default();
        let pos = position
            .map(|s| val_el("dLblPos", label_pos(s)))
            .unwrap_or_default();
        labels_block(&format!("{num}{pos}"), labels_mode.unwrap_or("value"))
    };
    let axis_title = |key: &str| {
        chart
            .get("axisTitles")
            .and_then(|t| t.str_f(key))
            .map(|s| title_xml(&escape_text(s)))
            .unwrap_or_default()
    };
    let (cat_title, val_title) = (axis_title("category"), axis_title("value"));
    let bound = |k| {
        chart
            .get("valueAxis")
            .and_then(|v| v.num_f(k))
            .map(|n| val_el(k, &n.to_string()))
            .unwrap_or_default()
    };
    let scaling = format!(
        "<c:scaling><c:orientation val=\"minMax\"/>{}{}</c:scaling>",
        bound("max"),
        bound("min")
    );
    let grid = if chart.is_true("gridlines") {
        "<c:majorGridlines/>"
    } else {
        ""
    };
    let gap = chart
        .num_f("gapWidthPct")
        .filter(|_| matches!(kind, "column" | "bar" | "combo"))
        .map(|n| val_el("gapWidth", &n.to_string()))
        .unwrap_or_default();
    let group = chart
        .str_f("grouping")
        .filter(|s| *s == "stacked" || *s == "percentStacked");
    let overlap = if matches!(kind, "column" | "bar") && group.is_some() {
        "<c:overlap val=\"100\"/>"
    } else {
        ""
    };
    let cat_axis = format!(
        "<c:catAx><c:axId val=\"100000001\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/>{cat_title}<c:crossAx val=\"100000002\"/></c:catAx>"
    );
    let val_axis = format!(
        "<c:valAx><c:axId val=\"100000002\"/>{scaling}<c:delete val=\"0\"/><c:axPos val=\"l\"/>{grid}{val_title}<c:crossAx val=\"100000001\"/></c:valAx>"
    );
    let tagged = entries.iter().any(|e| e.get("plot").is_some());
    let placement = |e: &Value, i: usize| {
        if tagged {
            (
                e.str_f("plot") == Some("lineChart"),
                e.is_true("secondaryAxis"),
            )
        } else {
            let last = entries.len() >= 2 && i == entries.len() - 1;
            (last, last)
        }
    };
    let plot = if kind == "combo" {
        let (mut plots, mut first, mut secondary_used) = (String::new(), true, false);
        for secondary in [false, true] {
            for line in [false, true] {
                let selected: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .filter(|(i, e)| placement(e, *i) == (line, secondary))
                    .collect();
                if selected.is_empty() {
                    continue;
                }
                let series = selected
                    .into_iter()
                    .map(|(i, e)| build_added_series(e, i, if line { "line" } else { "column" }))
                    .collect::<Result<String, _>>()?;
                let labs = if first { labels.as_str() } else { "" };
                first = false;
                let (cid, vid) = if secondary {
                    secondary_used = true;
                    (100000003, 100000004)
                } else {
                    (100000001, 100000002)
                };
                if line {
                    plots.push_str(&format!("<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{series}{labs}<c:marker val=\"1\"/><c:axId val=\"{cid}\"/><c:axId val=\"{vid}\"/></c:lineChart>"));
                } else {
                    plots.push_str(&format!("<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{series}{labs}{gap}<c:axId val=\"{cid}\"/><c:axId val=\"{vid}\"/></c:barChart>"));
                }
            }
        }
        plots.push_str(&cat_axis);
        plots.push_str(&val_axis);
        if secondary_used {
            plots.push_str(&secondary_axes_xml("100000003", "100000004"));
        }
        plots
    } else {
        let series = entries
            .iter()
            .enumerate()
            .map(|(i, e)| build_added_series(e, i, kind))
            .collect::<Result<String, _>>()?;
        let ids = "<c:axId val=\"100000001\"/><c:axId val=\"100000002\"/>";
        match kind {
            "pie" => format!("<c:pieChart><c:varyColors val=\"1\"/>{series}{labels}</c:pieChart>"),
            "doughnut" => format!(
                "<c:doughnutChart><c:varyColors val=\"1\"/>{series}{labels}<c:holeSize val=\"{}\"/></c:doughnutChart>",
                chart
                    .num_f("holeSizePct")
                    .map_or_else(|| "50".into(), ToString::to_string)
            ),
            "scatter" => format!(
                "<c:scatterChart><c:scatterStyle val=\"lineMarker\"/>{series}{labels}{ids}</c:scatterChart><c:valAx><c:axId val=\"100000001\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/>{cat_title}<c:crossAx val=\"100000002\"/></c:valAx>{val_axis}"
            ),
            _ => {
                let (family, header) = match kind {
                    "line" | "area" => (
                        if kind == "line" {
                            "lineChart"
                        } else {
                            "areaChart"
                        },
                        format!(
                            "<c:grouping val=\"{}\"/><c:varyColors val=\"0\"/>",
                            group.unwrap_or("standard")
                        ),
                    ),
                    "radar" => (
                        "radarChart",
                        "<c:radarStyle val=\"marker\"/><c:varyColors val=\"0\"/>".into(),
                    ),
                    _ => (
                        "barChart",
                        format!(
                            "<c:barDir val=\"{}\"/><c:grouping val=\"{}\"/><c:varyColors val=\"0\"/>",
                            if kind == "bar" { "bar" } else { "col" },
                            group.unwrap_or("clustered")
                        ),
                    ),
                };
                format!(
                    "<c:{family}>{header}{series}{labels}{gap}{overlap}{ids}</c:{family}>{cat_axis}{val_axis}"
                )
            }
        }
    };
    let legend = match chart.str_f("legend") {
        Some("none") => String::new(),
        Some(v) => format!(
            "<c:legend><c:legendPos val=\"{}\"/><c:overlay val=\"0\"/></c:legend>",
            legend_pos(v).unwrap_or(v)
        ),
        None if entries.len() > 1 || pie => {
            "<c:legend><c:legendPos val=\"b\"/><c:overlay val=\"0\"/></c:legend>".into()
        }
        None => String::new(),
    };
    let pivot = chart.str_f("pivotSourceName");
    let source = pivot
        .map(|v| {
            format!(
                "<c:pivotSource><c:name>{}</c:name><c:fmtId val=\"0\"/></c:pivotSource>",
                escape_text(v)
            )
        })
        .unwrap_or_default();
    let pivot_fmts = if pivot.is_some() {
        "<c:pivotFmts><c:pivotFmt><c:idx val=\"0\"/></c:pivotFmt></c:pivotFmts>"
    } else {
        ""
    };
    let title = title_xml(&escape_text(chart.str_f("title").unwrap_or("")));
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{source}<c:chart>{pivot_fmts}{title}<c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/>{plot}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/></c:chart></c:chartSpace>"
    ))
}

fn build_added_series(entry: &Value, index: usize, kind: &str) -> Result<String, String> {
    const PALETTE: [&str; 10] = [
        "4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5", "70AD47", "264478", "9E480E", "636363",
        "997300",
    ];
    let pie = matches!(kind, "pie" | "doughnut");
    let stroke = matches!(kind, "line" | "radar" | "scatter");
    let mut source = entry.clone();
    if !pie && source.get("color").is_none() {
        source["color"] = Value::String(format!("#{}", PALETTE[index % PALETTE.len()]));
    }
    let mut result = build_series(&source, index, kind == "scatter")?;
    if stroke
        && let Some((a, b)) = find_span(
            &result,
            r"<c:spPr><a:solidFill>[\s\S]*?</a:solidFill></c:spPr>",
        )?
    {
        let inner = &result[a + "<c:spPr>".len()..b - "</c:spPr>".len()];
        result = splice(
            &result,
            a,
            b,
            &format!("<c:spPr><a:ln>{inner}</a:ln></c:spPr>"),
        );
    }
    if kind == "scatter" {
        result = result.replace("<c:smooth val=\"0\"/>", "");
    }
    if pie && let Some(explosion) = entry.num_f("explosionPct") {
        let at = find_span(&result, r"</c:spPr>")?
            .or(find_span(&result, r"</c:tx>")?)
            .map_or(0, |m| m.1);
        result = insert_at(&result, at, &val_el("explosion", &explosion.to_string()));
    }
    if matches!(kind, "line" | "radar") {
        let at = find_span(&result, r"<c:cat[>/]|<c:val[>/]")?
            .ok_or("Chart series has no data element to anchor a point.")?
            .0;
        let sym = if kind == "line" { "none" } else { "circle" };
        result = insert_at(
            &result,
            at,
            &format!("<c:marker><c:symbol val=\"{sym}\"/></c:marker>"),
        );
    }
    if pie {
        let len = entry.arr_f("values").map_or(0, |a| a.len());
        for i in 0..len {
            let color = entry
                .get("pointColors")
                .and_then(|v| v.str_f(&i.to_string()))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("#{}", PALETTE[i % PALETTE.len()]));
            result = set_point_color(&result, i, &color)?;
        }
    } else if let Some(colors) = entry.get("pointColors") {
        for (i, color) in sorted_entries(colors)? {
            result = set_point_color(
                &result,
                i,
                color.as_str().ok_or("Invalid chart point color.")?,
            )?;
        }
    }
    if let Some(explosions) = entry.get("pointExplosions") {
        for (i, value) in sorted_entries(explosions)? {
            let n = value.as_number().ok_or("Invalid chart point explosion.")?;
            result = set_point_explosion(&result, i, &n.to_string())?;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_chart_title_without_touching_axis_titles() {
        let input = "<c:chart><c:title><a:r><a:t>old</a:t></a:r><a:r><a:t>suffix</a:t></a:r></c:title><c:autoTitleDeleted val=\"1\"/><c:plotArea><c:valAx><c:title><a:t>axis</a:t></c:title></c:valAx></c:plotArea></c:chart>";
        let output = set_title(input, "A&B").unwrap();
        assert!(output.contains("<a:t>A&amp;B</a:t>"));
        assert!(output.contains("<a:t></a:t>"));
        assert!(output.contains("<c:valAx><c:title><a:t>axis</a:t>"));
        assert!(output.contains("<c:autoTitleDeleted val=\"0\"/>"));
    }
    #[test]
    fn inserts_title_and_rejects_missing_chart() {
        let result = set_title("<c:chart><c:plotArea/></c:chart>", "New").unwrap();
        assert!(result.contains("<c:chart><c:title>"));
        assert_eq!(
            set_title("<not-chart/>", "X").unwrap_err(),
            "Chart part has no c:chart element."
        );
    }
    #[test]
    fn chart_creation_and_ordered_edits_preserve_references() {
        let chart = serde_json::json!({"chartType":"column","title":"Sales","series":[{"name":"A","categories":["Q1","Q2"],"values":[2,3],"valuesRef":"Sheet1!$B$1:$B$2","categoriesRef":"Sheet1!$A$1:$A$2"}]});
        let original = build_new_chart(&chart).unwrap();
        let edit = serde_json::json!({"title":"Net","chartType":"line","series":[{"index":0,"values":[4,5]}],"gridlines":true,"legend":"bottom"});
        let changed = apply_edit(&original, &edit).unwrap();
        assert!(changed.contains("<c:lineChart>"));
        assert!(changed.contains("<a:t>Net</a:t>"));
        assert!(changed.contains("<c:f>Sheet1!$B$1:$B$2</c:f>"));
        assert!(changed.contains("<c:pt idx=\"1\"><c:v>5</c:v></c:pt>"));
        assert!(changed.contains("<c:majorGridlines/>"));
        assert!(changed.contains("<c:legendPos val=\"b\"/>"));
    }
    #[test]
    fn pie_creation_emits_point_colors_and_pivot_source() {
        let chart = serde_json::json!({"chartType":"pie","title":"P","pivotSourceName":"[]Sheet1!PivotTable1","series":[{"name":"X","categories":["a","b"],"values":[1,2],"pointColors":{"1":"#abcdef"},"pointExplosions":{"1":20}}]});
        let xml = build_new_chart(&chart).unwrap();
        assert!(xml.contains("<c:name>[]Sheet1!PivotTable1</c:name>"));
        assert!(xml.contains("<a:srgbClr val=\"ABCDEF\"/>"));
        assert!(xml.contains("<c:explosion val=\"20\"/>"));
    }
}
