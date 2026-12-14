//! Resolve sensitive labels only. A search must never report a hidden match.
use super::{Callback, Value, items, json};
use pptx_engine::redaction_xml::has_redact_ext_in;

fn paragraphs(v: &Value) -> Option<&str> {
    items(v["text"].get("paragraphs"))
        .iter()
        .flat_map(|p| items(p.get("runs")))
        .find_map(mark)
}
fn mark(v: &Value) -> Option<&str> {
    v["redact"].as_str().filter(|s| !s.is_empty())
}
pub fn label(el: &Value) -> Option<&str> {
    mark(el).or_else(|| match el["type"].as_str()? {
        "text" | "shape" => paragraphs(el),
        "table" => items(el.get("rows"))
            .iter()
            .flat_map(|r| items(Some(r)))
            .find_map(paragraphs),
        "group" => items(el.get("children")).iter().find_map(label),
        _ => None,
    })
}

pub fn scope(name: &str) -> &'static str {
    match name {
        "setText"
        | "deleteElement"
        | "setTableCell"
        | "tableMerge"
        | "tableStructure"
        | "ungroupElement"
        | "replacePicture"
        | "addMedia"
        | "insertEquation"
        | "pasteElements"
        | "setShapeCustomGeometry"
        | "setChart" => "element",
        "deleteSlide" => "slide",
        "setNotes" => "notes",
        _ => "none",
    }
}

pub fn check(name: &str, v: &Value, callback: &Callback<'_>) -> Result<Value, String> {
    let (label, what) = match scope(name) {
        "element" => (label(v), format!("{name} edit")),
        "slide" | "notes" => {
            let found = items(Some(v)).iter().find_map(label);
            let hit = if found.is_some() {
                found
            } else {
                let xml = callback("notes", json!([]))?;
                if let Some(s) = xml.as_str() {
                    if s.len() > 16 * 1024 * 1024 {
                        return Err("notes exceed size limit".into());
                    }
                    has_redact_ext_in(s)?.then_some("private")
                } else {
                    None
                }
            };
            (
                hit,
                if name == "setNotes" {
                    "notes edit"
                } else {
                    "page delete"
                }
                .into(),
            )
        }
        _ => return Ok(Value::Null),
    };
    Ok(match label {
        None => Value::Null,
        Some(l) => {
            json!({"label":l,"message":format!("this {what} would overwrite text withheld from AI ({{{{{l}}}}}). Its words stay in the deck; work around the placeholder instead of replacing it.")})
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_content_and_notes_are_guarded_without_exposing_text() {
        let group = json!({"type":"group","children":[{"type":"table","rows":[[{"text":{"paragraphs":[{"runs":[{"text":"secret","redact":"mark"}]}]}}]]}]});
        let no_notes = |_: &str, _: Value| Err("unexpected callback".to_string());
        assert_eq!(label(&group), Some("mark"));
        assert_eq!(check("findReplace", &group, &no_notes), Ok(Value::Null));
        let result = check("deleteSlide", &json!([group]), &no_notes);
        assert!(result.is_ok_and(|v| v["label"] == "mark" && !v.to_string().contains("secret")));
        assert!(check("setNotes", &Value::Null, &no_notes).is_err());
    }
}
