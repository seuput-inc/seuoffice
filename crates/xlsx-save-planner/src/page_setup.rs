//! Page layout and sheet-scoped print names for workbook saves.
use super::{
    state::PlannerState,
    xml::{
        self, JsonExt, column_index, column_letters, decode_basic, escape_quot, find_span,
        first_element, insert_at, insert_before_or_end, open_non_empty, regex, remove_matches,
        replace_first, replace_matches, splice,
    },
};
use serde_json::Value;
use std::sync::Arc;

const TAIL: &str = r"<pageMargins\b|<pageSetup\b|<headerFooter\b|<rowBreaks\b|<colBreaks\b|<customProperties\b|<cellWatches\b|<ignoredErrors\b|<smartTags\b|<drawing\b|<legacyDrawing\b|<legacyDrawingHF\b|<picture\b|<oleObjects\b|<controls\b|<webPublishItems\b|<tableParts\b|<extLst\b";
fn after(tag: &str) -> &'static str {
    &TAIL[TAIL.find(tag).unwrap_or(0)..]
}

fn insert(xml: &str, element: &str, anchor: &str) -> Result<String, String> {
    insert_before_or_end(
        xml,
        element,
        anchor,
        "</worksheet>",
        "Worksheet has no closing element.",
    )
}
fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        _ => value.to_string(),
    }
}
fn merge_attrs(
    element: &str,
    tag: &str,
    attrs: &[(String, Option<String>)],
) -> Result<String, String> {
    let mut out = element.to_owned();
    for (name, value) in attrs {
        let found = find_span(&out, &format!(r#" {name}="[^"]*""#))?;
        out = match (found, value) {
            (Some((a, b)), Some(value)) => splice(&out, a, b, &format!(" {name}=\"{value}\"")),
            (Some((a, b)), None) => splice(&out, a, b, ""),
            (None, Some(value)) => {
                out.replacen(&format!("<{tag}"), &format!("<{tag} {name}=\"{value}\""), 1)
            }
            (None, None) => out,
        };
    }
    Ok(out)
}
fn merge_elements(
    xml: &str,
    tag: &str,
    attrs: &[(String, Option<String>)],
    anchor: &str,
) -> Result<String, String> {
    let mut any = false;
    let out = replace_matches(xml, &format!(r"<{tag}\b[^>]*?(/?)>"), |whole, _| {
        any = true;
        merge_attrs(whole, tag, attrs)
    })?;
    if any {
        return Ok(out);
    }
    let kept: String = attrs
        .iter()
        .filter_map(|(key, value)| value.as_ref().map(|v| format!(" {key}=\"{v}\"")))
        .collect();
    if kept.is_empty() {
        return Ok(xml.into());
    }
    insert(xml, &format!("<{tag}{kept}/>"), anchor)
}
fn set_view_attr(xml: &str, name: &str, value: Option<String>) -> Result<String, String> {
    let Some((a, b)) = find_span(xml, r"<sheetView\b[^>]*?/?>")? else {
        let Some(value) = value else {
            return Ok(xml.into());
        };
        let at = find_span(xml, r"<sheetFormatPr\b|<cols\b|<sheetData\b")?
            .ok_or("Worksheet has no sheetData element.")?
            .0;
        return Ok(insert_at(
            xml,
            at,
            &format!(
                "<sheetViews><sheetView workbookViewId=\"0\" {name}=\"{value}\"/></sheetViews>"
            ),
        ));
    };
    let updated = merge_attrs(&xml[a..b], "sheetView", &[(name.to_owned(), value)])?;
    Ok(splice(xml, a, b, &updated))
}
fn freeze(xml: &str, rows: u64, cols: u64) -> Result<String, String> {
    let mut out = xml.to_owned();
    let Some((a, b)) = find_span(&out, r"<sheetView\b[^>]*?/?>")? else {
        if rows == 0 && cols == 0 {
            return Ok(out);
        }
        let at = find_span(&out, r"<sheetFormatPr\b|<cols\b|<sheetData\b")?
            .ok_or("Worksheet has no sheetData element.")?
            .0;
        out = insert_at(
            &out,
            at,
            "<sheetViews><sheetView workbookViewId=\"0\"/></sheetViews>",
        );
        return freeze(&out, rows, cols);
    };
    if out[a..b].ends_with("/>") {
        let replacement = format!("{}</sheetView>", open_non_empty(&out[a..b]));
        out = splice(&out, a, b, &replacement);
    }
    out = replace_first(&out, r"<pane\b[^>]*/?>(?:[\s\S]*?</pane>)?", "")?;
    out = remove_matches(&out, r#"<selection\b[^>]*\bpane="[^"]*"[^>]*/?>"#)?;
    if rows == 0 && cols == 0 {
        return Ok(out);
    }
    let active = match (rows > 0, cols > 0) {
        (true, true) => "bottomRight",
        (true, false) => "bottomLeft",
        _ => "topRight",
    };
    let pane = format!(
        "<pane{}{} topLeftCell=\"{}{}\" activePane=\"{active}\" state=\"frozen\"/>",
        if cols > 0 {
            format!(" xSplit=\"{cols}\"")
        } else {
            String::new()
        },
        if rows > 0 {
            format!(" ySplit=\"{rows}\"")
        } else {
            String::new()
        },
        column_letters(cols as i64),
        rows + 1
    );
    let at = find_span(&out, r"<sheetView\b[^>]*?>")?
        .ok_or("Worksheet lost its sheetView element.")?
        .1;
    Ok(insert_at(&out, at, &pane))
}
fn fit_to_page(xml: &str, enabled: bool) -> Result<String, String> {
    if let Some((a, b)) = find_span(xml, r"<pageSetUpPr\b[^>]*/?>")? {
        let e = merge_attrs(
            &xml[a..b],
            "pageSetUpPr",
            &[("fitToPage".into(), enabled.then(|| "1".into()))],
        )?;
        return Ok(splice(xml, a, b, &e));
    }
    if !enabled {
        return Ok(xml.into());
    }
    if let Some((a, b)) = find_span(xml, r"<sheetPr\b[^>]*(/?)>")? {
        if xml[a..b].ends_with("/>") {
            return Ok(splice(
                xml,
                a,
                b,
                &format!(
                    "{}<pageSetUpPr fitToPage=\"1\"/></sheetPr>",
                    open_non_empty(&xml[a..b])
                ),
            ));
        }
        return Ok(insert_at(xml, b, "<pageSetUpPr fitToPage=\"1\"/>"));
    }
    let at = find_span(xml, r"<worksheet\b[^>]*>")?
        .ok_or("Worksheet has no root element.")?
        .1;
    Ok(insert_at(
        xml,
        at,
        "<sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr>",
    ))
}
fn section(parts: &Value) -> String {
    let mut out = String::new();
    for (key, marker) in [("left", "&L"), ("center", "&C"), ("right", "&R")] {
        let Some(text) = parts.str_f(key).filter(|s| !s.is_empty()) else {
            continue;
        };
        out.push_str(marker);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(c);
            if c == '&' {
                if chars.peek() == Some(&'&') {
                    out.push('&');
                    chars.next();
                } else if !chars.peek().is_some_and(|c| {
                    c.is_ascii_digit()
                        || "LCRPNDTFAGBIUSEXYZOHK\"[".contains(c.to_ascii_uppercase())
                }) {
                    out.push('&');
                }
            }
        }
    }
    escape_quot(&out)
}
fn header_footer(
    xml: &str,
    header: Option<&Value>,
    footer: Option<&Value>,
) -> Result<String, String> {
    let hit = regex(r"<headerFooter\b([^>]*?)(?:/>(?:)|>([\s\S]*?)</headerFooter>)")?
        .try_exec(xml)
        .map_err(|e| e.to_string())?;
    let attrs = hit.as_ref().and_then(|m| m.get(1)).unwrap_or("").to_owned();
    let mut body = hit.as_ref().and_then(|m| m.get(2)).unwrap_or("").to_owned();
    for (tag, input) in [("oddHeader", header), ("oddFooter", footer)] {
        let Some(input) = input else {
            continue;
        };
        let text = if input.is_null() {
            String::new()
        } else {
            section(input)
        };
        let element = if text.is_empty() {
            String::new()
        } else {
            format!("<{tag}>{text}</{tag}>")
        };
        let pattern = format!(r"<{tag}\b[^>]*>[\s\S]*?</{tag}>|<{tag}\b[^>]*/>");
        if let Some((a, b)) = find_span(&body, &pattern)? {
            body = splice(&body, a, b, &element);
        } else if !element.is_empty() {
            let at = if tag == "oddFooter" {
                find_span(
                    &body,
                    r"<oddHeader\b[^>]*>[\s\S]*?</oddHeader>|<oddHeader\b[^>]*/>",
                )?
                .map_or(0, |x| x.1)
            } else {
                0
            };
            body = insert_at(&body, at, &element);
        }
    }
    let element = if body.trim().is_empty() {
        if attrs.trim().is_empty() {
            String::new()
        } else {
            format!("<headerFooter{attrs}/>")
        }
    } else {
        format!("<headerFooter{attrs}>{body}</headerFooter>")
    };
    if let Some(hit) = hit {
        Ok(splice(xml, hit.start(), hit.end(), &element))
    } else if element.is_empty() {
        Ok(xml.into())
    } else {
        insert(xml, &element, after("<rowBreaks"))
    }
}
fn breaks(xml: &str, tag: &str, values: &Value, anchor: &str) -> Result<String, String> {
    let out = replace_first(xml, &format!(r"<{tag}\b[^>]*(?:/>|>[\s\S]*?</{tag}>)"), "")?;
    let mut ids: Vec<u64> = values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter(|n| *n > 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(out);
    }
    let max = if tag == "rowBreaks" { 16383 } else { 1_048_575 };
    let body: String = ids
        .iter()
        .map(|id| format!("<brk id=\"{id}\" max=\"{max}\" man=\"1\"/>"))
        .collect();
    let e = format!(
        "<{tag} count=\"{}\" manualBreakCount=\"{}\">{body}</{tag}>",
        ids.len(),
        ids.len()
    );
    insert(&out, &e, anchor)
}
pub(super) fn apply_sheet(xml: &str, state: &Value) -> Result<String, String> {
    let mut out = xml.to_owned();
    if state.get("frozenRows").is_some() || state.get("frozenColumns").is_some() {
        out = freeze(
            &out,
            state.u64_f("frozenRows").unwrap_or(0),
            state.u64_f("frozenColumns").unwrap_or(0),
        )?;
    }
    let set_bool_views = |out: &mut String, pairs: &[(&str, &str, bool)]| -> Result<(), String> {
        for &(field, attr, default) in pairs {
            if let Some(value) = state.bool_f(field) {
                *out = set_view_attr(
                    out,
                    attr,
                    (value != default).then(|| u8::from(value).to_string()),
                )?;
            }
        }
        Ok(())
    };
    set_bool_views(
        &mut out,
        &[
            ("showGridlines", "showGridLines", true),
            ("showFormulas", "showFormulas", false),
        ],
    )?;
    if let Some(zoom) = state.get("zoomScale") {
        let value = (zoom.as_f64() != Some(100.0)).then(|| value_text(zoom));
        out = set_view_attr(&out, "zoomScale", value.clone())?;
        out = set_view_attr(&out, "zoomScaleNormal", value)?;
    }
    set_bool_views(
        &mut out,
        &[
            ("showHeadings", "showRowColHeaders", true),
            ("rightToLeft", "rightToLeft", false),
        ],
    )?;
    let options: Vec<_> = [
        ("printGridlines", "gridLines"),
        ("printHeadings", "headings"),
    ]
    .into_iter()
    .filter_map(|(f, a)| state.bool_f(f).map(|v| (a.into(), v.then(|| "1".into()))))
    .collect();
    if !options.is_empty() {
        out = merge_elements(&out, "printOptions", &options, TAIL)?;
    }
    if let Some(margins) = state.str_f("margins") {
        let vals = match margins {
            "normal" => ["0.7", "0.7", "0.75", "0.75", "0.3", "0.3"],
            "wide" => ["1", "1", "1", "1", "0.5", "0.5"],
            "narrow" => ["0.25", "0.25", "0.75", "0.75", "0.3", "0.3"],
            _ => return Err("Unsupported page margins.".into()),
        };
        let attrs: Vec<_> = ["left", "right", "top", "bottom", "header", "footer"]
            .into_iter()
            .zip(vals)
            .map(|(a, v)| (a.into(), Some(v.into())))
            .collect();
        out = merge_elements(&out, "pageMargins", &attrs, after("<pageSetup"))?;
    }
    let setup: Vec<_> = [
        ("orientation", None),
        ("paperSize", None),
        ("scale", Some(100.0)),
        ("fitToWidth", Some(1.0)),
        ("fitToHeight", Some(1.0)),
    ]
    .into_iter()
    .filter_map(|(key, default)| {
        state.get(key).map(|value| {
            (
                key.into(),
                (default.is_none() || value.as_f64() != default).then(|| value_text(value)),
            )
        })
    })
    .collect();
    if !setup.is_empty() {
        out = merge_elements(&out, "pageSetup", &setup, after("<headerFooter"))?;
    }
    if let Some(v) = state.bool_f("fitToPage") {
        out = fit_to_page(&out, v)?;
    }
    if state.get("header").is_some() || state.get("footer").is_some() {
        out = header_footer(&out, state.get("header"), state.get("footer"))?;
    }
    if let Some(v) = state.get("rowBreaks") {
        out = breaks(&out, "rowBreaks", v, after("<colBreaks"))?;
    }
    if let Some(v) = state.get("colBreaks") {
        out = breaks(&out, "colBreaks", v, after("<customProperties"))?;
    }
    Ok(out)
}
pub(super) fn worksheets(state: &mut PlannerState, resolved: &Value) -> Result<(), String> {
    state.patch_sheets(resolved, "pageSetupStates", None, apply_sheet)
}

fn column_number(text: &str) -> Option<u64> {
    column_index(&text.to_ascii_uppercase()).map(|c| c as u64 + 1)
}

fn parse_titles(text: &str) -> Result<(Option<String>, Option<String>), String> {
    let rows = regex(r"^\$?(\d{1,7}):\$?(\d{1,7})$")?;
    let cols = regex(r"^\$?([A-Za-z]{1,3}):\$?([A-Za-z]{1,3})$")?;
    let invalid = || format!("Invalid print titles \"{text}\".");
    let (mut row, mut col) = (None, None);
    for part in text.split(',') {
        let part = part.trim_matches(jscompat::is_js_space);
        if let Some(m) = rows.try_exec(part).map_err(|e| e.to_string())? {
            let (a, b) = (m.get(1).unwrap_or(""), m.get(2).unwrap_or(""));
            if row.is_some() || a.parse::<u64>().ok() > b.parse::<u64>().ok() {
                return Err(invalid());
            }
            row = Some(format!("${a}:${b}"));
        } else if let Some(m) = cols.try_exec(part).map_err(|e| e.to_string())? {
            let (a, b) = (
                m.get(1).unwrap_or("").to_ascii_uppercase(),
                m.get(2).unwrap_or("").to_ascii_uppercase(),
            );
            if col.is_some() || column_number(&a) > column_number(&b) {
                return Err(invalid());
            }
            col = Some(format!("${a}:${b}"));
        } else {
            return Err(invalid());
        }
    }
    Ok((row, col))
}

fn absolute_area(area: &str) -> Result<String, String> {
    let invalid = || format!("Invalid print area \"{area}\".");
    let re = regex(r"^\$?([A-Z]+)\$?([1-9][0-9]*)$")?;
    let parts: Vec<_> = area.split(':').collect();
    if parts.is_empty() || parts.len() > 2 {
        return Err(invalid());
    }
    let mut result = Vec::new();
    for part in parts {
        let m = re
            .try_exec(part)
            .map_err(|e| e.to_string())?
            .ok_or_else(invalid)?;
        let (col, row) = (m.get(1).unwrap_or(""), m.get(2).unwrap_or(""));
        if col.len() > 3 || row.len() > 7 {
            result.push(part.to_owned());
        } else {
            result.push(format!("${col}${row}"));
        }
    }
    Ok(result.join(":"))
}

fn scoped_name(xml_text: &str, name: &str, index: usize) -> Result<Option<xml::Element>, String> {
    let idx = index.to_string();
    Ok(xml::root_elements(xml_text, "definedName")?
        .into_iter()
        .find(|el| {
            el.attribute("name") == Some(name) && el.attribute("localSheetId") == Some(&idx)
        }))
}

fn title_reference(
    xml_text: &str,
    quoted: &str,
    index: usize,
    titles: &str,
) -> Result<String, String> {
    let (incoming_rows, incoming_cols) = parse_titles(titles)?;
    let (mut old_rows, mut old_cols) = (None, None);
    if let Some(element) = scoped_name(xml_text, "_xlnm.Print_Titles", index)? {
        let old = decode_basic(&xml_text[element.open_end..element.close_start]);
        for item in old.split(',') {
            let part = item.rsplit('!').next().unwrap_or("").replace('$', "");
            if let Ok((rows, cols)) = parse_titles(part.trim()) {
                old_rows = old_rows.or(rows);
                old_cols = old_cols.or(cols);
            }
        }
    }
    let spans: Vec<_> = [incoming_cols.or(old_cols), incoming_rows.or(old_rows)]
        .into_iter()
        .flatten()
        .map(|span| format!("{quoted}!{span}"))
        .collect();
    if spans.is_empty() {
        return Err(format!("Invalid print titles \"{titles}\"."));
    }
    Ok(spans.join(","))
}

fn set_scoped_name(
    xml_text: &str,
    name: &str,
    index: usize,
    reference: Option<&str>,
) -> Result<String, String> {
    let out = match scoped_name(xml_text, name, index)? {
        Some(el) => splice(xml_text, el.start, el.end, ""),
        None => xml_text.to_owned(),
    };
    let Some(reference) = reference else {
        return Ok(out);
    };
    let element = format!(
        "<definedName name=\"{name}\" localSheetId=\"{index}\">{}</definedName>",
        escape_quot(reference)
    );
    if let Some(section) = first_element(&out, "definedNames")? {
        return Ok(if section.close_start == section.end {
            splice(
                &out,
                section.start,
                section.end,
                &format!("<definedNames>{element}</definedNames>"),
            )
        } else {
            insert_at(&out, section.open_end, &element)
        });
    }
    let at = first_element(&out, "externalReferences")?
        .or(first_element(&out, "functionGroups")?)
        .or(first_element(&out, "sheets")?)
        .map(|e| e.end)
        .ok_or("workbook.xml has no sheets section.")?;
    Ok(insert_at(
        &out,
        at,
        &format!("<definedNames>{element}</definedNames>"),
    ))
}

pub(super) fn print_names(state: &mut PlannerState, resolved: &Value) -> Result<(), String> {
    let names: Vec<_> = xml::root_elements(&state.workbook_xml, "sheet")?
        .into_iter()
        .filter_map(|el| el.attribute("name").map(str::to_owned))
        .collect();
    let renames = resolved
        .get("sheetPlan")
        .and_then(|plan| plan.arr_f("renames"))
        .unwrap_or(&[]);
    let (mut out, mut changed) = (state.workbook_xml.to_string(), false);
    for item in resolved.arr_or_empty("pageSetupStates") {
        if item.get("printArea").is_none() && item.get("printTitles").is_none() {
            continue;
        }
        let old = item.str_or("sheetName");
        let name = renames
            .iter()
            .find(|r| r.str_f("sheetName") == Some(old))
            .and_then(|r| r.str_f("newName"))
            .unwrap_or(old);
        let index = names
            .iter()
            .position(|n| n == name)
            .ok_or_else(|| format!("Sheet \"{name}\" was not found in the workbook."))?;
        let quoted = format!("'{}'", name.replace('\'', "''"));
        if let Some(area) = item.get("printArea") {
            let reference = (!area.is_null())
                .then(|| {
                    Ok::<_, String>(format!(
                        "{quoted}!{}",
                        absolute_area(area.as_str().unwrap_or(""))?
                    ))
                })
                .transpose()?;
            out = set_scoped_name(&out, "_xlnm.Print_Area", index, reference.as_deref())?;
        }
        if let Some(titles) = item.get("printTitles") {
            let reference = (!titles.is_null())
                .then(|| title_reference(&out, &quoted, index, titles.as_str().unwrap_or("")))
                .transpose()?;
            out = set_scoped_name(&out, "_xlnm.Print_Titles", index, reference.as_deref())?;
        }
        changed = true;
    }
    if changed {
        if let Some(section) = first_element(&out, "definedNames")?
            && (section.close_start == section.end
                || out[section.open_end..section.close_start].trim().is_empty())
        {
            out = splice(&out, section.start, section.end, "");
        }
        state.workbook_xml = Arc::new(out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_preserves_unmodified_header_variants_and_writes_breaks() {
        let xml = "<worksheet><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetData/><headerFooter differentOddEven=\"1\"><evenHeader>&amp;Cother</evenHeader></headerFooter></worksheet>";
        let state = serde_json::json!({"frozenRows":2,"frozenColumns":1,"header":{"center":"Page &P & stuff"},"rowBreaks":[9,3,9]});
        let out = apply_sheet(xml, &state).unwrap();
        assert!(out.contains("topLeftCell=\"B3\""));
        assert!(out.contains("<evenHeader>&amp;Cother</evenHeader>"));
        assert!(out.contains("&amp;CPage &amp;P &amp;&amp; stuff"));
        assert!(out.contains("<brk id=\"3\" max=\"16383\" man=\"1\"/><brk id=\"9\""));
    }
    #[test]
    fn names_keep_other_axis_and_validate_ranges() {
        let xml = "<workbook><sheets><sheet name=\"One\"/></sheets><definedNames><definedName name=\"_xlnm.Print_Titles\" localSheetId=\"0\">'One'!$1:$2</definedName></definedNames></workbook>";
        assert_eq!(
            title_reference(xml, "'One'", 0, "A:C").unwrap(),
            "'One'!$A:$C,'One'!$1:$2"
        );
        assert_eq!(absolute_area("A1:C10").unwrap(), "$A$1:$C$10");
        assert!(absolute_area("A:A").is_err());
        assert!(parse_titles("C:A").is_err());
    }
    #[test]
    fn print_names_follow_renamed_sheet_in_final_order() {
        let workbook = Arc::new("<workbook><sheets><sheet name=\"Other\"/><sheet name=\"New &amp; Name\"/></sheets><definedNames><definedName name=\"keep\">1</definedName></definedNames></workbook>".to_owned());
        let mut state = PlannerState {
            additions: Vec::new(),
            worksheets: Vec::new(),
            workbook_original: workbook.clone(),
            workbook_xml: workbook,
        };
        let request = serde_json::json!({
            "sheetPlan": {"renames":[{"sheetName":"Old","newName":"New & Name"}]},
            "pageSetupStates":[{"sheetName":"Old","printArea":"A1:B2","printTitles":"1:3"}]
        });
        print_names(&mut state, &request).unwrap();
        assert!(
            state.workbook_xml.contains(
                "name=\"_xlnm.Print_Area\" localSheetId=\"1\">'New &amp; Name'!$A$1:$B$2"
            )
        );
        assert!(
            state
                .workbook_xml
                .contains("name=\"_xlnm.Print_Titles\" localSheetId=\"1\">'New &amp; Name'!$1:$3")
        );
        assert!(state.workbook_xml.contains("name=\"keep\""));
    }
}
