//! AcroForm widget policy over the request-owned pdf-lib object session.
use super::forms::{date_format, widget_box};
use super::session::Session;
use super::{boolean, field, ipc_as_rect, list, number, page_idx, text};
use serde_json::{Value, json};
use shell_contract::IpcValue;

fn rect(value: Option<&IpcValue>) -> Result<[f64; 4], String> {
    ipc_as_rect(value).ok_or_else(|| "invalid form widget rectangle".into())
}
fn normalized(rect: [f64; 4]) -> [f64; 4] {
    [
        jscompat::math_min(rect[0], rect[2]),
        jscompat::math_min(rect[1], rect[3]),
        jscompat::math_max(rect[0], rect[2]),
        jscompat::math_max(rect[1], rect[3]),
    ]
    .map(|n| jscompat::math_round(n * 100.) / 100.)
}
fn handle(value: &Value) -> Result<u64, String> {
    value
        .as_u64()
        .filter(|n| *n != 0)
        .ok_or_else(|| "invalid PDF object handle".into())
}
fn get_handle(session: &mut Session, value: Value) -> Result<u64, String> {
    handle(&session.exchange(value)?)
}
fn same(session: &mut Session, left: u64, right: u64) -> Result<bool, String> {
    session
        .exchange(json!({"op":"same", "left":left, "right":right}))?
        .as_bool()
        .ok_or_else(|| "invalid PDF identity response".into())
}
fn widget_ref(id: &str) -> Option<(u64, u64)> {
    let (object, generation) = id.split_once('R')?;
    if object.is_empty()
        || !object.bytes().all(|b| b.is_ascii_digit())
        || !generation.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((
        object.parse().ok()?,
        if generation.is_empty() {
            0
        } else {
            generation.parse().ok()?
        },
    ))
}
fn append_annotation(session: &mut Session, page: usize, reference: u64) -> Result<(), String> {
    let page = get_handle(session, json!({"op":"page", "index":page}))?;
    let current =
        session.exchange(json!({"op":"read", "target":page, "key":"Annots", "resolve":true}))?;
    let array = if current.is_null() {
        let array = get_handle(session, json!({"op":"make", "value":{"array":[]}}))?;
        session.set(page, "Annots", json!({"ref":array}))?;
        array
    } else {
        handle(&current)?
    };
    session.cmd(json!({"op":"push", "target":array, "value":{"ref":reference}}))
}
fn detach_annotation(
    session: &mut Session,
    page_count: usize,
    reference: u64,
) -> Result<(), String> {
    for index in 0..page_count {
        let page = get_handle(session, json!({"op":"page", "index":index}))?;
        let array = session
            .exchange(json!({"op":"read", "target":page, "key":"Annots", "resolve":true}))?;
        if array.is_null() {
            continue;
        }
        let array = handle(&array)?;
        let size = session
            .exchange(json!({"op":"arraySize", "target":array}))?
            .as_u64()
            .ok_or("invalid PDF annotation array size")?;
        for at in (0..size).rev() {
            let item = get_handle(
                session,
                json!({"op":"arrayRead", "target":array, "index":at}),
            )?;
            if same(session, item, reference)? {
                session.cmd(json!({"op":"remove", "target":array, "index":at}))?;
            }
        }
    }
    Ok(())
}
fn install_date_actions(session: &mut Session, target: u64, format: &str) -> Result<(), String> {
    let format = date_format(format);
    let actions = json!({"dict":{
        "F":{"dict":{"S":{"name":"JavaScript"},"JS":{"literal":format!("AFDate_FormatEx(\"{format}\");")}}},
        "K":{"dict":{"S":{"name":"JavaScript"},"JS":{"literal":format!("AFDate_KeystrokeEx(\"{format}\");")}}}
    }});
    session.set(target, "AA", actions)
}
fn add_signature(
    session: &mut Session,
    page: usize,
    name: &str,
    required: bool,
    area: [f64; 4],
) -> Result<(), String> {
    let page_ref = get_handle(session, json!({"op":"pageRef", "index":page}))?;
    let value = json!({"dict":{
        "Type":{"name":"Annot"}, "Subtype":{"name":"Widget"}, "FT":{"name":"Sig"},
        "T":{"text":name}, "Ff":if required {2} else {0}, "F":4,
        "Rect":{"array":normalized(area)}, "P":{"ref":page_ref},
        "MK":{"dict":{"BC":{"array":[0.45,0.45,0.45]}}}
    }});
    let reference = get_handle(
        session,
        json!({"op":"make", "value":value, "register":true}),
    )?;
    session.cmd(json!({"op":"formAddField", "ref":reference}))?;
    append_annotation(session, page, reference)
}
fn apply_widget_edits(
    session: &mut Session,
    edits: &[IpcValue],
    page_count: usize,
) -> Result<(), String> {
    for edit in edits {
        let name = text(field(edit, "fieldName")).unwrap_or("");
        let found = session.exchange(json!({"op":"fieldFind", "name":name}))?;
        if found.is_null() {
            continue;
        }
        let field_handle = handle(found.get("handle").ok_or("invalid PDF field response")?)?;
        let kind = found
            .get("kind")
            .and_then(Value::as_str)
            .ok_or("invalid PDF field response")?;
        let widgets = found
            .get("widgets")
            .and_then(Value::as_array)
            .ok_or("invalid PDF field widgets")?;
        let candidate = if let Some((object, generation)) =
            text(field(edit, "widgetId")).and_then(widget_ref)
        {
            let value = session
                .exchange(json!({"op":"lookupRef", "object":object, "generation":generation}))?;
            (!value.is_null()).then(|| handle(&value)).transpose()?
        } else {
            None
        };
        let mut selected = None;
        if let Some(candidate) = candidate {
            for (index, widget) in widgets.iter().enumerate() {
                if same(
                    session,
                    handle(widget.get("dict").ok_or("invalid PDF widget")?)?,
                    candidate,
                )? {
                    selected = Some(index);
                    break;
                }
            }
        }
        let Some(index) = selected.or_else(|| (widgets.len() == 1).then_some(0)) else {
            continue;
        };
        let widget = &widgets[index];
        let dict = handle(widget.get("dict").ok_or("invalid PDF widget")?)?;
        let reference = handle(widget.get("ref").ok_or("invalid PDF widget")?)?;
        if boolean(field(edit, "remove")) == Some(true) {
            if widgets.len() <= 1 {
                session.cmd(json!({"op":"fieldRemove", "field":field_handle}))?;
            } else {
                session
                    .cmd(json!({"op":"fieldRemoveWidget", "field":field_handle, "index":index}))?;
                detach_annotation(session, page_count, reference)?;
            }
            continue;
        }
        if let Some(area) =
            field(edit, "rect").filter(|v| !matches!(v, IpcValue::Null | IpcValue::Undefined))
        {
            session.set(dict, "Rect", json!({"array":normalized(rect(Some(area))?)}))?;
            if kind != "signature" {
                session.cmd(json!({"op":"fieldDirty", "field":field_handle}))?;
            }
        }
        if let Some(required) = boolean(field(edit, "required")) {
            session.cmd(json!({"op":"fieldRequired", "field":field_handle, "value":required}))?;
        }
    }
    Ok(())
}
fn apply_fields(
    session: &mut Session,
    fields: &[IpcValue],
    page_count: usize,
) -> Result<(), String> {
    for entry in fields {
        let Some(page) = page_idx(field(entry, "pageIndex"), page_count) else {
            continue;
        };
        let name = text(field(entry, "name")).unwrap_or("");
        let kind = text(field(entry, "kind")).unwrap_or("");
        let existing = if name.is_empty() {
            Value::Null
        } else {
            session.exchange(json!({"op":"fieldFind", "name":name}))?
        };
        if name.is_empty()
            || !(existing.is_null()
                || (kind == "radio"
                    && existing.get("kind").and_then(Value::as_str) == Some("radio")))
        {
            return Err(format!("A form field named \"{name}\" already exists"));
        }
        if existing.is_null() {
            let names = session.exchange(json!({"op":"fieldNames"}))?;
            let names = names.as_array().ok_or("invalid PDF field names")?;
            let prefix = format!("{name}.");
            if names
                .iter()
                .any(|value| value.as_str().is_some_and(|s| s.starts_with(&prefix)))
            {
                return Err(format!(
                    "A form field group named \"{name}\" already exists"
                ));
            }
        }
        let area = rect(field(entry, "rect"))?;
        let required = boolean(field(entry, "required")) == Some(true);
        if kind == "signature" {
            add_signature(session, page, name, required, area)?;
            continue;
        }
        let kind = match kind {
            "checkbox" | "radio" | "choice" => kind,
            _ => "text",
        };
        let rotation = session.rotation(page)?;
        let area = widget_box(area, rotation);
        let field_handle = if existing.is_null() {
            get_handle(
                session,
                json!({"op":"fieldCreate", "name":name, "kind":kind}),
            )?
        } else {
            handle(existing.get("handle").ok_or("invalid PDF field response")?)?
        };
        if required {
            session.cmd(json!({"op":"fieldRequired", "field":field_handle, "value":true}))?;
        }
        let mut option = None;
        if kind == "radio" {
            let options = session.exchange(json!({"op":"fieldOptions", "field":field_handle}))?;
            let count = options.as_array().ok_or("invalid PDF radio options")?.len();
            option = Some(
                text(field(entry, "exportValue"))
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("option_{}", count + 1)),
            );
        } else if kind == "choice" {
            let mut options = Vec::new();
            for value in list(field(entry, "options")) {
                let value = jscompat::trim(text(Some(value)).ok_or("invalid PDF choice option")?);
                if !value.is_empty() {
                    options.push(value.to_owned());
                }
            }
            session
                .cmd(json!({"op":"fieldAddOptions", "field":field_handle, "options":options}))?;
            if let Some(value) = text(field(entry, "value"))
                .filter(|value| !value.is_empty() && options.iter().any(|o| o == *value))
            {
                session.cmd(json!({"op":"fieldSelect", "field":field_handle, "value":value}))?;
            }
        } else if kind == "text" {
            if boolean(field(entry, "multiLine")) == Some(true) {
                session.cmd(json!({"op":"fieldMultiline", "field":field_handle}))?;
            }
            if let Some(value) = number(field(entry, "maxLen")).filter(|n| *n > 0.) {
                session.cmd(
                    json!({"op":"fieldMaxLength", "field":field_handle, "value":value.floor()}),
                )?;
            }
            let alignment = text(field(entry, "textAlignment")).unwrap_or("left");
            session.cmd(json!({"op":"fieldAlignment", "field":field_handle, "value":alignment}))?;
        }
        session.cmd(json!({
            "op":"fieldAddToPage", "field":field_handle, "page":page,
            "box":{"x":area.x,"y":area.y,"width":area.width,"height":area.height,"rotation":rotation},
            "option":option
        }))?;
        if kind == "checkbox" && boolean(field(entry, "checked")) == Some(true) {
            session.cmd(json!({"op":"fieldCheck", "field":field_handle, "checked":true}))?;
        } else if kind == "radio" && boolean(field(entry, "checked")) == Some(true) {
            session.cmd(json!({"op":"fieldSelect", "field":field_handle, "value":option}))?;
        } else if kind == "text" {
            if let Some(value) = text(field(entry, "value")).filter(|value| !value.is_empty()) {
                session.cmd(json!({"op":"fieldText", "field":field_handle, "value":value}))?;
            }
            if let Some(value) = number(field(entry, "fontSize")).filter(|n| *n > 0.) {
                session.cmd(json!({"op":"fieldFontSize", "field":field_handle, "value":value}))?;
            }
            if let Some(format) =
                text(field(entry, "dateFormat")).filter(|format| !format.is_empty())
            {
                let field = session.exchange(json!({"op":"fieldFind", "name":name}))?;
                let reference = handle(field.get("ref").ok_or("invalid PDF field reference")?)?;
                let dict = get_handle(session, json!({"op":"resolve", "target":reference}))?;
                install_date_actions(session, dict, format)?;
                let widgets = field
                    .get("widgets")
                    .and_then(Value::as_array)
                    .ok_or("invalid PDF field widgets")?;
                if let Some(widget) = widgets.last() {
                    install_date_actions(
                        session,
                        handle(widget.get("dict").ok_or("invalid PDF widget")?)?,
                        format,
                    )?;
                }
            }
        }
    }
    Ok(())
}
/// Run edits before new fields, matching the original save ordering.
pub(super) fn apply(
    session: &mut Session,
    request: &IpcValue,
    page_count: usize,
) -> Result<(), String> {
    apply_widget_edits(session, list(field(request, "formWidgetEdits")), page_count)?;
    apply_fields(session, list(field(request, "formFields")), page_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn widget_ids_and_normalized_rectangles_follow_pdf_input() {
        assert_eq!(widget_ref("12R"), Some((12, 0)));
        assert_eq!(widget_ref("12R3"), Some((12, 3)));
        assert_eq!(widget_ref("12R3x"), None);
        assert_eq!(normalized([12.345, 8., 2., 3.]), [2., 3., 12.35, 8.]);
    }
}
