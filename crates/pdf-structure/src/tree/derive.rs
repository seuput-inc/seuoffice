use super::*;

fn key(id: &str, row: &V, col: &V, index: usize) -> String {
    format!("{id}#{row}.{col}.{index}")
}
fn textual(block: &V) -> bool {
    matches!(s(&block["kind"]), "heading" | "paragraph" | "listItem")
}

// Enumerate units without materializing copies of their paragraphs. Hosts can
// request the full list, while derivation only needs to validate its keys.
fn visit(tree: &V, mut emit: impl FnMut(&str, &V, &V) -> Result<(), String>) -> Result<(), String> {
    let mut remaining = 64usize << 20;
    let mut count = 0;
    let mut add = |key: &str, runs: &V, b: &V| -> Result<(), String> {
        count += 1;
        let fields = key.len() + s(&b["id"]).len() + s(&b["pageFingerprint"]).len();
        if key.len() > 4096
            || count > 250_000
            || fields > remaining
            || b.get("page").is_some_and(|v| !v.is_number())
            || b.get("pageFingerprint").is_some_and(|v| !v.is_string())
            || b.get("id").is_some_and(|v| !v.is_string())
        {
            return Err("PDF translation unit limit or invalid metadata".into());
        }
        remaining -= fields;
        emit(key, runs, b)
    };
    for b in arr(&tree["blocks"]) {
        let id = s(&b["id"]);
        if textual(b) {
            add(id, &b["runs"], b)?;
        }
        if matches!(s(&b["kind"]), "image" | "table")
            && let Some(c) = b.get("caption")
        {
            add(s(&c["id"]), &c["runs"], c)?;
        }
        if b["kind"] == "table" {
            for c in arr(&b["table"]["cells"]) {
                if !c["row"].is_number() || !c["col"].is_number() {
                    return Err("invalid PDF table coordinate".into());
                }
                for (i, runs) in arr(&c["paragraphs"]).iter().enumerate() {
                    add(&key(id, &c["row"], &c["col"], i), runs, b)?;
                }
            }
        }
    }
    for f in arr(&tree["footnotes"]) {
        for p in arr(&f["blocks"]) {
            add(s(&p["id"]), &p["runs"], p)?;
        }
    }
    Ok(())
}

pub(super) fn units(tree: &V) -> Result<V, String> {
    let mut out = Vec::new();
    visit(tree, |key, runs, b| {
        out.push(json!({
            "key": key, "runs": runs, "blockId": b["id"],
            "page": b["page"], "pageFingerprint": b["pageFingerprint"]
        }));
        Ok(())
    })?;
    Ok(V::Array(out))
}

struct Translation<'a> {
    lang: &'a str,
    bilingual: bool,
    translations: &'a V,
}
impl Translation<'_> {
    fn mark(&self, b: &mut V) {
        let id = s(&b["id"]).to_owned();
        put(b, "id", format!("{id}@{}", self.lang));
        put(b, "translationOf", id);
        put(b, "lang", self.lang);
    }
    fn text(&self, b: &V) -> Option<V> {
        let runs = self.translations.get(s(&b["id"]))?;
        let mut out = b.clone();
        self.mark(&mut out);
        put(&mut out, "runs", runs.clone());
        Some(out)
    }
    fn block(&self, b: &V) -> Option<V> {
        if textual(b) {
            return self.text(b);
        }
        if !matches!(s(&b["kind"]), "image" | "table") {
            return None;
        }
        let mut out = b.clone();
        let cap = b.get("caption").and_then(|c| self.text(c));
        let mut changed = cap.is_some();
        if b["kind"] == "table"
            && let Some(cells) = out.pointer_mut("/table/cells").and_then(V::as_array_mut)
        {
            for c in cells {
                let (row, col) = (c["row"].clone(), c["col"].clone());
                if let Some(paras) = c.get_mut("paragraphs").and_then(V::as_array_mut) {
                    for (i, runs) in paras.iter_mut().enumerate() {
                        if let Some(t) = self.translations.get(key(s(&b["id"]), &row, &col, i)) {
                            *runs = t.clone();
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            return None;
        }
        if self.bilingual && b["kind"] == "image" {
            put(&mut out, "captionTranslation", cap);
        } else {
            self.mark(&mut out);
            if let Some(c) = cap {
                put(&mut out, "caption", c);
            } else if let Some(obj) = out.as_object_mut() {
                obj.remove("caption");
            }
        }
        Some(out)
    }
    fn blocks(&self, blocks: &V) -> V {
        let mut out = Vec::new();
        for b in arr(blocks) {
            let tr = self.block(b);
            if tr.is_none() || (self.bilingual && b["kind"] != "image") {
                out.push(b.clone());
            }
            out.extend(tr);
        }
        V::Array(out)
    }
}

pub(super) fn translate(args: &V) -> Result<V, String> {
    let ctx = Translation {
        lang: s(&args["lang"]),
        bilingual: args["bilingual"] == true,
        translations: &args["translations"],
    };
    let tree = &args["tree"];
    if ctx.lang.len() > 256 {
        return Err("PDF language tag limit".into());
    }
    // Repeated keys could expand a single large translated paragraph many times.
    let mut budget = 64usize << 20;
    let mut sizes = HashMap::<String, usize>::new();
    visit(tree, |key, _, _| {
        if let Some(runs) = ctx.translations.get(key) {
            let size = if let Some(size) = sizes.get(key) {
                *size
            } else {
                let bytes = serde_json::to_vec(runs).map_err(|e| e.to_string())?.len();
                sizes.insert(key.to_owned(), bytes);
                bytes
            };
            budget = budget
                .checked_sub(size + 2 * ctx.lang.len())
                .ok_or("PDF translation output limit")?;
        }
        Ok(())
    })?;
    let mut out = tree.clone();
    put(
        &mut out,
        "variant",
        if ctx.bilingual {
            "bilingual"
        } else {
            "translated"
        },
    );
    put(&mut out, "targetLanguage", ctx.lang);
    put(&mut out, "blocks", ctx.blocks(&tree["blocks"]));
    if let Some(notes) = out.get_mut("footnotes").and_then(V::as_array_mut) {
        for f in notes {
            let blocks = ctx.blocks(&f["blocks"]);
            put(f, "blocks", blocks);
        }
    }
    Ok(out)
}
