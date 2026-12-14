use super::*;
use epub_engine::pdf_structure::{LANGUAGE_SAMPLE_CHARS, guess_language_from_text};

pub(super) fn guess(text: &str) -> Option<&'static str> {
    guess_language_from_text(
        &text
            .encode_utf16()
            .take(LANGUAGE_SAMPLE_CHARS)
            .collect::<Vec<_>>(),
    )
}

pub(super) fn sample(tree: &V, originals: bool) -> String {
    let mut length = 0;
    let mut parts = Vec::new();
    let mut add = |owner: &V, runs: &V| {
        if owner["excluded"] != true && (!originals || owner.get("translationOf").is_none()) {
            let text = runs_text(items(runs));
            length += 1 + text.encode_utf16().count();
            parts.push(text);
        }
        length < LANGUAGE_SAMPLE_CHARS
    };
    for b in items(&tree["blocks"]) {
        match s(b, "kind") {
            "heading" | "paragraph" | "listItem" => {
                if !add(b, &b["runs"]) {
                    return parts.join("\n");
                }
            }
            "table" => {
                if let Some(cap) = b.get("caption")
                    && !add(b, &cap["runs"])
                {
                    return parts.join("\n");
                }
                for c in items(&b["table"]["cells"]) {
                    for p in items(&c["paragraphs"]) {
                        if !add(b, p) {
                            return parts.join("\n");
                        }
                    }
                }
            }
            "image" => {
                if let Some(cap) = b.get("caption")
                    && !add(cap, &cap["runs"])
                {
                    return parts.join("\n");
                }
            }
            _ => {}
        }
    }
    for note in items(&tree["footnotes"]) {
        for p in items(&note["blocks"]) {
            if !add(p, &p["runs"]) {
                break;
            }
        }
    }
    parts.join("\n")
}

pub(super) fn languages(args: &V) -> Vec<&str> {
    let tree = &args["tree"];
    if let Some(lang) = args["language"].as_str() {
        return vec![lang];
    }
    let target = tree["targetLanguage"].as_str();
    let bilingual = tree["variant"] == "bilingual";
    if tree["variant"] == "translated"
        && let Some(t) = target
    {
        return vec![t];
    }
    let source = guess(&sample(tree, bilingual))
        .unwrap_or_else(|| args["uiLanguage"].as_str().unwrap_or("en"));
    if bilingual
        && let Some(t) = target
        && t != source
    {
        return vec![source, t];
    }
    vec![source]
}
