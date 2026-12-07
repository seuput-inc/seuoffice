//! Embedded-file name-tree policy, independent of PDF object encoding.
use super::{field, list, text as string};
use shell_contract::IpcValue;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Slot {
    Existing(usize),
    Added(IpcValue),
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    pub name: String,
    pub slot: Slot,
}
/// Existing entries carry codec-provided slot indices, preserving their original
/// name and filespec PDF objects. Reject a hierarchical /Kids tree, just as the
/// editor does, instead of silently discarding descendants.
pub(super) fn plan(
    existing: &[String],
    has_kids: bool,
    ops: &IpcValue,
) -> Result<Vec<Entry>, String> {
    if has_kids {
        return Err(
            "the embedded-files name tree uses /Kids; refusing to edit it by approximation".into(),
        );
    }
    let mut entries: Vec<Entry> = Vec::new();
    for (i, name) in existing.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        if let Some(old) = entries.iter_mut().find(|e| e.name == *name) {
            old.slot = Slot::Existing(i)
        } else {
            entries.push(Entry {
                name: name.clone(),
                slot: Slot::Existing(i),
            });
        }
    }
    for item in list(field(ops, "remove")) {
        let name = string(Some(item)).unwrap_or("");
        let Some(index) = entries.iter().position(|e| e.name == name) else {
            return Err(format!("attachment not found: {name}"));
        };
        entries.remove(index);
    }
    for add in list(field(ops, "add")) {
        let name = string(field(add, "name")).unwrap_or("");
        if entries.iter().any(|e| e.name == name) {
            return Err(format!("attachment name already used: {name}"));
        }
        entries.push(Entry {
            name: name.into(),
            slot: Slot::Added(add.clone()),
        });
    }
    // JavaScript's string comparison orders UTF-16 code units, not UTF-8 bytes.
    entries.sort_by(|a, b| a.name.encode_utf16().cmp(b.name.encode_utf16()));
    Ok(entries)
}

pub(super) fn apply(session: &mut super::session::Session, ops: &IpcValue) -> Result<(), String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    let catalog = session.catalog()?;
    let names = session.read_typed(catalog, "Names", "dict")?;
    let tree = match names {
        Some(names) => session.read_typed(names, "EmbeddedFiles", "dict")?,
        None => None,
    };
    let has_kids = match tree {
        Some(tree) => session.read(tree, "Kids", false)?.is_some(),
        None => false,
    };
    if has_kids {
        return Err(
            "the embedded-files name tree uses /Kids; refusing to edit it by approximation".into(),
        );
    }
    let (mut originals, mut labels) = (Vec::new(), Vec::new());
    if let Some(tree) = tree
        && let Some(array) = session.read_typed(tree, "Names", "array")?
    {
        let info = session.inspect(array)?;
        if info.get("type").and_then(Value::as_str) == Some("array") {
            let len = info.get("size").and_then(Value::as_u64).unwrap_or(0) as usize;
            for i in (0..len.saturating_sub(1)).step_by(2) {
                let key = session.array_read(array, i)?;
                let spec = session.array_read(array, i + 1)?;
                let Some(resolved) = session
                    .exchange(json!({"op":"resolve","target":spec}))?
                    .as_u64()
                else {
                    continue;
                };
                if session
                    .inspect(resolved)?
                    .get("type")
                    .and_then(Value::as_str)
                    != Some("dict")
                {
                    continue;
                }
                let text = session
                    .inspect(key)?
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if !text.is_empty() {
                    labels.push(text);
                    originals.push((key, spec));
                }
            }
        }
    }
    let entries = plan(&labels, has_kids, ops)?;
    let mut flat = Vec::new();
    for entry in entries {
        match entry.slot {
            Slot::Existing(index) => {
                let (name, spec) = originals[index];
                flat.extend([json!({"ref":name}), json!({"ref":spec})]);
            }
            Slot::Added(add) => {
                let data = string(field(&add, "bytesBase64")).ok_or("invalid attachment bytes")?;
                let len = STANDARD
                    .decode(data)
                    .map_err(|e| format!("invalid attachment bytes: {e}"))?
                    .len();
                let stream = session.make_stream(
                    data,
                    json!({"Type":{"name":"EmbeddedFile"},"Subtype":{"name":"application/octet-stream"},"Params":{"dict":{"Size":len}},"Length":len}),
                )?;
                let mut spec = json!({"Type":{"name":"Filespec"},"F":{"text":entry.name},"UF":{"text":entry.name},"EF":{"dict":{"F":{"ref":stream},"UF":{"ref":stream}}}});
                if let Some(desc) = string(field(&add, "description")).filter(|s| !s.is_empty()) {
                    spec["Desc"] = json!({"text":desc});
                }
                let spec = session.make_dict(spec)?;
                flat.extend([json!({"text":entry.name}), json!({"ref":spec})]);
            }
        }
    }
    if let Some(tree) = tree {
        session.set(tree, "Names", json!({"array":flat}))?;
        session.delete(tree, "Limits")?;
    } else {
        let created = session.make_dict(json!({"Names":{"array":flat}}))?;
        if let Some(names) = names {
            session.set(names, "EmbeddedFiles", json!({"ref":created}))?;
        } else {
            let names = session.make_dict(json!({"EmbeddedFiles":{"ref":created}}))?;
            session.set(catalog, "Names", json!({"ref":names}))?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remove_then_replace_and_reject_duplicates() {
        let add = IpcValue::Object(vec![("name".into(), IpcValue::String("a".into()))]);
        let ops = IpcValue::Object(vec![
            (
                "remove".into(),
                IpcValue::Array(vec![IpcValue::String("a".into())]),
            ),
            ("add".into(), IpcValue::Array(vec![add.clone()])),
        ]);
        let slots = plan(&["a".into()], false, &ops).unwrap();
        assert_eq!(slots[0].slot, Slot::Added(add));
        assert!(plan(&["a".into()], true, &ops).is_err());
    }
}
