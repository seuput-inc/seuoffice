pub(super) mod read;
use super::{
    package::PackageEditor,
    pivots::{allocate_part_path, append_relationship, relative_target},
    state::{PlannerState, resolve_rel_target},
    xml::{
        JsonExt, REL_NS, XML_DECL, decode_basic, ensure_root_xmlns_r, escape, find_all_spans,
        find_span, find_str, insert_at, insert_before_or_end, is_match, max_u64_cap, parse_rels,
        regex, regex_flags, rels_path, remove_rel_by_id, splice, strip_empty_block,
    },
};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

const X14_NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const SLICER_REL: &str = "http://schemas.microsoft.com/office/2007/relationships/slicer";
const SLICER_CACHE_REL: &str = "http://schemas.microsoft.com/office/2007/relationships/slicerCache";
const DRAWING_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
const PIVOT_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable";
const CACHE_EXT_URI: &str = "{725AE2AE-9491-48be-B2B4-4EB974FC3084}";

pub(super) struct SlicerItem {
    pub x: serde_json::Number,
    pub selected: bool,
}

const ATTR_PAT: &str = r#"([A-Za-z_][\w.:-]*)\s*=\s*("[^"]*"|'[^']*')"#;

fn retained_attributes(tag: &str, skip: &[&str]) -> Result<(String, bool), String> {
    let (mut result, mut cross_filter) = (String::new(), false);
    for attr in regex(ATTR_PAT)?.try_find_iter(tag) {
        let attr = attr.map_err(|e| e.to_string())?;
        let Some(name) = attr.get(1) else { continue };
        if skip.contains(&name) {
            continue;
        }
        cross_filter |= name == "crossFilter";
        result.push_str(&format!(" {name}={}", attr.get(2).unwrap_or("")));
    }
    Ok((result, cross_filter))
}

fn attribute(tag: &str, name: &str) -> Result<Option<String>, String> {
    for attr in regex(ATTR_PAT)?.try_find_iter(tag) {
        let attr = attr.map_err(|e| e.to_string())?;
        if attr.get(1) == Some(name) {
            let raw = attr.get(2).unwrap_or("");
            return Ok(Some(decode_basic(&raw[1..raw.len() - 1])));
        }
    }
    Ok(None)
}

struct Control {
    name: String,
    cache: String,
    caption: String,
    attributes: String,
    inner: String,
    require_row_height: bool,
}

fn read_controls(xml: &str) -> Result<Vec<Control>, String> {
    let re = regex(r#"<slicer\b[^>]*?(\/?)>"#)?;
    let (mut controls, mut consumed) = (Vec::new(), 0);
    for tag in re.try_find_iter(xml) {
        let tag = tag.map_err(|e| e.to_string())?;
        if tag.start() < consumed {
            continue;
        }
        let inner = if tag.get(1) == Some("/") {
            consumed = tag.end();
            ""
        } else if let Some(end) = xml[tag.end()..].find("</slicer>") {
            consumed = tag.end() + end + "</slicer>".len();
            &xml[tag.end()..tag.end() + end]
        } else {
            break;
        };
        let (Some(name), Some(cache)) = (
            attribute(tag.as_str(), "name")?,
            attribute(tag.as_str(), "cache")?,
        ) else {
            continue;
        };
        let caption = attribute(tag.as_str(), "caption")?.unwrap_or_else(|| name.clone());
        let (attributes, _) = retained_attributes(tag.as_str(), &["name", "cache", "caption"])?;
        controls.push(Control {
            name,
            cache,
            caption,
            attributes,
            inner: inner.to_owned(),
            require_row_height: false,
        });
    }
    Ok(controls)
}

fn serialize_control(control: &Control) -> String {
    let row_height = if control.require_row_height && !control.attributes.contains("rowHeight=") {
        " rowHeight=\"241300\""
    } else {
        ""
    };
    let start = format!(
        "<slicer name=\"{}\" cache=\"{}\" caption=\"{}\"{}{row_height}",
        escape(&control.name),
        escape(&control.cache),
        escape(&control.caption),
        control.attributes,
    );
    if control.inner.is_empty() {
        format!("{start}/>")
    } else {
        format!("{start}>{}</slicer>", control.inner)
    }
}

fn render_slicers(existing: &str, controls: &[Control]) -> Result<String, String> {
    let root = find_str(existing, r#"<slicers\b[^>]*>"#)?.unwrap_or("");
    let (attributes, _) = retained_attributes(root, &["xmlns"])?;
    let content: String = controls.iter().map(serialize_control).collect();
    Ok(format!(
        "{XML_DECL}<slicers xmlns=\"{X14_NS}\"{attributes}>{content}</slicers>"
    ))
}

/// Replace a single control while preserving other controls and their children.
pub(super) fn upsert_slicer_control(
    existing: Option<&str>,
    name: &str,
    cache: &str,
    caption: &str,
) -> Result<String, String> {
    let xml = existing.unwrap_or("");
    let mut controls = read_controls(xml)?;
    let previous = controls.iter().find(|c| c.name == name);
    let updated = Control {
        name: name.to_owned(),
        cache: cache.to_owned(),
        caption: caption.to_owned(),
        attributes: previous.map(|c| c.attributes.clone()).unwrap_or_default(),
        inner: previous.map(|c| c.inner.clone()).unwrap_or_default(),
        require_row_height: true,
    };
    if let Some(index) = controls.iter().position(|c| c.name == name) {
        controls[index] = updated;
    } else {
        controls.push(updated);
    }
    render_slicers(xml, &controls)
}

pub(super) fn remove_slicer_control(existing: &str, name: &str) -> Result<(String, bool), String> {
    let mut controls = read_controls(existing)?;
    controls.retain(|c| c.name != name);
    let empty = controls.is_empty();
    Ok((render_slicers(existing, &controls)?, empty))
}

pub(super) fn build_slicer_cache_xml(
    cache_name: &str,
    source_name: &str,
    tab_id: u64,
    pivot_name: &str,
    x14_pivot_cache_id: u64,
    items: &[SlicerItem],
    existing: Option<&str>,
) -> Result<String, String> {
    let existing = existing.unwrap_or("");
    let root = find_str(existing, r#"<slicerCacheDefinition\b[^>]*>"#)?.unwrap_or("");
    let (root_attrs, _) = retained_attributes(root, &["name", "sourceName", "xmlns", "xmlns:r"])?;
    let tabular = find_str(existing, r#"<tabular\b[^>]*>"#)?.unwrap_or("");
    let (mut tabular_attrs, has_cross_filter) = retained_attributes(tabular, &["pivotCacheId"])?;
    if !has_cross_filter {
        tabular_attrs.push_str(" crossFilter=\"showItemsWithDataAtTop\"");
    }
    let ext = match (existing.find("<extLst"), existing.rfind("</extLst>")) {
        (Some(start), Some(end)) if end > start => &existing[start..end + "</extLst>".len()],
        _ => "",
    };
    let pivot_tables = match find_str(
        existing,
        r#"<pivotTables\b[^>]*?(?:/>|>[\s\S]*?</pivotTables>)"#,
    )? {
        Some(block) => block.to_owned(),
        None => format!(
            "<pivotTables><pivotTable tabId=\"{tab_id}\" name=\"{}\"/></pivotTables>",
            escape(pivot_name)
        ),
    };
    let item_xml: String = items
        .iter()
        .map(|item| {
            format!(
                "<i x=\"{}\"{}/>",
                item.x,
                if item.selected { " s=\"1\"" } else { "" }
            )
        })
        .collect();
    Ok(format!(
        "{XML_DECL}<slicerCacheDefinition xmlns=\"{X14_NS}\" xmlns:r=\"{REL_NS}\"{root_attrs} name=\"{}\" sourceName=\"{}\">{pivot_tables}<data><tabular pivotCacheId=\"{x14_pivot_cache_id}\"{tabular_attrs}><items count=\"{}\">{item_xml}</items></tabular></data>{ext}</slicerCacheDefinition>",
        escape(cache_name),
        escape(source_name),
        items.len()
    ))
}

pub(super) fn add_slicer_defined_name(xml: &str, cache_name: &str) -> Result<String, String> {
    let escaped = escape(cache_name);
    let element = format!("<definedName name=\"{escaped}\">#N/A</definedName>");
    let entries = regex(r#"<definedName\b[^>]*\bname="([^"]*)"[^>]*>[^<]*</definedName>"#)?;
    for entry in entries.try_find_iter(xml) {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.get(1) == Some(escaped.as_str()) {
            return Ok(splice(xml, entry.start(), entry.end(), &element));
        }
    }
    if let Some((a, b)) = find_span(xml, r#"<definedNames\b[^>]*/>"#)? {
        return Ok(splice(
            xml,
            a,
            b,
            &format!("<definedNames>{element}</definedNames>"),
        ));
    }
    if let Some(index) = xml.rfind("</definedNames>") {
        return Ok(insert_at(xml, index, &element));
    }
    let sheets_end = xml
        .rfind("</sheets>")
        .ok_or("The workbook part is malformed.")?
        + "</sheets>".len();
    let wb_end = xml
        .rfind("</workbook>")
        .ok_or("The workbook part is malformed.")?;
    let index = find_span(
        &xml[sheets_end..],
        r"<(?:calcPr|oleSize|customWorkbookViews|pivotCaches|smartTagPr|smartTagTypes|webPublishing|fileRecoveryPr|webPublishObjects|extLst)",
    )?
    .map_or(wb_end, |(a, _)| (sheets_end + a).min(wb_end));
    Ok(insert_at(
        xml,
        index,
        &format!("<definedNames>{element}</definedNames>"),
    ))
}

pub(super) fn remove_slicer_defined_name(xml: &str, cache_name: &str) -> Result<String, String> {
    let escaped = escape(cache_name);
    let entries = regex(r#"<definedName\b[^>]*\bname="([^"]*)"[^>]*>[^<]*</definedName>\s*"#)?;
    let mut patched = xml.to_owned();
    for entry in entries.try_find_iter(xml) {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.get(1) == Some(escaped.as_str()) {
            patched = splice(xml, entry.start(), entry.end(), "");
            break;
        }
    }
    Ok(strip_empty_block(&patched, "definedNames"))
}

struct ExtWiring {
    uri: &'static str,
    container: &'static str,
    item: &'static str,
}

const WORKBOOK_WIRING: ExtWiring = ExtWiring {
    uri: "{BBE1A952-AA13-448e-AADC-164F8A28A991}",
    container: "slicerCaches",
    item: "slicerCache",
};
const WORKSHEET_WIRING: ExtWiring = ExtWiring {
    uri: "{A8765BA9-456A-4dab-B4F3-ACF838C121DE}",
    container: "slicerList",
    item: "slicer",
};

fn find_ext_block(xml: &str, uri: &str) -> Result<Option<(usize, usize, usize)>, String> {
    let target = uri.to_ascii_lowercase();
    for ext in regex_flags(r#"<ext\b[^>]*>"#, "i")?.try_find_iter(xml) {
        let ext = ext.map_err(|e| e.to_string())?;
        if attribute(ext.as_str(), "uri")?
            .as_deref()
            .map(str::to_ascii_lowercase)
            == Some(target.clone())
        {
            let end = xml[ext.end()..]
                .find("</ext>")
                .map(|p| p + ext.end())
                .ok_or("A slicer ext element is malformed.")?;
            return Ok(Some((ext.start(), ext.end(), end)));
        }
    }
    Ok(None)
}

fn add_ext_ref(xml: &str, root: &str, wiring: &ExtWiring, rel_id: &str) -> Result<String, String> {
    let entry = format!("<x14:{} r:id=\"{rel_id}\"/>", wiring.item);
    let container = format!("x14:{}", wiring.container);
    if let Some((start, _, end)) = find_ext_block(xml, wiring.uri)? {
        let block = &xml[start..end];
        if block.contains(&format!("r:id=\"{rel_id}\"")) {
            return Ok(xml.to_owned());
        }
        let close = format!("</{container}>");
        let patched = match block.rfind(&close) {
            Some(at) => insert_at(block, at, &entry),
            None => format!("{block}<{container}>{entry}</{container}>"),
        };
        return Ok(splice(xml, start, end, &patched));
    }
    let element = format!(
        "<ext uri=\"{}\" xmlns:x14=\"{X14_NS}\" xmlns:r=\"{REL_NS}\"><{container}>{entry}</{container}></ext>",
        wiring.uri
    );
    insert_root_ext(xml, root, &element)
}

fn remove_ext_ref(xml: &str, wiring: &ExtWiring, rel_id: &str) -> Result<String, String> {
    let Some((start, open_end, end)) = find_ext_block(xml, wiring.uri)? else {
        return Ok(xml.to_owned());
    };
    let block = &xml[start..end];
    let item_re = regex(&format!(r#"<x14:{}\b[^>]*/>\s*"#, wiring.item))?;
    let mut stripped = None;
    for item in item_re.try_find_iter(block) {
        let item = item.map_err(|e| e.to_string())?;
        if attribute(item.as_str(), "r:id")?.as_deref() == Some(rel_id) {
            stripped = Some(splice(block, item.start(), item.end(), ""));
            break;
        }
    }
    let Some(mut inner) = stripped else {
        return Ok(xml.to_owned());
    };
    if let Some((open, open_tag_end)) =
        find_span(&inner, &format!(r#"<x14:{}\b[^>]*>"#, wiring.container))?
    {
        let close_tag = format!("</x14:{}>", wiring.container);
        // look past the container's own start tag: the item name prefixes it
        // (`<x14:slicerList>` starts with `<x14:slicer`)
        if let Some(close) = inner.rfind(&close_tag)
            && close >= open_tag_end
            && find_span(
                &inner[open_tag_end..close],
                &format!(r#"<x14:{}\b"#, wiring.item),
            )?
            .is_none()
        {
            inner = splice(&inner, open, close + close_tag.len(), "");
        }
    }
    let replacement = if inner[open_end - start..].trim().is_empty() {
        String::new()
    } else {
        format!("{inner}</ext>")
    };
    let patched = splice(xml, start, end + "</ext>".len(), &replacement);
    Ok(if replacement.is_empty() {
        strip_empty_block(&patched, "extLst")
    } else {
        patched
    })
}

fn insert_root_ext(xml: &str, root: &str, element: &str) -> Result<String, String> {
    let tags = regex(
        r#"<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<!DOCTYPE\b[\s\S]*?>|</?[A-Za-z_][\w:.-]*(?:[^>"']|"[^"]*"|'[^']*')*/?>"#,
    )?;
    let (mut stack, mut ext, mut ext_open): (Vec<String>, _, _) = (Vec::new(), None, None);
    for token in tags.try_find_iter(xml) {
        let token = token.map_err(|e| e.to_string())?;
        let tag = token.as_str();
        if tag.starts_with("<!--") || tag.starts_with("<![CDATA[") || tag.starts_with("<?") {
            continue;
        }
        if tag.starts_with("<!") {
            return Err("The host element is malformed.".into());
        }
        let closing = tag.starts_with("</");
        let tag_name = tag[1 + usize::from(closing)..]
            .split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
            .next()
            .filter(|s| !s.is_empty())
            .ok_or("The host element is malformed.")?
            .to_owned();
        if closing {
            if stack.pop().as_deref() != Some(tag_name.as_str()) {
                return Err("The host element is malformed.".into());
            }
            if stack.len() == 1
                && tag_name == "extLst"
                && let Some(open) = ext_open
            {
                ext = Some((open, token.start(), false));
            }
            if stack.is_empty() {
                return Ok(match ext {
                    None => insert_at(xml, token.start(), &format!("<extLst>{element}</extLst>")),
                    Some((open, close, true)) => {
                        splice(xml, open, close, &format!("<extLst>{element}</extLst>"))
                    }
                    Some((_, close, false)) => insert_at(xml, close, element),
                });
            }
        } else {
            if stack.is_empty() && tag_name != root {
                return Err("The host element is malformed.".into());
            }
            if stack.len() == 1 && tag_name == "extLst" {
                if tag.ends_with("/>") {
                    ext = Some((token.start(), token.end(), true));
                } else {
                    ext_open = Some(token.start());
                }
            }
            if !tag.ends_with("/>") {
                stack.push(tag_name);
            }
        }
    }
    Err("The host element is malformed.".into())
}

fn add_control_frame_xml(xml: &str, name: &str) -> Result<String, String> {
    for tag in regex(r#"<sle:slicer\b[^>]*>"#)?.try_find_iter(xml) {
        if tag
            .map_err(|e| e.to_string())?
            .as_str()
            .contains(&format!("name=\"{name}\""))
        {
            return Ok(xml.to_owned());
        }
    }
    let count = find_all_spans(xml, r#"<xdr:twoCellAnchor\b"#)?.len() as u64;
    let (col, row) = (8 + (count % 4) * 4, 2 + (count / 4) * 14);
    let marker = |c, r| {
        format!(
            "<xdr:col>{c}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{r}</xdr:row><xdr:rowOff>0</xdr:rowOff>"
        )
    };
    let max = max_u64_cap(xml, r#"<xdr:cNvPr\b[^>]*\bid="(\d+)""#, 1)?;
    let id = max.checked_add(1).ok_or("Drawing id overflow.")?;
    let fallback = max.checked_add(2).ok_or("Drawing id overflow.")?;
    let escaped = escape(name);
    let frame = format!(
        concat!(
            "<xdr:twoCellAnchor editAs=\"oneCell\"><xdr:from>{}</xdr:from><xdr:to>{}</xdr:to>",
            "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">",
            "<mc:Choice xmlns:sle=\"http://schemas.microsoft.com/office/drawing/2010/slicer\" Requires=\"sle\">",
            "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"{escaped}\"/>",
            "<xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm>",
            "<a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/drawing/2010/slicer\">",
            "<sle:slicer xmlns:sle=\"http://schemas.microsoft.com/office/drawing/2010/slicer\" name=\"{escaped}\"/>",
            "</a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice>",
            "<mc:Fallback><xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"{fallback}\" name=\"{escaped} Fallback\"/>",
            "<xdr:cNvSpPr/><xdr:nvPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></a:xfrm>",
            "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></xdr:spPr>",
            "<xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></xdr:txBody>",
            "</xdr:sp></mc:Fallback></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>"
        ),
        marker(col, row),
        marker(col + 3, row + 12),
        id = id,
        escaped = escaped,
        fallback = fallback,
    );
    Ok(xml.replacen("</xdr:wsDr>", &format!("{frame}</xdr:wsDr>"), 1))
}

fn ensure_control_frame(
    pkg: &mut PackageEditor<'_>,
    sheet: &str,
    name: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let drawing = ensure_sheet_drawing(pkg, sheet, touched)?;
    let xml = pkg.read_text(&drawing)?;
    let updated = add_control_frame_xml(&xml, name)?;
    pkg.write_if_changed(&drawing, &xml, updated, touched)
}

pub(super) fn ensure_sheet_drawing(
    pkg: &mut PackageEditor<'_>,
    sheet: &str,
    touched: &mut HashSet<String>,
) -> Result<String, String> {
    let rels = rels_path(sheet);
    if let Some(xml) = pkg.read_optional(&rels)? {
        for rel in parse_rels(&xml)? {
            if rel.kind == DRAWING_REL && !rel.target.is_empty() && !rel.id.is_empty() {
                return resolve_rel_target(sheet, &rel.target);
            }
        }
    }
    let path = allocate_part_path(pkg, "xl/drawings/drawing", ".xml")?;
    pkg.add_touched(&path, format!("{XML_DECL}<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"></xdr:wsDr>"), touched);
    pkg.ensure_override(
        &path,
        "application/vnd.openxmlformats-officedocument.drawing+xml",
        touched,
    )?;
    let rel_id = append_relationship(
        pkg,
        &rels,
        DRAWING_REL,
        &relative_target(sheet, &path),
        false,
    )?;
    touched.insert(rels);
    let xml = pkg.read_text(sheet)?;
    if is_match(&xml, r#"<drawing[\s/>]"#)? {
        return Err(format!(
            "{sheet} already has a drawing element but no drawing rel."
        ));
    }
    let sheet_xml = ensure_root_xmlns_r(&xml, REL_NS)?;
    let sheet_xml = insert_before_or_end(
        &sheet_xml,
        &format!("<drawing r:id=\"{}\"/>", escape(&rel_id)),
        r#"<(?:legacyDrawing|legacyDrawingHF|picture|oleObjects|controls|webPublishItems|tableParts|extLst)[\s/>]"#,
        "</worksheet>",
        &format!("{sheet} has no closing worksheet tag."),
    )?;
    pkg.write_touched(sheet, sheet_xml, touched)?;
    Ok(path)
}

fn remove_control_frame(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
    name: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(xml) = pkg.read_optional(&rels_path(worksheet))? else {
        return Ok(());
    };
    let drawing = parse_rels(&xml)?
        .into_iter()
        .find(|r| r.kind == DRAWING_REL && !r.target.is_empty())
        .map(|r| resolve_rel_target(worksheet, &r.target))
        .transpose()?;
    let Some(drawing) = drawing else {
        return Ok(());
    };
    let Some(xml) = pkg.read_optional(&drawing)? else {
        return Ok(());
    };
    let anchors = regex(r#"<xdr:twoCellAnchor\b[^>]*>[\s\S]*?</xdr:twoCellAnchor>\s*"#)?;
    let tags = regex(r#"<sle:slicer\b[^>]*/>"#)?;
    for anchor in anchors.try_find_iter(&xml) {
        let anchor = anchor.map_err(|e| e.to_string())?;
        for tag in tags.try_find_iter(anchor.as_str()) {
            if tag
                .map_err(|e| e.to_string())?
                .as_str()
                .contains(&format!("name=\"{name}\""))
            {
                return pkg.write_touched(
                    &drawing,
                    splice(&xml, anchor.start(), anchor.end(), ""),
                    touched,
                );
            }
        }
    }
    Ok(())
}

fn find_relationship(
    xml: &str,
    kind: &str,
    from: &str,
    part: &str,
) -> Result<Option<String>, String> {
    for rel in parse_rels(xml)? {
        if rel.kind == kind
            && !rel.id.is_empty()
            && !rel.target.is_empty()
            && resolve_rel_target(from, &rel.target)? == part
        {
            return Ok(Some(rel.id));
        }
    }
    Ok(None)
}

fn append_or_reuse_relationship(
    pkg: &mut PackageEditor<'_>,
    rels_path: &str,
    kind: &str,
    from: &str,
    part: &str,
    touched: &mut HashSet<String>,
) -> Result<String, String> {
    if let Some(xml) = pkg.read_optional(rels_path)?
        && let Some(id) = find_relationship(&xml, kind, from, part)?
    {
        return Ok(id);
    }
    let id = append_relationship(pkg, rels_path, kind, &relative_target(from, part), false)?;
    touched.insert(rels_path.to_owned());
    Ok(id)
}

fn ensure_worksheet_ref(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
    part: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let rels = rels_path(worksheet);
    let id = append_or_reuse_relationship(pkg, &rels, SLICER_REL, worksheet, part, touched)?;
    let xml = pkg.read_text(worksheet)?;
    let updated = add_ext_ref(&xml, "worksheet", &WORKSHEET_WIRING, &id)?;
    pkg.write_if_changed(worksheet, &xml, updated, touched)
}

fn cache_definition_paths(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
) -> Result<Vec<(u64, String)>, String> {
    let Some(rels) = pkg.read_optional("xl/_rels/workbook.xml.rels")? else {
        return Ok(Vec::new());
    };
    let rel_entries = parse_rels(&rels)?;
    let mut result = Vec::new();
    for cache in regex(r#"<pivotCache\b[^>]*>"#)?.try_find_iter(workbook) {
        let cache = cache.map_err(|e| e.to_string())?;
        let Some(id) = attribute(cache.as_str(), "cacheId")?.and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        let Some(rel_id) = attribute(cache.as_str(), "r:id")? else {
            continue;
        };
        if let Some(rel) = rel_entries
            .iter()
            .find(|r| r.id == rel_id && !r.target.is_empty())
        {
            result.push((id, resolve_rel_target("xl/workbook.xml", &rel.target)?));
        }
    }
    Ok(result)
}

fn find_cache_ext(xml: &str, trailing_ws: bool) -> Result<Option<(usize, usize)>, String> {
    let Some((start, _, end)) = find_ext_block(xml, CACHE_EXT_URI)? else {
        return Ok(None);
    };
    let mut stop = end + "</ext>".len();
    if trailing_ws {
        stop += xml[stop..].len() - xml[stop..].trim_start().len();
    }
    Ok(Some((start, stop)))
}

fn x14_cache_id(xml: &str) -> Result<Option<u64>, String> {
    let Some((start, end)) = find_cache_ext(xml, false)? else {
        return Ok(None);
    };
    if let Some(tag) = find_str(&xml[start..end], r#"<x14:pivotCacheDefinition\b[^>]*>"#)? {
        return Ok(attribute(tag, "pivotCacheId")?
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|id| *id > 0));
    }
    Ok(None)
}

pub(super) fn ensure_pivot_cache_slicer_ext(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    cache_id: u64,
    touched: &mut HashSet<String>,
) -> Result<u64, String> {
    let paths = cache_definition_paths(pkg, workbook)?;
    let path = paths
        .iter()
        .find(|(id, _)| *id == cache_id)
        .map(|(_, path)| path.clone())
        .ok_or_else(|| format!("No pivotCacheDefinition carries cacheId {cache_id}."))?;
    let xml = pkg.read_text(&path)?;
    let id = match x14_cache_id(&xml)? {
        Some(id) => id,
        None => {
            let mut max = 0_u64;
            for (_, p) in &paths {
                if let Some(text) = pkg.read_optional(p)? {
                    max = max.max(x14_cache_id(&text)?.unwrap_or(0));
                }
            }
            max.checked_add(1).ok_or("Slicer cache id overflow.")?
        }
    };
    let element = format!(
        "<ext uri=\"{CACHE_EXT_URI}\" xmlns:x14=\"{X14_NS}\"><x14:pivotCacheDefinition pivotCacheId=\"{id}\"/></ext>"
    );
    let patched = if let Some((start, end)) = find_cache_ext(&xml, false)? {
        splice(&xml, start, end, &element)
    } else if xml.contains("</pivotCacheDefinition>") {
        insert_root_ext(&xml, "pivotCacheDefinition", &element)
            .map_err(|_| format!("Pivot cache definition {path} is malformed."))?
    } else {
        let (start, end) = find_span(&xml, r#"<pivotCacheDefinition\b[^>]*?/>"#)?
            .ok_or_else(|| format!("Pivot cache definition {path} is malformed."))?;
        let opened = &xml[start..end - 2];
        splice(
            &xml,
            start,
            end,
            &format!("{opened}><extLst>{element}</extLst></pivotCacheDefinition>"),
        )
    };
    pkg.write_touched(&path, patched, touched)?;
    Ok(id)
}

fn pivot_binding(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    pivot: &str,
) -> Result<(u64, String, u64), String> {
    if !pkg.has(pivot)? {
        return Err(format!(
            "Slicer pivot part {pivot} is missing from the workbook."
        ));
    }
    let pivot_xml = pkg.read_text(pivot)?;
    let name = attribute(&pivot_xml, "name")?
        .ok_or_else(|| format!("Pivot part {pivot} has no pivot table name."))?;
    let cache_id = attribute(&pivot_xml, "cacheId")?
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| format!("Pivot part {pivot} has no cacheId."))?;
    let mut host = None;
    for path in pkg.xml_parts_in("xl/worksheets/")? {
        if let Some(xml) = pkg.read_optional(&rels_path(&path))?
            && find_relationship(&xml, PIVOT_REL, &path, pivot)?.is_some()
        {
            host = Some(path);
            break;
        }
    }
    let host = host.ok_or_else(|| format!("Pivot part {pivot} is not hosted by any worksheet."))?;
    let workbook_rels = pkg
        .read_optional("xl/_rels/workbook.xml.rels")?
        .map(|xml| parse_rels(&xml))
        .transpose()?
        .unwrap_or_default();
    for sheet in regex(r#"<sheet\b[^>]*>"#)?.try_find_iter(workbook) {
        let sheet = sheet.map_err(|e| e.to_string())?;
        let (Some(id), Some(rel_id)) = (
            attribute(sheet.as_str(), "sheetId")?,
            attribute(sheet.as_str(), "r:id")?,
        ) else {
            continue;
        };
        let Some(rel) = workbook_rels
            .iter()
            .find(|r| r.id == rel_id && !r.target.is_empty())
        else {
            continue;
        };
        if resolve_rel_target("xl/workbook.xml", &rel.target)? != host {
            continue;
        }
        let tab_id = id
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| format!("Sheet {host} carries no usable sheetId."))?;
        return Ok((tab_id, name, cache_id));
    }
    Err(format!("The workbook does not list a sheet for {host}."))
}

pub(super) struct SlicerControl<'a> {
    pub worksheet_path: &'a str,
    pub pivot_path: &'a str,
    pub source_name: &'a str,
    pub caption: &'a str,
    pub name: Option<&'a str>,
    pub part_path: Option<&'a str>,
    pub cache_path: Option<&'a str>,
    pub cache_name: Option<&'a str>,
    pub items: &'a [SlicerItem],
}

fn sanitized_name(value: &str) -> String {
    let mut result: String = value
        .encode_utf16()
        .map(|u| {
            if u <= 127 && ((u as u8).is_ascii_alphanumeric() || u == b'_' as u16) {
                u as u8 as char
            } else {
                '_'
            }
        })
        .collect();
    if result.starts_with(|ch: char| ch.is_ascii_digit() || ch == '_') {
        result.insert(0, 'S');
    }
    result.truncate(200);
    if result.is_empty() {
        "Field".to_owned()
    } else {
        result
    }
}

fn unique_name(base: &str, taken: &mut HashSet<String>) -> String {
    if taken.insert(base.to_owned()) {
        return base.to_owned();
    }
    for index in 2_u64.. {
        let candidate = format!("{base}_{index}");
        if taken.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!()
}

fn existing_slicer_part(
    pkg: &mut PackageEditor<'_>,
    sheet: &str,
) -> Result<Option<String>, String> {
    let Some(xml) = pkg.read_optional(&rels_path(sheet))? else {
        return Ok(None);
    };
    for rel in parse_rels(&xml)? {
        if rel.kind == SLICER_REL && !rel.target.is_empty() {
            let path = resolve_rel_target(sheet, &rel.target)?;
            if pkg.has(&path)? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

pub(super) fn collect_slicer_names(
    pkg: &mut PackageEditor<'_>,
) -> Result<(HashSet<String>, HashSet<String>), String> {
    let (mut controls, mut caches) = (HashSet::new(), HashSet::new());
    for path in pkg.paths()? {
        if !path.ends_with(".xml") {
            continue;
        }
        if path.starts_with("xl/slicers/") {
            for control in read_controls(&pkg.read_text(&path)?)? {
                controls.insert(control.name);
            }
        } else if path.starts_with("xl/slicerCaches/") {
            let xml = pkg.read_text(&path)?;
            if let Some(tag) = find_str(&xml, r#"<slicerCacheDefinition\b[^>]*>"#)?
                && let Some(name) = attribute(tag, "name")?
            {
                caches.insert(name);
            }
        }
    }
    Ok((controls, caches))
}

fn write_slicer(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    control: &SlicerControl<'_>,
    touched: &mut HashSet<String>,
    taken_controls: &mut HashSet<String>,
    taken_caches: &mut HashSet<String>,
) -> Result<String, String> {
    if !pkg.has(control.worksheet_path)? {
        return Err(format!(
            "Slicer host worksheet {} is missing.",
            control.worksheet_path
        ));
    }
    let (tab_id, pivot_name, workbook_cache_id) = pivot_binding(pkg, workbook, control.pivot_path)?;
    let x14_cache_id = ensure_pivot_cache_slicer_ext(pkg, workbook, workbook_cache_id, touched)?;
    let part_path = match control.part_path {
        Some(path) => path.to_owned(),
        None => match existing_slicer_part(pkg, control.worksheet_path)? {
            Some(path) => path,
            None => allocate_part_path(pkg, "xl/slicers/slicer", ".xml")?,
        },
    };
    let cache_path = match control.cache_path {
        Some(path) => path.to_owned(),
        None => allocate_part_path(pkg, "xl/slicerCaches/slicerCache", ".xml")?,
    };
    let cache_name = control.cache_name.map(str::to_owned).unwrap_or_else(|| {
        unique_name(
            &format!("Slicer_{}", sanitized_name(control.source_name)),
            taken_caches,
        )
    });
    let name = control.name.map(str::to_owned).unwrap_or_else(|| {
        let base = if control.caption.is_empty() {
            control.source_name
        } else {
            control.caption
        };
        unique_name(&sanitized_name(base), taken_controls)
    });
    let old_part = pkg.read_optional(&part_path)?;
    let old_cache = pkg.read_optional(&cache_path)?;
    let cache = build_slicer_cache_xml(
        &cache_name,
        control.source_name,
        tab_id,
        &pivot_name,
        x14_cache_id,
        control.items,
        old_cache.as_deref().map(String::as_str),
    )?;
    pkg.upsert_touched(&cache_path, cache, old_cache.is_some(), touched)?;
    pkg.ensure_override(
        &cache_path,
        "application/vnd.ms-excel.slicerCache+xml",
        touched,
    )?;
    let id = append_or_reuse_relationship(
        pkg,
        "xl/_rels/workbook.xml.rels",
        SLICER_CACHE_REL,
        "xl/workbook.xml",
        &cache_path,
        touched,
    )?;
    let workbook = add_ext_ref(workbook, "workbook", &WORKBOOK_WIRING, &id)?;
    let workbook = add_slicer_defined_name(&workbook, &cache_name)?;
    let part = upsert_slicer_control(
        old_part.as_deref().map(String::as_str),
        &name,
        &cache_name,
        control.caption,
    )?;
    pkg.upsert_touched(&part_path, part, old_part.is_some(), touched)?;
    pkg.ensure_override(&part_path, "application/vnd.ms-excel.slicer+xml", touched)?;
    ensure_worksheet_ref(pkg, control.worksheet_path, &part_path, touched)?;
    ensure_control_frame(pkg, control.worksheet_path, &name, touched)?;
    Ok(workbook)
}

fn remove_pivot_cache_slicer_ext(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    bound_id: u64,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for path in pkg.xml_parts_in("xl/slicerCaches/")? {
        let xml = pkg.read_text(&path)?;
        let tag = find_str(&xml, r#"<tabular\b[^>]*>"#)?.unwrap_or("");
        if attribute(tag, "pivotCacheId")?.and_then(|v| v.parse::<u64>().ok()) == Some(bound_id) {
            return Ok(());
        }
    }
    for (_, path) in cache_definition_paths(pkg, workbook)? {
        let Some(xml) = pkg.read_optional(&path)? else {
            continue;
        };
        if x14_cache_id(&xml)? != Some(bound_id) {
            continue;
        }
        let patched = match find_cache_ext(&xml, true)? {
            Some((start, end)) => strip_empty_block(&splice(&xml, start, end, ""), "extLst"),
            None => strip_empty_block(&xml, "extLst"),
        };
        pkg.write_if_changed(&path, &xml, patched, touched)?;
        return Ok(());
    }
    Ok(())
}

pub(super) struct SlicerRemoval<'a> {
    pub part_path: &'a str,
    pub cache_path: &'a str,
}

fn remove_slicer(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    removal: &SlicerRemoval<'_>,
    touched: &mut HashSet<String>,
) -> Result<String, String> {
    let part = pkg.read_optional(removal.part_path)?;
    let cache = pkg.read_optional(removal.cache_path)?;
    let part_xml = part.as_deref().map_or("", String::as_str);
    let cache_xml = cache.as_deref().map_or("", String::as_str);
    let cache_name = attribute(
        find_str(cache_xml, r#"<slicerCacheDefinition\b[^>]*>"#)?.unwrap_or(""),
        "name",
    )?;
    let controls = read_controls(part_xml)?;
    let target = cache_name
        .as_ref()
        .and_then(|n| controls.iter().find(|c| &c.cache == n))
        .map(|c| c.name.clone());
    let remaining = target.as_ref().map_or(controls.len(), |n| {
        controls.iter().filter(|c| &c.name != n).count()
    });
    let bound_id = attribute(
        find_str(cache_xml, r#"<tabular\b[^>]*>"#)?.unwrap_or(""),
        "pivotCacheId",
    )?
    .and_then(|id| id.parse::<u64>().ok());
    let mut hosts = Vec::new();
    for path in pkg.xml_parts_in("xl/worksheets/")? {
        let rels = rels_path(&path);
        if let Some(xml) = pkg.read_optional(&rels)?
            && let Some(id) = find_relationship(&xml, SLICER_REL, &path, removal.part_path)?
        {
            hosts.push((path, rels, id));
        }
    }
    for (host, rels, id) in hosts {
        if let Some(name) = &target {
            remove_control_frame(pkg, &host, name, touched)?;
        }
        if remaining == 0 {
            let relationships = pkg.read_text(&rels)?;
            pkg.write_touched(&rels, remove_rel_by_id(&relationships, &id)?, touched)?;
            if let Some(xml) = pkg.read_optional(&host)? {
                let patched = remove_ext_ref(&xml, &WORKSHEET_WIRING, &id)?;
                pkg.write_if_changed(&host, &xml, patched, touched)?;
            }
        }
    }
    if let Some(name) = &target {
        if remaining > 0 {
            let (patched, _) = remove_slicer_control(part_xml, name)?;
            pkg.write_touched(removal.part_path, patched, touched)?;
        } else {
            pkg.remove_part_with_override(removal.part_path, true, touched)?;
        }
    }
    let mut still_used = false;
    if let Some(name) = &cache_name {
        for path in pkg.xml_parts_in("xl/slicers/")? {
            if read_controls(&pkg.read_text(&path)?)?
                .iter()
                .any(|c| &c.cache == name)
            {
                still_used = true;
                break;
            }
        }
    }
    let mut workbook = workbook.to_owned();
    if !still_used {
        if let Some(name) = &cache_name {
            workbook = remove_slicer_defined_name(&workbook, name)?;
        }
        let rels = "xl/_rels/workbook.xml.rels";
        if let Some(xml) = pkg.read_optional(rels)?
            && let Some(id) = find_relationship(
                &xml,
                SLICER_CACHE_REL,
                "xl/workbook.xml",
                removal.cache_path,
            )?
        {
            pkg.write_touched(rels, remove_rel_by_id(&xml, &id)?, touched)?;
            workbook = remove_ext_ref(&workbook, &WORKBOOK_WIRING, &id)?;
        }
        pkg.remove_part_with_override(removal.cache_path, true, touched)?;
        if let Some(id) = bound_id {
            remove_pivot_cache_slicer_ext(pkg, &workbook, id, touched)?;
        }
    }
    Ok(workbook)
}

pub(super) fn apply_slicers(
    pkg: &mut PackageEditor<'_>,
    workbook: &str,
    controls: &[SlicerControl<'_>],
    removals: &[SlicerRemoval<'_>],
    touched: &mut HashSet<String>,
) -> Result<String, String> {
    let written: HashSet<&str> = controls.iter().filter_map(|c| c.cache_path).collect();
    let mut workbook = workbook.to_owned();
    for removal in removals {
        if written.contains(removal.cache_path) {
            return Err("A removed slicer cache cannot also be written in the same save.".into());
        }
        workbook = remove_slicer(pkg, &workbook, removal, touched)?;
    }
    if !controls.is_empty() {
        let (mut names, mut caches) = collect_slicer_names(pkg)?;
        for control in controls {
            workbook = write_slicer(pkg, &workbook, control, touched, &mut names, &mut caches)?;
        }
    }
    Ok(workbook)
}

fn input_string<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value
        .str_f(name)
        .ok_or_else(|| format!("Slicer state is missing {name}."))
}

pub(super) fn apply_slicer_phase(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(value) = resolved.non_null("slicerState") else {
        return Ok(());
    };
    let input = value.req_arr("slicers", "Slicer state is missing slicers.")?;
    let removed = value.req_arr("removals", "Slicer state is missing removals.")?;
    let mut parsed = Vec::with_capacity(input.len());
    for c in input {
        let path = state.path_for(pkg, input_string(c, "sheetName")?)?;
        let items = c
            .req_arr("items", "Slicer state is missing items.")?
            .iter()
            .map(|item| {
                Ok(SlicerItem {
                    x: item.req_num("x", "Invalid slicer item index.")?.clone(),
                    selected: item.req_bool("selected", "Invalid slicer item selection.")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        parsed.push((c, path, items));
    }
    let controls: Vec<_> = parsed
        .iter()
        .map(|(c, path, items)| {
            Ok(SlicerControl {
                worksheet_path: path,
                pivot_path: input_string(c, "pivotPath")?,
                source_name: input_string(c, "sourceName")?,
                caption: input_string(c, "caption")?,
                name: c.str_f("name"),
                part_path: c.str_f("partPath"),
                cache_path: c.str_f("cachePath"),
                cache_name: c.str_f("cacheName"),
                items,
            })
        })
        .collect::<Result<_, String>>()?;
    let removals: Vec<_> = removed
        .iter()
        .map(|r| {
            Ok(SlicerRemoval {
                part_path: input_string(r, "partPath")?,
                cache_path: input_string(r, "cachePath")?,
            })
        })
        .collect::<Result<_, String>>()?;
    if !controls.is_empty() || !removals.is_empty() {
        state.workbook_xml = Arc::new(apply_slicers(
            pkg,
            &state.workbook_xml,
            &controls,
            &removals,
            touched,
        )?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::package::{MemSource, PackageEditor};
    use super::{
        SlicerItem, WORKBOOK_WIRING, WORKSHEET_WIRING, add_slicer_defined_name,
        build_slicer_cache_xml, remove_ext_ref, remove_slicer_control, upsert_slicer_control,
    };
    use std::collections::HashSet;

    #[test]
    fn slicer_creation_wires_cache_worksheet_and_visible_frame() {
        let workbook = r#"<workbook><sheets><sheet name="Sheet1" sheetId="3" r:id="rId1"/></sheets><pivotCaches><pivotCache cacheId="9" r:id="rId2"/></pivotCaches></workbook>"#;
        let mut source = MemSource::new([
            ("[Content_Types].xml", "<Types></Types>"),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="pivotCache/pivotCacheDefinition1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData/></worksheet>",
            ),
            (
                "xl/worksheets/_rels/sheet1.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable1.xml"/></Relationships>"#,
            ),
            (
                "xl/pivotTables/pivotTable1.xml",
                r#"<pivotTableDefinition name="Sales" cacheId="9"/>"#,
            ),
            (
                "xl/pivotCache/pivotCacheDefinition1.xml",
                "<pivotCacheDefinition/>",
            ),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        let items = [SlicerItem {
            x: 1.into(),
            selected: true,
        }];
        let control = super::SlicerControl {
            worksheet_path: "xl/worksheets/sheet1.xml",
            pivot_path: "xl/pivotTables/pivotTable1.xml",
            source_name: "City",
            caption: "City",
            name: None,
            part_path: None,
            cache_path: None,
            cache_name: None,
            items: &items,
        };
        let workbook =
            super::apply_slicers(&mut pkg, workbook, &[control], &[], &mut touched).unwrap();
        assert!(workbook.contains(r#"<definedName name="Slicer_City">#N/A</definedName>"#));
        assert!(workbook.contains("<x14:slicerCache "));
        let cache = pkg.read_text("xl/slicerCaches/slicerCache1.xml").unwrap();
        assert!(cache.contains(r#"<pivotTable tabId="3" name="Sales"/>"#));
        assert!(
            cache.contains(r#"<tabular pivotCacheId="1" crossFilter="showItemsWithDataAtTop">"#)
        );
        let sheet = pkg.read_text("xl/worksheets/sheet1.xml").unwrap();
        assert!(sheet.contains("<drawing "));
        assert!(sheet.contains("<x14:slicer "));
        let drawing = pkg.read_text("xl/drawings/drawing1.xml").unwrap();
        assert!(drawing.contains(r#"<sle:slicer xmlns:sle="http://schemas.microsoft.com/office/drawing/2010/slicer" name="City"/>"#));
        let removal = super::SlicerRemoval {
            part_path: "xl/slicers/slicer1.xml",
            cache_path: "xl/slicerCaches/slicerCache1.xml",
        };
        let workbook =
            super::apply_slicers(&mut pkg, &workbook, &[], &[removal], &mut touched).unwrap();
        assert!(!workbook.contains("Slicer_City"));
        assert!(!pkg.has("xl/slicers/slicer1.xml").unwrap());
        assert!(!pkg.has("xl/slicerCaches/slicerCache1.xml").unwrap());
        assert!(
            !pkg.read_text("xl/drawings/drawing1.xml")
                .unwrap()
                .contains("<sle:slicer ")
        );
        assert!(
            !pkg.read_text("xl/pivotCache/pivotCacheDefinition1.xml")
                .unwrap()
                .contains("pivotCacheId=")
        );
    }

    #[test]
    fn cache_binding_allocates_distinct_x14_id_and_preserves_nested_extension() {
        let workbook = r#"<workbook><pivotCaches><pivotCache cacheId="10" r:id="rId1"/><pivotCache cacheId="20" r:id="rId2"/></pivotCaches></workbook>"#;
        let mut source = MemSource::new::<_, String, String>([
            ("xl/_rels/workbook.xml.rels".into(), r#"<Relationships><Relationship Id="rId1" Target="pivotCache/pivotCacheDefinition1.xml"/><Relationship Id="rId2" Target="pivotCache/pivotCacheDefinition2.xml"/></Relationships>"#.into()),
            ("xl/pivotCache/pivotCacheDefinition1.xml".into(), format!(r#"<pivotCacheDefinition><extLst><ext uri="{}"><x14:pivotCacheDefinition pivotCacheId="41"/></ext></extLst></pivotCacheDefinition>"#, super::CACHE_EXT_URI)),
            ("xl/pivotCache/pivotCacheDefinition2.xml".into(), r#"<pivotCacheDefinition><cacheFields><cacheField><extLst><ext uri="nested"/></extLst></cacheField></cacheFields></pivotCacheDefinition>"#.into()),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        assert_eq!(
            super::ensure_pivot_cache_slicer_ext(&mut pkg, workbook, 20, &mut touched).unwrap(),
            42
        );
        let xml = pkg
            .read_text("xl/pivotCache/pivotCacheDefinition2.xml")
            .unwrap();
        assert!(xml.contains(r#"<cacheField><extLst><ext uri="nested"/></extLst></cacheField>"#));
        assert!(xml.contains(r#"<x14:pivotCacheDefinition pivotCacheId="42"/>"#));
    }

    #[test]
    fn cache_rewrite_preserves_connections_extensions_and_excel_attributes() {
        let old = r#"<slicerCacheDefinition xmlns="old" name="old" xr10:uid="{A}"><pivotTables><pivotTable tabId="8" name="First"/><pivotTable tabId="9" name="Second"/></pivotTables><data><tabular pivotCacheId="7" sortOrder="ascending" crossFilter="none"><items count="0"/></tabular></data><extLst><ext uri="custom"/></extLst></slicerCacheDefinition>"#;
        let xml = build_slicer_cache_xml(
            "Cache & One",
            "City",
            3,
            "Pivot",
            42,
            &[
                SlicerItem {
                    x: 2.into(),
                    selected: true,
                },
                SlicerItem {
                    x: 5.into(),
                    selected: false,
                },
            ],
            Some(old),
        )
        .unwrap();
        assert!(xml.contains(r#"xr10:uid="{A}" name="Cache &amp; One" sourceName="City""#));
        assert!(xml.contains(r#"<pivotTable tabId="9" name="Second"/>"#));
        assert!(xml.contains(r#"<tabular pivotCacheId="42" sortOrder="ascending" crossFilter="none"><items count="2"><i x="2" s="1"/><i x="5"/></items>"#));
        assert!(xml.contains(r#"<extLst><ext uri="custom"/></extLst>"#));
    }

    #[test]
    fn changing_one_control_keeps_other_control_and_children() {
        let old = r#"<slicers xmlns="old" xmlns:foo="urn:foo"><slicer name="One" cache="C1" caption="Old" style="Dark"><extLst><ext uri="x"/></extLst></slicer><slicer name="Two" cache="C2" caption="Other" rowHeight="5"/></slicers>"#;
        let updated = upsert_slicer_control(Some(old), "One", "C1", "New &amp;").unwrap();
        assert!(updated.contains(r#"<slicer name="One" cache="C1" caption="New &amp;amp;" style="Dark" rowHeight="241300"><extLst><ext uri="x"/></extLst></slicer>"#));
        assert!(
            updated.contains(r#"<slicer name="Two" cache="C2" caption="Other" rowHeight="5"/>"#)
        );
        let (removed, empty) = remove_slicer_control(&updated, "One").unwrap();
        assert!(!empty);
        assert!(!removed.contains(r#"name="One""#));
        assert!(removed.contains(r#"name="Two""#));
    }

    #[test]
    fn defined_name_uses_cache_identity_and_schema_order() {
        let xml = r#"<workbook><sheets></sheets><calcPr/><extLst/></workbook>"#;
        assert_eq!(
            add_slicer_defined_name(xml, "Slicer_City").unwrap(),
            r#"<workbook><sheets></sheets><definedNames><definedName name="Slicer_City">#N/A</definedName></definedNames><calcPr/><extLst/></workbook>"#
        );
        let xml = r#"<workbook><sheets></sheets><definedNames/></workbook>"#;
        assert_eq!(
            add_slicer_defined_name(xml, "C").unwrap(),
            r#"<workbook><sheets></sheets><definedNames><definedName name="C">#N/A</definedName></definedNames></workbook>"#
        );
    }

    #[test]
    fn slicer_reference_does_not_enter_nested_extension_list() {
        let xml = r#"<worksheet><sheetData><row><c><extLst><ext uri="cell"/></extLst></c></row></sheetData><extLst><ext uri="other"/></extLst></worksheet>"#;
        let patched =
            super::add_ext_ref(xml, "worksheet", &super::WORKSHEET_WIRING, "rId4").unwrap();
        assert!(patched.contains(r#"<c><extLst><ext uri="cell"/></extLst></c>"#));
        assert!(patched.contains(r#"<x14:slicer r:id="rId4"/>"#));
        assert_eq!(
            super::add_ext_ref(&patched, "worksheet", &super::WORKSHEET_WIRING, "rId4").unwrap(),
            patched
        );
    }

    #[test]
    fn removing_the_last_ext_ref_drops_the_emptied_list_and_ext() {
        let sheet = r#"<worksheet><sheetData/><extLst><ext uri="{A8765BA9-456A-4dab-B4F3-ACF838C121DE}" xmlns:x14="x"><x14:slicerList><x14:slicer r:id="rId3"/></x14:slicerList></ext></extLst></worksheet>"#;
        let removed = remove_ext_ref(sheet, &WORKSHEET_WIRING, "rId3").unwrap();
        assert_eq!(removed, "<worksheet><sheetData/></worksheet>");

        let workbook = r#"<workbook><sheets/><extLst><ext uri="{BBE1A952-AA13-448e-AADC-164F8A28A991}" xmlns:x14="x"><x14:slicerCaches><x14:slicerCache r:id="rId7"/></x14:slicerCaches></ext></extLst></workbook>"#;
        let removed = remove_ext_ref(workbook, &WORKBOOK_WIRING, "rId7").unwrap();
        assert_eq!(removed, "<workbook><sheets/></workbook>");
    }
}
