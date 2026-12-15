//! Legacy note comments and VML drawing updates.
mod threaded;

pub(super) fn read_legacy(xml: &str) -> Result<Value, String> {
    let entries = threaded::legacy_comments(xml)?;
    Ok(Value::Object(
        entries
            .into_iter()
            .map(|(key, entry)| {
                (
                    key,
                    serde_json::json!({"author":entry.author,"text":entry.text}),
                )
            })
            .collect(),
    ))
}
use super::{
    cells,
    package::PackageEditor,
    sheets,
    state::{PlannerState, resolve_rel_target},
    xml::{
        EMPTY_RELS, JsonExt, REL_NS, XML_DECL, encode_xlsx_escapes, ensure_root_xmlns_r,
        escape_quot, find_attr_dq, find_cap, insert_before_or_end, max_u64_cap, parse_rels, regex,
        rels_path, remove_blocks, remove_matches, splice,
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
const VML: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing";
const VML_HEADER: &str = "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"1\"/></o:shapelayout><v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/><v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>";

fn xlsx(s: &str) -> String {
    escape_quot(&encode_xlsx_escapes(s))
}
fn target(xml: &str, kind: &str) -> Result<Option<String>, String> {
    Ok(parse_rels(xml)?
        .into_iter()
        .find(|r| r.kind == kind && !r.target.is_empty())
        .map(|r| r.target))
}
fn remove_rel(xml: &str, kind: &str) -> Result<String, String> {
    Ok(
        match parse_rels(xml)?.into_iter().find(|r| r.kind == kind) {
            Some(r) => splice(xml, r.start, r.end, ""),
            None => xml.to_owned(),
        },
    )
}
fn append_rel(xml: &str, id: &str, kind: &str, target: &str) -> String {
    xml.replacen(
        "</Relationships>",
        &format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/></Relationships>"),
        1,
    )
}
fn note_ref(note: &Value) -> Result<String, String> {
    Ok(cells::address(
        cells::coordinate(note, "row")? + 1,
        cells::coordinate(note, "column")?,
    ))
}
#[derive(Clone)]
struct Legacy {
    author: String,
    text: String,
}
fn comments(notes: &[Value], overrides: &HashMap<String, Legacy>) -> Result<String, String> {
    let (mut authors, mut body) = (Vec::<String>::new(), String::new());
    for note in notes {
        let key = note_ref(note)?;
        let fallback = Legacy {
            author: note.str_or("author").into(),
            text: note.str_or("text").into(),
        };
        let entry = overrides.get(&key).unwrap_or(&fallback);
        let id = authors
            .iter()
            .position(|v| v == &entry.author)
            .unwrap_or_else(|| {
                authors.push(entry.author.clone());
                authors.len() - 1
            });
        body.push_str(&format!(
            "<comment ref=\"{key}\" authorId=\"{id}\"><text><t xml:space=\"preserve\">{}</t></text></comment>",
            xlsx(&entry.text)
        ));
    }
    let author_xml: String = authors
        .iter()
        .map(|s| format!("<author>{}</author>", xlsx(s)))
        .collect();
    Ok(format!(
        "{XML_DECL}<comments xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><authors>{author_xml}</authors><commentList>{body}</commentList></comments>"
    ))
}
#[derive(Clone)]
struct Picture {
    fill: String,
    width: Option<String>,
    height: Option<String>,
}
fn strip_shapes(xml: &str) -> Result<String, String> {
    remove_blocks(
        xml.to_owned(),
        r"<v:shape\b(?![^>]*/>)[\s\S]*?</v:shape>",
        |s| s.contains("ObjectType=\"Note\""),
    )
}
fn carried(xml: &str) -> Result<HashMap<String, Picture>, String> {
    let mut map = HashMap::new();
    for m in regex(r"<v:shape\b[\s\S]*?</v:shape>")?.try_find_iter(xml) {
        let s = m.map_err(|e| e.to_string())?.as_str();
        if !s.contains("ObjectType=\"Note\"") {
            continue;
        }
        let fill = find_cap(s, r"(<v:fill\b[^>]*/>)", 1)?
            .filter(|f| {
                f.contains("type=\"frame\"") && (f.contains("relid=\"") || f.contains("r:id=\""))
            })
            .or(find_cap(
                s,
                r#"(<v:imagedata\b[^>]*\br:id="[^"]+"[^>]*/>)"#,
                1,
            )?);
        let (Some(fill), Some(row), Some(col)) = (
            fill,
            find_cap(s, r"<x:Row>(\d+)</x:Row>", 1)?,
            find_cap(s, r"<x:Column>(\d+)</x:Column>", 1)?,
        ) else {
            continue;
        };
        let style = find_attr_dq(s, "style")?.unwrap_or_default();
        let prop = |name: &str| {
            style
                .split(';')
                .find_map(|v| v.trim().strip_prefix(name).map(str::to_owned))
        };
        map.insert(
            format!("{col}:{row}"),
            Picture {
                fill,
                width: prop("width:"),
                height: prop("height:"),
            },
        );
    }
    Ok(map)
}
fn shape(
    note: &Value,
    index: usize,
    first: usize,
    picture: Option<&Picture>,
) -> Result<String, String> {
    let (row, col) = (
        cells::coordinate(note, "row")?,
        cells::coordinate(note, "column")?,
    );
    let (size, paint) = if let Some(p) = picture {
        (
            format!(
                "{}{}",
                p.width
                    .as_ref()
                    .map(|v| format!("width:{v};"))
                    .unwrap_or_default(),
                p.height
                    .as_ref()
                    .map(|v| format!("height:{v};"))
                    .unwrap_or_default()
            ),
            format!(" o:insetmode=\"auto\">{}", p.fill),
        )
    } else {
        ("width:108pt;height:60pt;".into()," fillcolor=\"#ffffe1\" o:insetmode=\"auto\"><v:fill color2=\"#ffffe1\"/><v:shadow on=\"t\" color=\"black\" obscured=\"t\"/>".into())
    };
    Ok(format!(
        "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" style=\"position:absolute;margin-left:80pt;margin-top:2pt;{size}z-index:{};visibility:hidden\"{paint}<v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\"><div style=\"text-align:left\"></div></v:textbox><x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/><x:Anchor>{},15,{row},2,{},15,{},2</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>{row}</x:Row><x:Column>{col}</x:Column></x:ClientData></v:shape>",
        first + index,
        index + 1,
        col + 1,
        col + 4,
        row + 4
    ))
}
fn picture(
    pkg: &mut PackageEditor<'_>,
    vml: &str,
    p: &Value,
    touched: &mut HashSet<String>,
) -> Result<Picture, String> {
    let mime = p.req_str("mediaType", "Note picture type missing")?;
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpeg",
        "image/gif" => "gif",
        _ => return Err("Invalid note picture type".into()),
    };
    let media = pkg.allocate_free_path(
        "xl/media/image",
        &format!(".{ext}"),
        "No free part name for the comments part.",
    )?;
    let bytes = STANDARD
        .decode(p.req_str("base64", "Note picture data missing")?)
        .map_err(|e| e.to_string())?;
    pkg.add_binary(&media, bytes)?;
    touched.insert(media.clone());
    pkg.ensure_default_type(ext, mime, touched)?;
    let rp = rels_path(vml);
    let existing = pkg.read_optional(&rp)?;
    let xml = existing.as_deref().map_or(EMPTY_RELS, String::as_str);
    let id = sheets::next_free_relationship_id(xml);
    let target = format!("../media/{}", media.rsplit('/').next().unwrap_or(""));
    let next = append_rel(
        xml,
        &id,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
        &target,
    );
    pkg.upsert_touched(&rp, next, existing.is_some(), touched)?;
    let px = |k, err| -> Result<f64, String> { Ok(p.f64_f(k).ok_or(err)?.round().max(1.) * 0.75) };
    let (w, h) = (
        px("widthPx", "Note picture width missing")?,
        px("heightPx", "Note picture height missing")?,
    );
    let scale = (255. / w.max(h)).min(1.);
    let pt = |v: f64| {
        format!(
            "{}pt",
            jscompat::number_to_string((v * scale * 100.).round().max(100.) / 100.)
        )
    };
    let title = p
        .str_f("name")
        .filter(|s| !s.is_empty())
        .map(|v| format!(" o:title=\"{}\"", escape_quot(v)))
        .unwrap_or_default();
    Ok(Picture {
        fill: format!(
            "<v:fill o:relid=\"{id}\"{title} recolor=\"t\" rotate=\"t\" type=\"frame\"/>"
        ),
        width: Some(pt(w)),
        height: Some(pt(h)),
    })
}

fn apply_sheet(
    pkg: &mut PackageEditor<'_>,
    path: &str,
    notes: &[Value],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let relpath = rels_path(path);
    let existing_rels = pkg.read_optional(&relpath)?;
    let has_rels = existing_rels.is_some();
    let mut rels = existing_rels
        .as_deref()
        .map_or_else(|| EMPTY_RELS.to_owned(), Clone::clone);
    let comments_path = target(&rels, COMMENTS)?
        .map(|t| resolve_rel_target(path, &t))
        .transpose()?;
    let vml_path = target(&rels, VML)?
        .map(|t| resolve_rel_target(path, &t))
        .transpose()?;
    let existing = match &comments_path {
        Some(p) => pkg.read_optional(p)?,
        None => None,
    };
    let threaded = threaded::sync(
        pkg,
        path,
        &rels,
        notes,
        existing.as_deref().map(String::as_str),
        touched,
    )?;
    let mut changed = threaded.rels_xml != rels;
    rels = threaded.rels_xml;
    if threaded.part_removed
        && let Some(part) = threaded.part_path
    {
        rels = remove_rel(&rels, threaded::REL_TYPE)?;
        changed = true;
        pkg.remove_override(&part, touched)?;
    }
    if notes.is_empty() {
        let Some(comments_path) = comments_path else {
            if changed {
                pkg.upsert_touched(&relpath, rels, has_rels, touched)?;
            }
            return Ok(());
        };
        pkg.remove_touched(&comments_path, touched);
        rels = remove_rel(&rels, COMMENTS)?;
        pkg.remove_override(&comments_path, touched)?;
        if let Some(vml) = vml_path.filter(|p| pkg.has(p).unwrap_or(false)) {
            let remaining = strip_shapes(&pkg.read_text(&vml)?)?;
            if remaining.contains("<v:shape") {
                pkg.write_touched(&vml, remaining, touched)?;
            } else {
                pkg.remove_touched(&vml, touched);
                rels = remove_rel(&rels, VML)?;
                let xml = pkg.read_text(path)?;
                let next = remove_matches(&xml, r"<legacyDrawing\b[^>]*/>")?;
                pkg.write_if_changed(path, &xml, next, touched)?;
            }
        }
        return pkg.write_touched(&relpath, rels, touched);
    }
    let comments_path = if let Some(comments_path) = comments_path {
        pkg.write_touched(&comments_path, comments(notes, &threaded.legacy)?, touched)?;
        comments_path
    } else {
        let p = pkg.allocate_free_path(
            "xl/comments",
            ".xml",
            "No free part name for the comments part.",
        )?;
        let id = sheets::next_free_relationship_id(&rels);
        rels = append_rel(
            &rels,
            &id,
            COMMENTS,
            &format!("../{}", p.strip_prefix("xl/").unwrap_or(&p)),
        );
        changed = true;
        pkg.add_touched(&p, comments(notes, &threaded.legacy)?, touched);
        p
    };
    let (vml, original, new_vml) = if let Some(vml) =
        vml_path.filter(|p| pkg.has(p).unwrap_or(false))
    {
        let original = (*pkg.read_text(&vml)?).clone();
        (vml, original, false)
    } else {
        let vml = pkg.allocate_free_path(
            "xl/drawings/vmlDrawing",
            ".vml",
            "No free part name for the comments part.",
        )?;
        let id = sheets::next_free_relationship_id(&rels);
        rels = append_rel(
            &rels,
            &id,
            VML,
            &format!("../drawings/{}", vml.rsplit('/').next().unwrap_or("")),
        );
        changed = true;
        let xml = pkg.read_text(path)?;
        if !xml.contains("<legacyDrawing") {
            let next = ensure_root_xmlns_r(&xml, REL_NS)?;
            let next = insert_before_or_end(
                &next,
                &format!("<legacyDrawing r:id=\"{id}\"/>"),
                r"<legacyDrawingHF\b|<picture\b|<oleObjects\b|<controls\b|<webPublishItems\b|<tableParts\b|<extLst\b",
                "</worksheet>",
                "Worksheet has no closing element.",
            )?;
            pkg.write_touched(path, next, touched)?;
        }
        (vml, format!("{VML_HEADER}</xml>"), true)
    };
    let previous = carried(&original)?;
    let mut remaining = strip_shapes(&original)?;
    let first = max_u64_cap(&remaining, r#"\bid="_x0000_s(\d+)""#, 1024)? as usize + 1;
    let mut shapes = String::new();
    for (i, note) in notes.iter().enumerate() {
        let (row, col) = (
            cells::coordinate(note, "row")?,
            cells::coordinate(note, "column")?,
        );
        let selected = match note.get("picture") {
            Some(Value::Null) => None,
            Some(value) => Some(picture(pkg, &vml, value, touched)?),
            None => previous.get(&format!("{col}:{row}")).cloned(),
        };
        shapes.push_str(&shape(note, i, first, selected.as_ref())?);
    }
    let end = remaining
        .rfind("</xml>")
        .ok_or_else(|| format!("{vml} is not a VML drawing."))?;
    remaining.insert_str(end, &shapes);
    pkg.upsert_touched(&vml, remaining, !new_vml, touched)?;
    pkg.ensure_override(
        &comments_path,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml",
        touched,
    )?;
    pkg.ensure_default_type(
        "vml",
        "application/vnd.openxmlformats-officedocument.vmlDrawing",
        touched,
    )?;
    if changed {
        pkg.upsert_touched(&relpath, rels, has_rels, touched)?;
    }
    Ok(())
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for item in resolved.arr_or_empty("noteStates") {
        let name = item.req_str("sheetName", "Note sheet name missing")?;
        let notes = item.req_arr("notes", "Note snapshot missing")?;
        let path = state.path_for(pkg, name)?;
        apply_sheet(pkg, &path, notes, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_escape_and_reuse_author() {
        let n = vec![
            serde_json::json!({"row":0,"column":0,"author":"A","text":"x&\r"}),
            serde_json::json!({"row":1,"column":0,"author":"A","text":"ok"}),
        ];
        let x = comments(&n, &HashMap::new()).unwrap();
        assert!(x.contains("x&amp;_x000D_"));
        assert_eq!(x.matches("<author>").count(), 1);
    }
    #[test]
    fn foreign_shapes_survive() {
        let s = "<xml><v:shape><x:ClientData ObjectType=\"Note\"/></v:shape><v:shape id=\"button\"/></xml>";
        assert!(strip_shapes(s).unwrap().contains("button"));
    }
}
