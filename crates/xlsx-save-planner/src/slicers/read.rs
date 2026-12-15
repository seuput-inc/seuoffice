//! The host supplies only slicer parts and relationship files. Resolve the
//! workbook links first so cache definitions can be read one at a time.
use super::{SLICER_REL, read_controls, x14_cache_id};
use crate::{
    resolve_rel_target,
    xml::{parse_rels, root_elements, sheet_rel_id},
};
use serde_json::{Value, json};
use std::collections::HashMap;

const BOOK: &str = "xl/workbook.xml";

pub(crate) fn bindings(book: &str, rels: &str) -> Result<Value, String> {
    let targets: HashMap<_, _> = parse_rels(rels)?
        .into_iter()
        .map(|r| (r.id, r.target))
        .collect();
    let mut sheets = HashMap::new();
    let mut definitions = serde_json::Map::new();
    for (tag, field) in [("sheet", "sheetId"), ("pivotCache", "cacheId")] {
        for el in root_elements(book, tag)? {
            let Some(id) = el.attribute(field) else {
                continue;
            };
            let Some(target) = sheet_rel_id(&el).and_then(|r| targets.get(&r)) else {
                continue;
            };
            let path = resolve_rel_target(BOOK, target)?;
            if tag == "sheet" {
                sheets.insert(path, format!("sheet-{id}"));
            } else if let Ok(id) = id.parse::<u64>() {
                definitions.insert(id.to_string(), Value::String(path));
            }
        }
    }
    Ok(json!({"sheets":sheets,"definitions":definitions}))
}

pub(crate) fn hosts(path: &str, rels: &str) -> Result<Value, String> {
    let mut parts = Vec::new();
    for rel in parse_rels(rels)?
        .into_iter()
        .filter(|r| r.kind == SLICER_REL)
    {
        parts.push(resolve_rel_target(path, &rel.target)?);
    }
    Ok(json!(parts))
}

pub(crate) fn definition(xml: &str) -> Result<Value, String> {
    Ok(json!(x14_cache_id(xml)?))
}

pub(crate) fn cache(path: &str, xml: &str) -> Result<Value, String> {
    let Some(root) = root_elements(xml, "slicerCacheDefinition")?
        .into_iter()
        .next()
    else {
        return Ok(Value::Null);
    };
    let (Some(name), Some(source)) = (root.attribute("name"), root.attribute("sourceName")) else {
        return Ok(Value::Null);
    };
    let Some(tabular) = root_elements(xml, "tabular")?.into_iter().next() else {
        return Ok(Value::Null);
    };
    let id = tabular
        .attribute("pivotCacheId")
        .or_else(|| root.attribute("pivotCacheId"))
        .and_then(|s| s.parse::<u64>().ok());
    let mut selected = None;
    if let Some(items) = root_elements(xml, "items")?.into_iter().next()
        && let Some(body) = xml.get(items.open_end..items.close_start)
        && items.end != items.open_end
    {
        let indices = root_elements(body, "i")?
            .into_iter()
            .filter(|el| el.attribute("s") == Some("1"))
            .filter_map(|el| el.attribute("x")?.parse::<u64>().ok())
            .collect::<Vec<_>>();
        selected = Some(indices);
    }
    Ok(
        json!({"name":name,"path":path,"sourceName":source,"pivotCacheId":id,"selectedItems":selected}),
    )
}

pub(crate) fn controls(xml: &str) -> Result<Value, String> {
    Ok(Value::Array(
        read_controls(xml)?
            .into_iter()
            .map(|c| json!({"name":c.name,"cacheName":c.cache,"caption":c.caption}))
            .collect(),
    ))
}
