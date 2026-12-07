use super::package::PackageEditor;
use super::pivots::{
    allocate_part_path, append_relationship, register_content_type_override, relative_target,
    rels_path_for,
};
use super::state::{PlannerState, resolve_rel_target};
use super::xml::{
    JsonExt, escape, find_cap, find_span, insert_at, max_u64_cap, owner_for_rels, parse_rels,
    regex, regex_flags, remove_matches, splice,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
mod cell_images;

const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const HLINK_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

fn marker(prefix: &str, name: &str, anchor: &Value) -> Result<String, String> {
    let field = |key: &str| {
        anchor
            .num_f(key)
            .map(ToString::to_string)
            .ok_or_else(|| format!("Drawing anchor has no {key}."))
    };
    let (col, col_off, row, row_off) = if name == "from" {
        ("fromColumn", "fromColumnOffset", "fromRow", "fromRowOffset")
    } else {
        ("toColumn", "toColumnOffset", "toRow", "toRowOffset")
    };
    Ok(format!(
        "<{prefix}{name}><{prefix}col>{}</{prefix}col><{prefix}colOff>{}</{prefix}colOff><{prefix}row>{}</{prefix}row><{prefix}rowOff>{}</{prefix}rowOff></{prefix}{name}>",
        field(col)?,
        field(col_off)?,
        field(row)?,
        field(row_off)?
    ))
}

fn move_anchor(xml: &str, prefix: &str, kind: &str, anchor: &Value) -> Result<String, String> {
    if kind == "absoluteAnchor" {
        return Err("This visual uses an absolute anchor — moving it is not supported.".into());
    }
    let replace_marker = |input: &str, name: &str| -> Result<String, String> {
        let (open, close) = (format!("<{prefix}{name}>"), format!("</{prefix}{name}>"));
        let err = || format!("Drawing anchor has no {name} marker — moving it is not supported.");
        let start = input.find(&open).ok_or_else(err)?;
        let end = input[start..]
            .find(&close)
            .map(|i| start + i + close.len())
            .ok_or_else(err)?;
        Ok(splice(input, start, end, &marker(prefix, name, anchor)?))
    };
    let moved = replace_marker(xml, "from")?;
    if kind == "twoCellAnchor" {
        replace_marker(&moved, "to")
    } else {
        Ok(moved)
    }
}

fn anchor_spans(xml: &str) -> Result<Vec<(usize, usize, String, String)>, String> {
    regex_flags(
        r"<([A-Za-z_][\w.-]*:)?(twoCellAnchor|oneCellAnchor|absoluteAnchor)\b[\s\S]*?</\1\2>",
        "g",
    )?
    .try_find_iter(xml)
    .map(|found| {
        let found = found.map_err(|e| e.to_string())?;
        Ok((
            found.start(),
            found.end(),
            found.get(1).unwrap_or("").to_owned(),
            found.get(2).unwrap_or("").to_owned(),
        ))
    })
    .collect()
}

fn solid(color: &str) -> String {
    if color == "none" {
        "<a:noFill/>".into()
    } else {
        format!(
            "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
            color.strip_prefix('#').unwrap_or(color).to_uppercase()
        )
    }
}
fn xfrm(properties: &Value) -> String {
    let rot = ((properties.f64_f("rotation").unwrap_or(0.0) * 60000.0 + 0.5).floor() as i64)
        .rem_euclid(21600000);
    let mut attr = String::new();
    if rot != 0 {
        attr.push_str(&format!(" rot=\"{rot}\""));
    }
    if properties.is_true("flipH") {
        attr.push_str(" flipH=\"1\"");
    }
    if properties.is_true("flipV") {
        attr.push_str(" flipV=\"1\"");
    }
    let dim = |k| {
        properties
            .get("frameSize")
            .and_then(|v| v.f64_f(k))
            .map_or(0.0, |n| (n + 0.5).floor())
    };
    format!(
        "<a:xfrm{attr}><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>",
        dim("width"),
        dim("height")
    )
}
fn cnvpr(id: u64, name: &str, properties: &Value, link: Option<&str>) -> String {
    let descr = properties
        .str_f("altText")
        .filter(|s| !s.is_empty())
        .map(|s| format!(" descr=\"{}\"", escape(s)))
        .unwrap_or_default();
    let open = format!("<xdr:cNvPr id=\"{id}\" name=\"{}\"{descr}", escape(name));
    match link {
        None => format!("{open}/>"),
        Some(link) => format!(
            "{open}><a:hlinkClick xmlns:r=\"{REL_NS}\" r:id=\"{}\"/></xdr:cNvPr>",
            escape(link)
        ),
    }
}
fn shape_xml(id: u64, shape: &Value, link: Option<&str>) -> Result<String, String> {
    let is_text = shape.is_true("isTextBox");
    let name = format!("{} {id}", if is_text { "TextBox" } else { "Shape" });
    let fill = solid(shape.str_f("fillColor").unwrap_or("none"));
    let line = shape
        .str_f("lineColor")
        .or(is_text.then_some("#808080"))
        .map(|c| format!("<a:ln w=\"9525\">{}</a:ln>", solid(c)))
        .unwrap_or_default();
    let text = shape.str_f("text");
    let body = if text.is_some() || is_text {
        format!(
            "<xdr:txBody><a:bodyPr wrap=\"square\" rtlCol=\"0\"/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></xdr:txBody>",
            escape(text.unwrap_or(""))
        )
    } else {
        String::new()
    };
    let kind = shape.req_str("shapeType", "A shape needs a type.")?;
    Ok(format!(
        "<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>{}<xdr:cNvSpPr{}/></xdr:nvSpPr><xdr:spPr>{}<a:prstGeom prst=\"{}\"><a:avLst/></a:prstGeom>{fill}{line}</xdr:spPr>{body}</xdr:sp>",
        cnvpr(id, &name, shape, link),
        if is_text { " txBox=\"1\"" } else { "" },
        xfrm(shape),
        escape(kind)
    ))
}
fn picture_xml(id: u64, rid: &str, image: &Value, link: Option<&str>) -> String {
    let blip = match image.f64_f("opacity") {
        Some(v) if v < 1.0 => format!(
            "><a:alphaModFix amt=\"{}\"/></a:blip>",
            (v * 100000.0 + 0.5).floor()
        ),
        _ => "/>".into(),
    };
    let mut crop = String::new();
    if let Some(c) = image.get("crop") {
        for (field, attr) in [("left", "l"), ("top", "t"), ("right", "r"), ("bottom", "b")] {
            let n = (c.f64_f(field).unwrap_or(0.0) * 100000.0 + 0.5).floor();
            if n != 0.0 {
                crop.push_str(&format!(" {attr}=\"{n}\""));
            }
        }
    }
    if !crop.is_empty() {
        crop = format!("<a:srcRect{crop}/>");
    }
    format!(
        "<xdr:pic><xdr:nvPicPr>{}<xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip xmlns:r=\"{REL_NS}\" r:embed=\"{}\"{blip}{crop}<a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>",
        cnvpr(id, &format!("Picture {id}"), image, link),
        escape(rid),
        xfrm(image)
    )
}
fn chart_frame(id: u64, rid: &str, chart: &Value) -> String {
    format!(
        "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr>{}<xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:r=\"{REL_NS}\" r:id=\"{}\"/></a:graphicData></a:graphic></xdr:graphicFrame>",
        cnvpr(id, &format!("Chart {id}"), chart, None),
        escape(rid)
    )
}

fn append_anchor(
    pkg: &mut PackageEditor<'_>,
    path: &str,
    anchor: &Value,
    properties: &Value,
    inner: impl FnOnce(u64) -> Result<String, String>,
) -> Result<(), String> {
    let original = pkg.read_text(path)?;
    let root = regex(r"<(?:([A-Za-z_][\w.-]*):)?wsDr(?=[\s/>])([^>]*)>")?
        .try_find_iter(&original)
        .next()
        .transpose()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{path} is not a spreadsheet drawing part."))?;
    let name = root.get(1).map_or(String::new(), |s| format!("{s}:"));
    let close = format!("</{name}wsDr>");
    let root_text = root.as_str().to_owned();
    let mut xml = if root.get(2).unwrap_or("").trim_end().ends_with('/') {
        let at = root_text.rfind('/').ok_or("Invalid drawing root.")?;
        splice(
            &original,
            root.start(),
            root.end(),
            &format!("{}>{close}", &root_text[..at]),
        )
    } else {
        original.as_str().to_owned()
    };
    let close_at = xml
        .rfind(&close)
        .ok_or_else(|| format!("{path} is not a spreadsheet drawing part."))?;
    let id = max_u64_cap(&xml, r#"<(?:[\w.-]+:)?cNvPr [^>]*id="(\d+)""#, 1)?
        .checked_add(1)
        .ok_or("Drawing shape ID overflow.")?;
    let edit_as = properties
        .str_f("editAs")
        .filter(|v| *v != "twoCell")
        .map(|v| format!(" editAs=\"{}\"", escape(v)))
        .unwrap_or_default();
    let xdr = if root_text.contains("xmlns:xdr=") {
        ""
    } else {
        " xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\""
    };
    let a = if root_text.contains("xmlns:a=") {
        ""
    } else {
        " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\""
    };
    let content = format!(
        "<xdr:twoCellAnchor{edit_as}{xdr}{a}>{}{}{inner}<xdr:clientData/></xdr:twoCellAnchor>",
        marker("xdr:", "from", anchor)?,
        marker("xdr:", "to", anchor)?,
        inner = inner(id)?
    );
    xml.insert_str(close_at, &content);
    pkg.write(path, xml)
}

fn register_default(
    pkg: &mut PackageEditor<'_>,
    ext: &str,
    mime: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let path = "[Content_Types].xml";
    let xml = pkg.read_text(path)?;
    for found in
        regex_flags(r#"<Default\b[^>]*\bExtension="([^"]+)"[^>]*/>"#, "g")?.try_find_iter(&xml)
    {
        if found
            .map_err(|e| e.to_string())?
            .get(1)
            .is_some_and(|v| v.eq_ignore_ascii_case(ext))
        {
            return Ok(());
        }
    }
    let at = xml
        .rfind("</Types>")
        .ok_or("[Content_Types].xml is malformed.")?;
    pkg.write_touched(
        path,
        insert_at(
            &xml,
            at,
            &format!(
                "<Default Extension=\"{}\" ContentType=\"{}\"/>",
                escape(ext),
                escape(mime)
            ),
        ),
        touched,
    )
}

fn hyperlink(
    pkg: &mut PackageEditor<'_>,
    path: &str,
    properties: &Value,
    touched: &mut HashSet<String>,
) -> Result<Option<String>, String> {
    let Some(url) = properties.str_f("hyperlink").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let rels = rels_path_for(path);
    let id = append_relationship(pkg, &rels, HLINK_REL, url, true)?;
    touched.insert(rels);
    Ok(Some(id))
}

fn add_media_image(
    pkg: &mut PackageEditor<'_>,
    image: &Value,
    touched: &mut HashSet<String>,
    missing_mime: &str,
    missing_bytes: &str,
) -> Result<String, String> {
    use base64::Engine;
    let mime = image.req_str("mediaType", missing_mime)?;
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpeg",
        "image/gif" => "gif",
        _ => return Err(format!("Unsupported image media type {mime}.")),
    };
    let path = allocate_part_path(pkg, "xl/media/image", &format!(".{ext}"))?;
    let clean: String = image
        .req_str("base64", missing_bytes)?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '-' | '_'))
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            _ => c,
        })
        .collect();
    let data = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(clean)
        .map_err(|e| e.to_string())?;
    pkg.add_binary(&path, data)?;
    touched.insert(path.clone());
    register_default(pkg, ext, mime, touched)?;
    Ok(path)
}

fn add_visuals(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    additions: &[Value],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for addition in additions {
        let sheet = addition.req_str("sheetName", "Visual addition has no sheetName.")?;
        let sheet_path = state.path_for(pkg, sheet)?;
        let drawing = super::slicers::ensure_sheet_drawing(pkg, &sheet_path, touched)?;
        let anchor = addition
            .get("anchor")
            .ok_or("Visual addition has no anchor.")?;
        let rels = rels_path_for(&drawing);
        if let Some(chart) = addition.non_null("chart") {
            let mut chart = chart.clone();
            if let Some(path) = chart.str_f("pivotTablePath")
                && path
                    .strip_prefix("xl/pivotTables/")
                    .is_some_and(|r| r.ends_with(".xml") && !r.contains('/'))
                && let Some(xml) = pkg.read_optional(path)?
                && let Some(name) =
                    find_cap(&xml, r#"<pivotTableDefinition\b[^>]*\bname="([^"]+)""#, 1)?
            {
                chart["pivotSourceName"] = Value::String(format!("[]{sheet}!{name}"));
            }
            let path = allocate_part_path(pkg, "xl/charts/chart", ".xml")?;
            pkg.add_touched(&path, super::charts::build_new_chart(&chart)?, touched);
            register_content_type_override(
                pkg,
                &path,
                "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
                touched,
            )?;
            let rid = append_relationship(
                pkg,
                &rels,
                &format!("{REL_NS}/chart"),
                &relative_target(&drawing, &path),
                false,
            )?;
            touched.insert(rels);
            append_anchor(pkg, &drawing, anchor, &chart, |id| {
                Ok(chart_frame(id, &rid, &chart))
            })?;
        } else if let Some(shape) = addition.non_null("shape") {
            let link = hyperlink(pkg, &drawing, shape, touched)?;
            append_anchor(pkg, &drawing, anchor, shape, |id| {
                shape_xml(id, shape, link.as_deref())
            })?;
        } else if let Some(image) = addition.non_null("image") {
            let path = add_media_image(
                pkg,
                image,
                touched,
                "Image has no media type.",
                "Image has no bytes.",
            )?;
            let rid = append_relationship(
                pkg,
                &rels,
                &format!("{REL_NS}/image"),
                &relative_target(&drawing, &path),
                false,
            )?;
            touched.insert(rels);
            let link = hyperlink(pkg, &drawing, image, touched)?;
            append_anchor(pkg, &drawing, anchor, image, |id| {
                Ok(picture_xml(id, &rid, image, link.as_deref()))
            })?;
        } else {
            return Err("A visual addition carries exactly one of chart, shape, or image.".into());
        }
        touched.insert(drawing);
    }
    Ok(())
}

fn set_attr(tag: &str, name: &str, value: Option<&str>) -> Result<String, String> {
    let stripped = match find_span(tag, &format!(r#"\s{name}="[^"]*""#))? {
        Some((a, b)) => splice(tag, a, b, ""),
        None => tag.to_owned(),
    };
    Ok(match value {
        None => stripped,
        Some(v) => {
            let at = stripped.len() - if stripped.ends_with("/>") { 2 } else { 1 };
            insert_at(&stripped, at, &format!(" {name}=\"{}\"", escape(v)))
        }
    })
}
const FILL: &str =
    r"<a:(noFill|solidFill|gradFill|blipFill|pattFill|grpFill)\b(?:[^>]*/>|[^>]*>[\s\S]*?</a:\1>)";
const LINE: &str = r"<a:ln\b(?:[^>]*/>|[^>]*>[\s\S]*?</a:ln>)";
fn repaint_shape(
    xml: &str,
    prefix: &str,
    fill: Option<&str>,
    line: Option<&str>,
) -> Result<String, String> {
    if find_span(xml, &format!(r"<{prefix}sp[\s>]"))?.is_none()
        || find_span(xml, &format!(r"<{prefix}grpSp[\s>]"))?.is_some()
    {
        return Err("Only standalone shapes can be repainted.".into());
    }
    let (a, b) = find_span(
        xml,
        &format!(r"<{prefix}spPr\b[^>]*>[\s\S]*?</{prefix}spPr>"),
    )?
    .ok_or("Drawing shape has no spPr — repainting it is not supported.")?;
    let block = &xml[a..b];
    let open_end = block
        .find('>')
        .ok_or("Drawing shape has no spPr — repainting it is not supported.")?
        + 1;
    let close_start = block.rfind("</").unwrap_or(block.len());
    let (open, inner, close) = (
        &block[..open_end],
        &block[open_end..close_start],
        &block[close_start..],
    );
    let (old_line, no_line) = match find_span(inner, LINE)? {
        Some((x, y)) => (inner[x..y].to_owned(), splice(inner, x, y, "")),
        None => (String::new(), inner.to_owned()),
    };
    let mut old_fill = String::new();
    for m in regex_flags(FILL, "g")?.try_find_iter(&no_line) {
        old_fill.push_str(m.map_err(|e| e.to_string())?.as_str());
    }
    let body = remove_matches(&no_line, FILL)?;
    let fill = fill.map(solid).unwrap_or(old_fill);
    let line = match line {
        Some(color) if old_line.is_empty() => format!("<a:ln w=\"9525\">{}</a:ln>", solid(color)),
        Some(color) => {
            let open_end = old_line.find('>').unwrap_or(old_line.len());
            let attrs = old_line["<a:ln".len()..open_end].trim_end_matches('/');
            let body = if old_line.ends_with("/>") {
                ""
            } else {
                &old_line[open_end + 1..old_line.len() - "</a:ln>".len()]
            };
            format!(
                "<a:ln{attrs}>{}{}</a:ln>",
                solid(color),
                remove_matches(body, FILL)?
            )
        }
        None => old_line,
    };
    let at = find_span(&body, r"<a:prstGeom\b[^>]*/>|</a:prstGeom>|</a:custGeom>")?
        .or(find_span(&body, r"</a:xfrm>")?)
        .map_or(0, |m| m.1);
    Ok(splice(
        xml,
        a,
        b,
        &format!("{open}{}{fill}{line}{}{close}", &body[..at], &body[at..]),
    ))
}

fn apply_one(
    xml: &str,
    prefix: &str,
    kind: &str,
    edit: &Value,
    link: Option<&str>,
    dropped: &mut Vec<String>,
) -> Result<String, String> {
    let mut out = xml.to_owned();
    let (fill, line) = (edit.str_f("fillColor"), edit.str_f("lineColor"));
    if fill.is_some() || line.is_some() {
        out = repaint_shape(&out, prefix, fill, line)?;
    }
    if let Some(anchor) = edit.get("anchor") {
        out = move_anchor(&out, prefix, kind, anchor)?;
    }
    if let Some(size) = edit.get("frameSize") {
        let (a, b) = find_span(&out, r"<a:xfrm\b[^>]*>[\s\S]*?<a:ext\b[^>]*/>")?
            .ok_or("Drawing anchor has no frame extent — resizing it is not supported.")?;
        let at = out[a..b]
            .rfind("<a:ext")
            .ok_or("Drawing anchor has no frame extent — resizing it is not supported.")?;
        let width = size.req_num("width", "Missing frame width.")?;
        let height = size.req_num("height", "Missing frame height.")?;
        out = splice(
            &out,
            a + at,
            b,
            &format!("<a:ext cx=\"{width}\" cy=\"{height}\"/>"),
        );
    }
    if edit.get("rotation").is_some() || edit.get("flipH").is_some() || edit.get("flipV").is_some()
    {
        let (a, b) = find_span(&out, r"<a:xfrm\b[^>]*>")?
            .ok_or("Drawing anchor has no frame transform — rotating it is not supported.")?;
        let mut tag = out[a..b].to_owned();
        if let Some(rotation) = edit.f64_f("rotation") {
            let value = ((rotation * 60000.0 + 0.5).floor() as i64).rem_euclid(21600000);
            tag = set_attr(
                &tag,
                "rot",
                (value != 0).then(|| value.to_string()).as_deref(),
            )?;
        }
        for key in ["flipH", "flipV"] {
            if let Some(v) = edit.bool_f(key) {
                tag = set_attr(&tag, key, v.then_some("1"))?;
            }
        }
        out = splice(&out, a, b, &tag);
    }
    if edit.get("altText").is_some() || edit.get("hyperlink").is_some() {
        let found = regex(r"<([A-Za-z_][\w.-]*:)?cNvPr\b[^>]*?(?:/>|>[\s\S]*?</\1cNvPr>)")?
            .try_find_iter(&out)
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .ok_or("Drawing anchor has no non-visual properties element.")?;
        let block = found.as_str();
        let pfx = found.get(1).unwrap_or("");
        let self_closing = block.ends_with("/>");
        let end = if self_closing {
            block.len() - 2
        } else {
            block.find('>').unwrap_or(block.len())
        };
        let mut open = format!("{}>", &block[..end]);
        let mut inner = if self_closing {
            String::new()
        } else {
            block[end + 1..block.rfind("</").unwrap_or(block.len())].to_owned()
        };
        if let Some(text) = edit.str_f("altText") {
            open = set_attr(&open, "descr", (!text.is_empty()).then_some(text))?;
        }
        if edit.get("hyperlink").is_some() {
            for m in
                regex_flags(r#"<a:hlinkClick\b[^>]*?\br:id="([^"]+)""#, "g")?.try_find_iter(&inner)
            {
                if let Some(id) = m.map_err(|e| e.to_string())?.get(1) {
                    dropped.push(id.to_owned());
                }
            }
            inner = remove_matches(
                &inner,
                r"<a:hlinkClick\b[^>]*?(?:/>|>[\s\S]*?</a:hlinkClick>)",
            )?;
            if let Some(id) = link {
                inner = format!(
                    "<a:hlinkClick xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"{REL_NS}\" r:id=\"{}\"/>{inner}",
                    escape(id)
                );
            }
        }
        let rebuilt = if inner.is_empty() {
            format!("{}/>", &open[..open.len() - 1])
        } else {
            format!("{open}{inner}</{pfx}cNvPr>")
        };
        out = splice(&out, found.start(), found.end(), &rebuilt);
    }
    if let Some(mode) = edit.str_f("editAs") {
        if kind != "twoCellAnchor" {
            return Err("Only two-cell anchors carry a placement mode.".into());
        }
        let end = out.find('>').ok_or("Malformed drawing anchor.")? + 1;
        out = splice(
            &out,
            0,
            end,
            &set_attr(&out[..end], "editAs", (mode != "twoCell").then_some(mode))?,
        );
    }
    Ok(out)
}

fn has_attr_value(xml: &str, value: &str) -> Result<bool, String> {
    for found in regex_flags(r#"\s[\w:.-]+="([^"]*)""#, "g")?.try_find_iter(xml) {
        if found.map_err(|e| e.to_string())?.get(1) == Some(value) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn remove_rel(xml: &str, id: &str) -> Result<String, String> {
    Ok(match parse_rels(xml)?.into_iter().find(|r| r.id == id) {
        Some(r) => splice(xml, r.start, r.end, ""),
        None => xml.to_owned(),
    })
}
fn remove_override(xml: &str, path: &str) -> Result<String, String> {
    let target = format!("PartName=\"/{path}\"");
    let (mut out, mut at) = (String::new(), 0);
    for m in regex_flags(r#"<Override\b[^>]*?/>"#, "g")?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        if m.as_str().contains(&target) {
            out.push_str(&xml[at..m.start()]);
            at = m.end();
        }
    }
    out.push_str(&xml[at..]);
    Ok(out)
}

fn collect_owned(
    pkg: &mut PackageEditor<'_>,
    roots: Vec<(String, bool)>,
    overridden_rels: &str,
    replacement: &str,
) -> Result<HashSet<String>, String> {
    let read_rels = |pkg: &mut PackageEditor<'_>, p: &str| -> Result<String, String> {
        Ok(if p == overridden_rels {
            replacement.to_owned()
        } else {
            pkg.read_text(p)?.as_str().to_owned()
        })
    };
    let (mut closure, mut queue) = (HashSet::new(), roots);
    while let Some((path, recursive)) = queue.pop() {
        if closure.contains(&path) || !pkg.has(&path)? {
            continue;
        }
        closure.insert(path.clone());
        let rels_path = rels_path_for(&path);
        if !pkg.has(&rels_path)? {
            continue;
        }
        closure.insert(rels_path.clone());
        if !recursive {
            continue;
        }
        for rel in parse_rels(&read_rels(pkg, &rels_path)?)? {
            if rel.external {
                continue;
            }
            let valid_type = [
                "chartStyle",
                "chartColorStyle",
                "package",
                "oleObject",
                "theme",
                "themeOverride",
                "chartUserShapes",
                "image",
                "externalLink",
            ]
            .iter()
            .any(|k| rel.kind.ends_with(&format!("/{k}")));
            let target = resolve_rel_target(&path, &rel.target)?;
            let valid_path = [
                "xl/charts/",
                "xl/media/",
                "xl/embeddings/",
                "xl/theme/",
                "xl/drawings/",
                "xl/externalLinks/",
                "xl/oleObjects/",
            ]
            .iter()
            .any(|p| target.starts_with(p));
            if !valid_type || !valid_path {
                return Err(format!(
                    "The chart carries an unsupported relationship ({}) — deletion aborted.",
                    rel.kind
                ));
            }
            queue.push((target, true));
        }
    }
    let mut retained = HashSet::new();
    for path in pkg.paths()? {
        if !path.ends_with(".rels") || closure.contains(&path) {
            continue;
        }
        let owner = owner_for_rels(&path);
        for rel in parse_rels(&read_rels(pkg, &path)?)? {
            if !rel.external {
                let target = resolve_rel_target(&owner, &rel.target)?;
                if closure.contains(&target) {
                    retained.insert(target);
                }
            }
        }
    }
    let mut queue: Vec<_> = retained.iter().cloned().collect();
    while let Some(path) = queue.pop() {
        let rels_path = rels_path_for(&path);
        if !closure.contains(&rels_path) || retained.contains(&rels_path) {
            continue;
        }
        retained.insert(rels_path.clone());
        for rel in parse_rels(&read_rels(pkg, &rels_path)?)? {
            if !rel.external {
                let target = resolve_rel_target(&path, &rel.target)?;
                if closure.contains(&target) && retained.insert(target.clone()) {
                    queue.push(target);
                }
            }
        }
    }
    Ok(closure.difference(&retained).cloned().collect())
}

fn cleanup_removed(
    pkg: &mut PackageEditor<'_>,
    drawing: &str,
    remaining: &str,
    removed: &[(String, &str)],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let path = rels_path_for(drawing);
    let mut rels = pkg
        .read_optional(&path)?
        .ok_or("The drawing is missing its relationships part.")?
        .as_str()
        .to_owned();
    let mut kinds = HashMap::new();
    for (id, kind) in removed {
        if kinds.get(id).is_some_and(|old| old != kind) {
            return Err("One drawing relationship is used by incompatible visuals.".into());
        }
        kinds.insert(id.clone(), *kind);
    }
    let mut roots = Vec::new();
    for (id, kind) in kinds {
        if has_attr_value(remaining, &id)? {
            continue;
        }
        let rel = parse_rels(&rels)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| format!("The deleted {kind} has no drawing relationship."))?;
        if !rel.kind.ends_with(&format!("/{kind}")) {
            return Err(format!(
                "The deleted {kind} uses an unsupported drawing relationship ({}).",
                rel.kind
            ));
        }
        rels = remove_rel(&rels, &id)?;
        if rel.external {
            continue;
        }
        let target = resolve_rel_target(drawing, &rel.target)?;
        if kind == "chart" {
            if !target
                .strip_prefix("xl/charts/")
                .is_some_and(|r| r.ends_with(".xml") && !r.contains('/'))
                || !pkg.has(&target)?
            {
                return Err("The deleted chart relationship has an invalid package target.".into());
            }
            roots.push((target, true));
        } else if target.starts_with("xl/media/") && pkg.has(&target)? {
            roots.push((target, false));
        }
    }
    let removed = collect_owned(pkg, roots, &path, &rels)?;
    let (mut types, old_types) = if removed.is_empty() {
        (String::new(), String::new())
    } else {
        let t = pkg.read_text("[Content_Types].xml")?.as_str().to_owned();
        (t.clone(), t)
    };
    for item in &removed {
        types = remove_override(&types, item)?;
    }
    pkg.write_touched(&path, rels, touched)?;
    for item in removed {
        pkg.remove(&item);
    }
    pkg.write_if_changed("[Content_Types].xml", &old_types, types, touched)
}

fn cleanup_empty(
    pkg: &mut PackageEditor<'_>,
    drawing: &str,
    xml: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if !find_cap(
        xml,
        r"<(?:[A-Za-z_][\w.-]*:)?wsDr\b[^>]*>([\s\S]*)</(?:[A-Za-z_][\w.-]*:)?wsDr>",
        1,
    )?
    .is_some_and(|v| v.trim().is_empty())
    {
        return Ok(());
    }
    let drawing_rels = rels_path_for(drawing);
    if let Some(text) = pkg.read_optional(&drawing_rels)?
        && !parse_rels(&text)?.is_empty()
    {
        return Ok(());
    }
    let mut incoming = Vec::new();
    for path in pkg.paths()? {
        if !path.ends_with(".rels") || path == drawing_rels {
            continue;
        }
        let owner = owner_for_rels(&path);
        for rel in parse_rels(&pkg.read_text(&path)?)? {
            if !rel.external && resolve_rel_target(&owner, &rel.target)? == drawing {
                incoming.push((owner.clone(), path.clone(), rel));
            }
        }
    }
    if incoming.len() != 1 {
        return Ok(());
    }
    let (owner, rels_path, rel) = incoming.pop().unwrap();
    if !owner
        .strip_prefix("xl/worksheets/")
        .is_some_and(|r| r.ends_with(".xml") && !r.contains('/'))
        || !rel.kind.ends_with("/drawing")
        || rel.id.is_empty()
        || !pkg.has(&owner)?
    {
        return Ok(());
    }
    let sheet = pkg.read_text(&owner)?;
    let mut matches = Vec::new();
    for m in regex_flags(r"<(?:[\w.-]+:)?drawing\b[^>]*/>", "g")?.try_find_iter(&sheet) {
        let m = m.map_err(|e| e.to_string())?;
        if has_attr_value(m.as_str(), &rel.id)? {
            matches.push((m.start(), m.end()));
        }
    }
    if matches.len() != 1 {
        return Ok(());
    }
    let sheet = splice(&sheet, matches[0].0, matches[0].1, "");
    if has_attr_value(&sheet, &rel.id)? {
        return Ok(());
    }
    let rels = pkg.read_text(&rels_path)?;
    let updated = remove_rel(&rels, &rel.id)?;
    if updated == *rels {
        return Ok(());
    }
    let types = pkg.read_text("[Content_Types].xml")?;
    let stripped = remove_override(&types, drawing)?;
    pkg.write_touched(&owner, sheet, touched)?;
    if !parse_rels(&updated)?.is_empty() {
        pkg.write_touched(&rels_path, updated, touched)?;
    } else {
        pkg.remove(&rels_path);
    }
    pkg.remove(drawing);
    if pkg.has(&drawing_rels)? {
        pkg.remove(&drawing_rels);
    }
    pkg.write_if_changed("[Content_Types].xml", &types, stripped, touched)
}

fn edit_visuals(
    pkg: &mut PackageEditor<'_>,
    edits: &[Value],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let mut groups: Vec<(String, Vec<&Value>)> = Vec::new();
    for edit in edits {
        let path = edit.req_str("drawingPath", "Visual edit has no drawingPath.")?;
        if let Some((_, group)) = groups.iter_mut().find(|(p, _)| p == path) {
            group.push(edit);
        } else {
            groups.push((path.to_owned(), vec![edit]));
        }
    }
    for (path, group) in groups {
        if !pkg.has(&path)? {
            return Err(format!("Workbook is missing {path}."));
        }
        let xml = pkg.read_text(&path)?;
        let anchors = anchor_spans(&xml)?;
        let mut by_index = HashMap::new();
        for edit in &group {
            let index = edit.req_u64("drawingIndex", "Invalid drawing index.")? as usize;
            if by_index.insert(index, *edit).is_some() {
                return Err("Duplicate edits target the same drawing anchor.".into());
            }
            if index >= anchors.len() {
                return Err(format!(
                    "Drawing anchor #{index} was not found — the file may have changed."
                ));
            }
        }
        let rels = rels_path_for(&path);
        let mut links = HashMap::new();
        for edit in &group {
            let index = edit.u64_f("drawingIndex").unwrap() as usize;
            if edit.is_true("remove") {
                continue;
            }
            if let Some(url) = edit.str_f("hyperlink").filter(|url| !url.is_empty()) {
                let id = append_relationship(pkg, &rels, HLINK_REL, url, true)?;
                touched.insert(rels.clone());
                links.insert(index, id);
            }
        }
        let (mut removed, mut dropped, mut patched) =
            (Vec::new(), Vec::new(), Vec::with_capacity(anchors.len()));
        for (index, (a, b, prefix, kind)) in anchors.iter().enumerate() {
            let anchor = &xml[*a..*b];
            let Some(edit) = by_index.get(&index) else {
                patched.push(Some(anchor.to_owned()));
                continue;
            };
            if edit.is_true("remove") {
                if anchor.contains(&format!("<{prefix}graphicFrame")) {
                    let id = find_cap(
                        anchor,
                        r#"<(?:[A-Za-z_][\w.-]*:)?chart\b[^>]*\br:id="([^"]+)""#,
                        1,
                    )?
                    .ok_or("This graphic frame is not a chart — deleting it is not supported.")?;
                    removed.push((id, "chart"));
                } else if anchor.contains(&format!("<{prefix}pic")) {
                    for m in regex_flags(r#"\s[\w.-]+:(?:embed|link)="([^"]+)""#, "g")?
                        .try_find_iter(anchor)
                    {
                        if let Some(id) = m.map_err(|e| e.to_string())?.get(1) {
                            removed.push((id.to_owned(), "image"));
                        }
                    }
                }
                patched.push(None);
            } else {
                patched.push(Some(apply_one(
                    anchor,
                    prefix,
                    kind,
                    edit,
                    links.get(&index).map(String::as_str),
                    &mut dropped,
                )?));
            }
        }
        let movable: Vec<_> = anchors
            .iter()
            .enumerate()
            .filter(|(index, (a, _, _, _))| {
                patched[*index].is_some()
                    && by_index.get(index).and_then(|e| e.get("zIndex")).is_some()
                    && xml[..*a].matches("<mc:AlternateContent").count()
                        <= xml[..*a].matches("</mc:AlternateContent>").count()
            })
            .map(|(i, _)| i)
            .collect();
        let mut sorted = movable.clone();
        sorted.sort_by(|a, b| {
            by_index[a]
                .f64_f("zIndex")
                .unwrap_or(0.0)
                .total_cmp(&by_index[b].f64_f("zIndex").unwrap_or(0.0))
                .then(a.cmp(b))
        });
        let mut placed = patched.clone();
        for (slot, from) in movable.into_iter().zip(sorted) {
            placed[slot] = patched[from].clone();
        }
        let mut next = xml.as_str().to_owned();
        for index in (0..anchors.len()).rev() {
            let (a, b, _, _) = &anchors[index];
            next.replace_range(*a..*b, placed[index].as_deref().unwrap_or(""));
        }
        if !removed.is_empty() {
            cleanup_removed(pkg, &path, &next, &removed, touched)?;
        }
        let mut orphans = Vec::new();
        for id in dropped {
            if !has_attr_value(&next, &id)? {
                orphans.push(id);
            }
        }
        if !orphans.is_empty()
            && let Some(text) = pkg.read_optional(&rels)?
        {
            let mut contents = text.as_str().to_owned();
            for id in orphans {
                contents = remove_rel(&contents, &id)?;
            }
            pkg.write_touched(&rels, contents, touched)?;
        }
        pkg.write_touched(&path, next.clone(), touched)?;
        cleanup_empty(pkg, &path, &next, touched)?;
    }
    Ok(())
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if let Some(edits) = resolved.arr_f("visualEdits") {
        edit_visuals(pkg, edits, touched)?;
    }
    if let Some(additions) = resolved.arr_f("visualAdditions") {
        add_visuals(pkg, state, additions, touched)?;
    }
    if let Some(additions) = resolved.arr_f("cellImageAdditions") {
        cell_images::apply(pkg, state, additions, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moves_both_markers_without_touching_picture() {
        let xml = "<xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col></xdr:from><xdr:to><xdr:col>2</xdr:col></xdr:to><xdr:pic/></xdr:twoCellAnchor>";
        let anchor = serde_json::json!({"fromColumn": 1, "fromColumnOffset": 2, "fromRow": 3, "fromRowOffset": 4, "toColumn": 5, "toColumnOffset": 6, "toRow": 7, "toRowOffset": 8});
        let result = move_anchor(xml, "xdr:", "twoCellAnchor", &anchor).unwrap();
        assert!(result.contains("<xdr:from><xdr:col>1</xdr:col><xdr:colOff>2</xdr:colOff>"));
        assert!(result.contains("<xdr:to><xdr:col>5</xdr:col>"));
        assert!(result.contains("<xdr:pic/>"));
    }
    #[test]
    fn finds_prefixed_and_default_namespace_anchors() {
        let xml = "<wsDr><oneCellAnchor><from/></oneCellAnchor><xdr:absoluteAnchor><xdr:pic/></xdr:absoluteAnchor></wsDr>";
        let spans = anchor_spans(xml).unwrap();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].2, "");
        assert_eq!(spans[1].2, "xdr:");
    }
    #[test]
    fn picture_crop_opacity_and_hyperlink_are_serialized() {
        let image = serde_json::json!({"opacity":0.5,"crop":{"left":0.1,"top":0.0,"right":0.2,"bottom":0.0},"altText":"A&B","flipH":true});
        let xml = picture_xml(7, "rId3", &image, Some("rId4"));
        assert!(xml.contains("r:embed=\"rId3\""));
        assert!(xml.contains("<a:alphaModFix amt=\"50000\"/>"));
        assert!(xml.contains("<a:srcRect l=\"10000\" r=\"20000\"/>"));
        assert!(xml.contains("descr=\"A&amp;B\""));
        assert!(xml.contains("r:id=\"rId4\""));
        assert!(xml.contains("flipH=\"1\""));
    }
    #[test]
    fn editing_transform_keeps_other_anchor_content() {
        let anchor = "<xdr:twoCellAnchor><xdr:sp><xdr:nvSpPr><xdr:cNvPr id=\"2\" name=\"Box\"/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"4\" cy=\"5\"/></a:xfrm><a:prstGeom prst=\"rect\"/><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></xdr:spPr></xdr:sp></xdr:twoCellAnchor>";
        let edit = serde_json::json!({"rotation":90,"flipH":true,"altText":"title","fillColor":"#123456","editAs":"oneCell"});
        let result = apply_one(
            anchor,
            "xdr:",
            "twoCellAnchor",
            &edit,
            None,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(result.contains("editAs=\"oneCell\""));
        assert!(result.contains("rot=\"5400000\""));
        assert!(result.contains("flipH=\"1\""));
        assert!(result.contains("descr=\"title\""));
        assert!(result.contains("val=\"123456\""));
        assert!(result.contains("<a:ext cx=\"4\" cy=\"5\"/>"));
    }
    #[test]
    fn removing_one_shared_picture_retains_media_relationship() {
        let anchor =
            "<xdr:twoCellAnchor><xdr:pic><a:blip r:embed=\"rId1\"/></xdr:pic></xdr:twoCellAnchor>";
        let drawing = format!("<xdr:wsDr>{anchor}{anchor}</xdr:wsDr>");
        let rels = "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image1.png\"/></Relationships>";
        let mut source = super::super::package::MemSource::new([
            ("xl/drawings/drawing1.xml", drawing.as_str()),
            ("xl/drawings/_rels/drawing1.xml.rels", rels),
            ("xl/media/image1.png", "image"),
            ("[Content_Types].xml", "<Types></Types>"),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let edit = serde_json::json!({"drawingPath":"xl/drawings/drawing1.xml","drawingIndex":0,"remove":true});
        edit_visuals(&mut pkg, &[edit], &mut HashSet::new()).unwrap();
        assert!(pkg.has("xl/media/image1.png").unwrap());
        assert!(
            pkg.read_text("xl/drawings/_rels/drawing1.xml.rels")
                .unwrap()
                .contains("rId1")
        );
        assert_eq!(
            anchor_spans(&pkg.read_text("xl/drawings/drawing1.xml").unwrap())
                .unwrap()
                .len(),
            1
        );
    }
}
