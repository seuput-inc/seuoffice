//! Resolve parse ids, persisted ids, and the numeric alias without cloning
//! the graph of elements or serializing media and chart workbooks.
use super::{Value, items, json};
use jscompat::{Slot, value_to_string};
use pptx_engine::{
    identity::{element_durable_id, group_child_durable_id, matches_element_ref, slide_durable_id},
    types::{ByteAnchor, Slide, SlideElement, TextElement},
};

pub fn identity(v: &Value) -> SlideElement {
    let nv_id = v
        .get("nvId")
        .filter(|v| !v.is_null())
        .map(|v| value_to_string(Some(v)));
    let anchor = v["xml"].as_str().map(|s| ByteAnchor {
        original_xml: s.into(),
        sp_index: 0,
        range: [0, 0],
        gap_after: None,
    });
    SlideElement::Text(Box::new(TextElement {
        id: Slot::of(v["id"].as_str().unwrap_or_default().into()),
        anchor: Slot::maybe(anchor),
        nv_id: Slot::maybe(nv_id),
        ..TextElement::default()
    }))
}

pub fn child(group: &Value, children: &Value, id: &Value) -> Result<Value, String> {
    let parent = identity(group);
    let target = id.as_str().unwrap_or_default();
    for raw in items(Some(children)) {
        let child = identity(raw);
        if target == child.id()
            || group_child_durable_id(&parent, &child)?.as_deref() == Some(target)
            || element_durable_id(&child)?.as_deref() == Some(target)
        {
            return Ok(json!(child.id()));
        }
    }
    Ok(id.clone())
}

pub fn element(req: &Value, elements: &Value) -> Result<Value, String> {
    let name = req["op"].as_str().unwrap_or_default();
    let group = req["group"] == true;
    let place = req["where"].as_str().unwrap_or_default();
    let Some(id) = req["id"].as_str().filter(|s| !s.is_empty()) else {
        return Err(if group {
            format!(r#"op "{name}": "group" must be the group element's id."#)
        } else {
            format!(r#"op "{name}" needs target.el (an element id on {place})."#)
        });
    };
    let mut available = vec![];
    for (index, raw) in items(Some(elements)).iter().enumerate() {
        if group && raw["type"] != "group" {
            continue;
        }
        let el = identity(raw);
        if matches_element_ref(&el, id)? {
            if let Some(types) = req["types"]
                .as_array()
                .filter(|v| !v.contains(&raw["type"]))
            {
                let typ = raw["type"].as_str().unwrap_or_default();
                let allowed = types
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("/");
                return Err(format!(
                    r#"op "{name}" targets a {typ} element — it only works on {allowed} elements."#
                ));
            }
            return Ok(json!(index));
        }
        available.push(if let Some(d) = element_durable_id(&el)? {
            format!("{} ({d})", el.id())
        } else {
            el.id().to_owned()
        });
    }
    let available = available.join(", ");
    Err(if group {
        format!(r#"op "{name}": no group "{id}" on {place}. Available groups: [{available}]."#)
    } else {
        format!(r#"op "{name}": no element "{id}" on {place}. Available: [{available}]."#)
    })
}

pub fn slide(req: &Value, paths: &Value) -> Result<Value, String> {
    let name = req["op"].as_str().unwrap_or_default();
    let slides = items(Some(paths));
    match &req["id"] {
        Value::String(id) => {
            let mut available = vec![];
            for (index, path) in slides.iter().enumerate() {
                let durable = slide_durable_id(&Slide {
                    path: Slot::of(path.as_str().unwrap_or_default().to_owned()),
                    ..Slide::default()
                });
                if durable == *id {
                    return Ok(json!(index));
                }
                available.push(durable);
            }
            Err(format!(
                r#"op "{name}": no slide "{id}". Available: [{}]."#,
                available.join(", ")
            ))
        }
        Value::Number(n) => {
            if n.as_u64().is_some_and(|x| x < slides.len() as u64) {
                Ok(json!(n))
            } else {
                Err(format!(
                    r#"op "{name}": slide index {n} is out of range (0-{})."#,
                    slides.len() as i64 - 1
                ))
            }
        }
        _ => Err(format!(
            r#"op "{name}" needs target.slide (a 0-based index or a durable "s_<n>" id; this deck has {} slide(s))."#,
            slides.len()
        )),
    }
}
