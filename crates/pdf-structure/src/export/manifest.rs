use super::*;

fn safe(name: &str, reserved: &[V]) -> bool {
    !matches!(name, "" | "." | "..")
        && name.encode_utf16().count() <= 180
        && !name.contains(['/', '\\', '\0'])
        && !reserved.iter().any(|n| n == name)
}

fn names(list: &[V]) -> Vec<&str> {
    let mut sorted: Vec<_> = list.iter().filter_map(V::as_str).collect();
    sorted.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    sorted.dedup();
    sorted
}

fn references(raw: Option<&V>, what: &str, reserved: &[V]) -> Result<V, String> {
    let mut result = serde_json::Map::new();
    if let Some(value) = raw {
        for (key, entry) in value
            .as_object()
            .ok_or_else(|| format!("asset manifest has bad {what} references"))?
        {
            if !safe(key, reserved)
                || !entry.is_array()
                || items(entry)
                    .iter()
                    .any(|n| !n.as_str().is_some_and(|name| safe(name, reserved)))
            {
                return Err(format!("asset manifest has unsafe {what} references"));
            }
            result.insert(key.clone(), json!(names(items(entry))));
        }
    }
    Ok(V::Object(result))
}

pub(super) fn process(args: &V) -> Result<V, String> {
    let reserved = items(&args["reserved"]);
    if reserved.len() > 32 {
        return Err(TOO_LARGE.into());
    }
    let doc = args["documentName"].as_str();
    if doc.is_some_and(|name| !safe(name, reserved)) {
        return Err("unsafe document name for asset manifest".into());
    }
    let text = s(args, "text");
    let raw: V = if trim(text).is_empty() {
        json!({"version":1,"files":[]})
    } else {
        // The manifest is itself encoded inside the request string.
        crate::check_json(text)?;
        serde_json::from_str(text).map_err(|_| "asset manifest is invalid JSON")?
    };
    if !raw.is_object() && !raw.is_array() {
        return Err("asset manifest is not an object".into());
    }
    if raw["version"].as_f64() != Some(1.) || !raw["files"].is_array() {
        return Err("asset manifest has an unsupported format".into());
    }
    let mut files = Vec::new();
    let mut known = HashMap::new();
    let mut documents = json!({});
    let mut pending = json!({});
    for (existing, list) in [
        (true, items(&raw["files"])),
        (false, items(&args["records"])),
    ] {
        if !existing {
            documents = references(raw.get("documents"), "document", reserved)?;
            pending = references(raw.get("pending"), "pending", reserved)?;
        }
        let mut added = Vec::new();
        for item in list {
            if !item.is_object() && !item.is_array() {
                return Err("asset manifest has a bad file entry".into());
            }
            let name = s(item, "name");
            if !safe(name, reserved) || hash(item).is_err() || existing && known.contains_key(name)
            {
                return Err("asset manifest has an unsafe file entry".into());
            }
            let digest = s(item, "sha256");
            if let Some(prev) = known.insert(name, digest) {
                if prev != digest {
                    return Err(
                        "asset manifest already owns a different file with this name".into(),
                    );
                }
            } else {
                files.push(json!({"name":name,"sha256":digest}));
            }
            if !existing {
                added.push(json!(name))
            }
        }
        if !existing
            && let Some(key) = doc
            && let Some(map) = documents.as_object_mut()
        {
            if added.is_empty() {
                map.shift_remove(key);
            } else {
                map.insert(key.to_string(), json!(names(&added)));
            }
        }
    }
    Ok(json!({"version":1,"files":files,"documents":documents,"pending":pending}))
}
