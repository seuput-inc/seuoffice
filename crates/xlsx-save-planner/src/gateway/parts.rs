//! Workbook metadata and read-only styles used outside the save planner.
use crate::{external_links, style_entries::resolved, styles::attr, xml};
use jscompat::to_number;
use serde_json::{Value, json};
use std::collections::HashSet;

fn color(el: &xml::Element) -> Option<Value> {
    if let Some(theme) = el.attribute("theme") {
        let index = to_number(theme);
        if !(0.0..=11.0).contains(&index) || index.fract() != 0.0 {
            return None;
        }
        let tint = el.attribute("tint").map_or(0.0, to_number);
        return Some(if tint == 0.0 || !tint.is_finite() {
            json!({"theme":index})
        } else {
            json!({"theme":index,"tint":(tint*1e6+0.5).floor()/1e6})
        });
    }
    let rgb = el.attribute("rgb")?;
    let hex = if rgb.len() == 8 { rgb.get(2..)? } else { rgb };
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Value::String(format!("#{}", hex.to_ascii_uppercase())))
}
fn fill(raw: &str, patterns: &[Value]) -> Result<Value, String> {
    if let Some(gradient) = xml::first_element(raw, "gradientFill")? {
        let mut stops = Vec::new();
        for stop in xml::root_elements(raw, "stop")? {
            if let Some(pos) = stop.attribute("position")
                && let Some(inner) = raw.get(stop.open_end..stop.close_start)
                && let Some(c) = xml::first_element(inner, "color")?.as_ref().and_then(color)
            {
                stops.push(json!({"position":to_number(pos),"color":c}));
            }
        }
        if stops.len() < 2 {
            return Ok(Value::Null);
        }
        let mut value = json!({"stops":stops});
        if gradient.attribute("type") == Some("path") {
            value["type"] = json!("path");
            for key in ["left", "right", "top", "bottom"] {
                if let Some(n) = gradient.attribute(key) {
                    value[key] = json!(to_number(n));
                }
            }
        } else if let Some(angle) = gradient.attribute("degree") {
            value["angle"] = json!(to_number(angle));
        }
        return Ok(json!({"gradient":value}));
    }
    let Some(pattern) = xml::first_element(raw, "patternFill")? else {
        return Ok(Value::Null);
    };
    let Some(name) = pattern
        .attribute("patternType")
        .filter(|s| patterns.iter().any(|v| v.as_str() == Some(*s)))
    else {
        return Ok(Value::Null);
    };
    let Some(fg) = xml::first_element(raw, "fgColor")?.as_ref().and_then(color) else {
        return Ok(Value::Null);
    };
    let mut value = json!({"pattern":name,"fg":fg});
    if let Some(bg) = xml::first_element(raw, "bgColor")?.as_ref().and_then(color) {
        value["bg"] = bg;
    }
    Ok(value)
}
pub(super) fn styles(raw: &str, patterns: &[Value]) -> Result<Value, String> {
    let section = |name: &str| -> Result<&str, String> {
        Ok(xml::first_element(raw, name)?
            .and_then(|e| raw.get(e.open_end..e.close_start))
            .unwrap_or_default())
    };
    let xfs = resolved(section("cellXfs")?, "xf")
        .into_iter()
        .map(|xf| {
            let number = |key| attr(xf, key).map_or(0., to_number);
            json!({"fillId":number("fillId"),"fontId":number("fontId")})
        })
        .collect::<Vec<_>>();
    let fills = resolved(section("fills")?, "fill")
        .into_iter()
        .map(|entry| fill(entry, patterns))
        .collect::<Result<Vec<_>, _>>()?;
    let mut fonts = Vec::new();
    for font in resolved(section("fonts")?, "font") {
        fonts.push(xml::first_element(font, "color")?.as_ref().and_then(color));
    }
    Ok(json!({"xfs":xfs,"fills":fills,"fontColors":fonts}))
}

pub(super) fn remove(raw: &str, tag: &str, key: &str, value: &str) -> Result<String, String> {
    let Some(e) = xml::root_elements(raw, tag)?
        .into_iter()
        .find(|e| e.attribute(key) == Some(value))
    else {
        return Ok(raw.to_owned());
    };
    let tail = raw
        .get(e.end..)
        .ok_or("Invalid relationship element.")?
        .trim_start_matches(jscompat::is_js_space);
    Ok(xml::splice(raw, e.start, raw.len() - tail.len(), ""))
}

pub(super) fn links(
    book: &str,
    rels: &str,
    types: Option<&str>,
    indices: &[Value],
) -> Result<Value, String> {
    let entries = xml::root_elements(book, "externalReference")?
        .into_iter()
        .filter(|e| e.attribute("r:id").is_some())
        .collect::<Vec<_>>();
    let relationships = xml::root_elements(rels, "Relationship")?;
    let mut broken = HashSet::new();
    let mut removed = Vec::new();
    let mut parts = Vec::new();
    let mut relations = rels.to_string();
    let mut content_types = types.map(str::to_owned);
    for index in indices {
        let n = index
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i > 0)
            .ok_or("external link indices must be positive integers")?;
        if !broken.insert(n) {
            continue;
        }
        let entry = entries
            .get(n - 1)
            .ok_or_else(|| format!("no external link {n}: the workbook has {}", entries.len()))?;
        let id = entry.attribute("r:id").ok_or("Missing relationship id.")?;
        removed.push(entry.clone());
        relations = remove(&relations, "Relationship", "Id", id)?;
        if let Some(rel) = relationships.iter().find(|r| r.attribute("Id") == Some(id))
            && rel
                .attribute("Type")
                .is_some_and(|t| t.ends_with("/externalLink"))
            && let Some(target) = rel.attribute("Target")
        {
            let path = crate::resolve_rel_target("xl/workbook.xml", target)?;
            if let Some(types) = &mut content_types {
                *types = remove(types, "Override", "PartName", &format!("/{path}"))?;
            }
            let related = xml::rels_path(&path);
            parts.push(path);
            parts.push(related);
        }
    }
    removed.sort_by_key(|e| e.start);
    let mut book = xml::remove_elements(book, &removed);
    if xml::first_element(&book, "externalReference")?.is_none()
        && let Some(block) = xml::first_element(&book, "externalReferences")?
    {
        book = xml::remove_elements(&book, &[block]);
    }
    Ok(
        json!({"workbook":external_links::workbook(&book,&broken)?,"rels":relations,"types":content_types,"removed":parts}),
    )
}

pub(super) fn sheet_list(raw: &str) -> Result<Value, String> {
    let mut list = Vec::new();
    for element in xml::root_elements(raw, "sheet")? {
        let Some(name) = element.attribute("name") else {
            continue;
        };
        let state = element.attribute("state");
        let tag = raw
            .get(element.start..element.end)
            .ok_or("Invalid sheet.")?;
        list.push(json!({"xml":tag,"name":name,"sheetId":element.attribute("sheetId"),"hidden":matches!(state,Some("hidden"|"veryHidden")),"veryHidden":state==Some("veryHidden"),"relationshipId":xml::sheet_rel_id(&element)}));
    }
    Ok(Value::Array(list))
}

pub(super) fn worksheet_path(rels: &str, id: &str) -> Result<String, String> {
    let rel = xml::root_elements(rels, "Relationship")?
        .into_iter()
        .find(|el| el.attribute("Id") == Some(id));
    let target = rel
        .as_ref()
        .and_then(|r| r.attribute("Target"))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Relationship {id} was not found."))?;
    let target = target
        .strip_prefix("/xl/")
        .or_else(|| target.strip_prefix("xl/"))
        .unwrap_or(target);
    crate::resolve_rel_target("xl/workbook.xml", target)
}

pub(super) fn rename(book: &str, before: &str, after: &str) -> Result<String, String> {
    let el = xml::root_elements(book, "sheet")?
        .into_iter()
        .find(|e| e.attribute("name") == Some(before))
        .ok_or_else(|| format!("Sheet \"{before}\" was not found."))?;
    let tag = book
        .get(el.start..el.open_end)
        .ok_or("Invalid sheet tag.")?;
    let (_, _, start, end) = xml::find_attr_span(tag, "name").ok_or("Invalid sheet name.")?;
    Ok(xml::splice(
        book,
        el.start + start,
        el.start + end,
        &xml::escape(after),
    ))
}
