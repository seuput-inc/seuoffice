//! Result record codecs. Only validated fields are returned to the file host.
use icu_normalizer::ComposingNormalizerBorrowed;
use jscompat::is_js_space;
use serde_json::{Map, Value as V, json};
use std::collections::{HashMap, HashSet};

fn normalize(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(text)
        .split(is_js_space)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn segment(v: &V) -> bool {
    v.as_str().is_some_and(|s| {
        (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}
fn page(v: &V) -> bool {
    v.as_f64().is_some_and(|n| n >= 1. && n.fract() == 0.)
}
fn all(v: &V, check: impl Fn(&V) -> bool) -> bool {
    v.as_array().is_some_and(|a| a.iter().all(check))
}
fn strings(v: &V, keys: &[&str]) -> bool {
    keys.iter().all(|k| v[*k].is_string())
}
fn fields(v: &V, keys: &[&str]) -> V {
    V::Object(
        keys.iter()
            .filter_map(|k| v.get(*k).map(|x| ((*k).to_owned(), x.clone())))
            .collect(),
    )
}
fn same_key(v: &V, key: &V) -> bool {
    v.is_object()
        && ["pageFingerprint", "textHash", "occurrence"]
            .iter()
            .all(|k| v[*k] == key[*k])
}
fn valid_ends(v: &V, length: Option<&V>) -> bool {
    let Some(a) = v.as_array().filter(|a| a.len() >= 2) else {
        return false;
    };
    let mut prev = 0;
    for end in a {
        let Some(n) = end
            .as_u64()
            .filter(|&n| n > prev && n <= 9_007_199_254_740_991)
        else {
            return false;
        };
        prev = n;
    }
    length.is_none_or(|l| l.as_u64() == Some(prev))
}
fn pair(raw: &V, length: &V) -> bool {
    let src = &raw["sourceSentenceEnds"];
    let dst = &raw["sentenceEnds"];
    valid_ends(src, None)
        && valid_ends(dst, Some(length))
        && src.as_array().map(Vec::len) == dst.as_array().map(Vec::len)
}

fn passage(v: &V) -> Option<V> {
    if !segment(&v["id"])
        || !matches!(v["kind"].as_str()?, "translate" | "explain")
        || !page(&v["page"])
        || !segment(&v["pageFingerprint"])
        || !all(&v["quads"], |q| all(q, V::is_number))
        || !strings(v, &["excerpt", "passageHash", "text", "provider", "model"])
        || !v["createdAt"].is_number()
        || !v["savedAt"].is_number()
        || ((v["kind"] == "translate" || v.get("lang").is_some()) && !segment(&v["lang"]))
        || v.get("savedAsNote").is_some_and(|n| n != true)
    {
        return None;
    }
    Some(fields(
        v,
        &[
            "id",
            "kind",
            "page",
            "pageFingerprint",
            "quads",
            "excerpt",
            "passageHash",
            "text",
            "provider",
            "model",
            "createdAt",
            "savedAt",
            "lang",
            "savedAsNote",
        ],
    ))
}

fn highlight_run(v: &V) -> Option<V> {
    if !segment(&v["runId"])
        || !matches!(
            v["presetId"].as_str()?,
            "research" | "contract" | "textbook" | "custom"
        )
        || !all(&v["pages"], page)
        || !strings(v, &["provider", "model"])
        || !v["createdAt"].is_number()
    {
        return None;
    }
    let labels = v["labels"]
        .as_array()
        .filter(|l| (1..=5).contains(&l.len()))?;
    let mut names = HashSet::new();
    let mut clean = Vec::new();
    for l in labels {
        let name = normalize(l["name"].as_str()?);
        if name.is_empty()
            || !names.insert(name)
            || l["id"].as_str()?.is_empty()
            || l["color"].as_array()?.len() != 3
            || !all(&l["color"], |c| {
                c.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n))
            })
        {
            return None;
        }
        clean.push(fields(l, &["id", "name", "color"]));
    }
    Some(
        json!({"runId":v["runId"],"presetId":v["presetId"],"labels":clean,"pages":v["pages"],"provider":v["provider"],"model":v["model"],"createdAt":v["createdAt"]}),
    )
}

fn highlight_block(v: &V, key: &V, states: &V) -> Option<V> {
    if !same_key(&v["key"], key)
        || !v["savedAt"].is_number()
        || !matches!(v["status"].as_str()?, "done" | "failed")
    {
        return None;
    }
    let mut suggestions = Vec::new();
    for x in v["suggestions"].as_array()? {
        let state = states.get(x["id"].as_str()?).unwrap_or(&x["state"]);
        if !strings(x, &["id", "labelId", "quote"])
            || !matches!(state.as_str()?, "pending" | "accepted" | "dismissed")
        {
            return None;
        }
        suggestions
            .push(json!({"id":x["id"],"labelId":x["labelId"],"quote":x["quote"],"state":state}));
    }
    Some(json!({"key":key,"status":v["status"],"suggestions":suggestions,"savedAt":v["savedAt"]}))
}

fn insights(v: &V) -> Option<V> {
    if !segment(&v["lang"])
        || !strings(v, &["summary", "provider", "model"])
        || !v["createdAt"].is_number()
        || v["summary3"].as_array()?.len() != 3
        || !all(&v["summary3"], V::is_string)
        || !all(&v["pageFingerprints"], segment)
    {
        return None;
    }
    let mut terms = Vec::new();
    for t in v["terms"].as_array()? {
        if !strings(t, &["term", "meaning"]) || !page(&t["page"]) {
            return None;
        }
        terms.push(fields(t, &["term", "meaning", "page"]));
    }
    Some(
        json!({"lang":v["lang"],"summary3":v["summary3"],"summary":v["summary"],"terms":terms,"provider":v["provider"],"model":v["model"],"createdAt":v["createdAt"],"pageFingerprints":v["pageFingerprints"]}),
    )
}

fn links(v: &V) -> V {
    let mut out = Map::new();
    if v["version"] == 1
        && let Some(entries) = v["links"].as_object()
    {
        for (key, link) in entries {
            if link["notePath"].as_str().is_some_and(|p| !p.is_empty())
                && segment(&link["docHash"])
                && link["updatedAt"].is_number()
            {
                out.insert(
                    key.clone(),
                    fields(link, &["notePath", "docHash", "updatedAt"]),
                );
            }
        }
    }
    V::Object(out)
}

fn candidates(a: &V) -> V {
    let mut out = Vec::new();
    if let Some(entries) = a["links"].as_object() {
        for (k, v) in entries {
            let direct = a["pdfKey"] == *k;
            if direct || (segment(&a["docHash"]) && a["docHash"] == v["docHash"]) {
                let mut item = fields(v, &["notePath", "docHash", "updatedAt"]);
                item["pdfKey"] = k.clone().into();
                item["matchedBy"] = if direct { "path" } else { "docHash" }.into();
                out.push(item);
            }
        }
        out.sort_by(|x, y| {
            (y["matchedBy"] == "path")
                .cmp(&(x["matchedBy"] == "path"))
                .then_with(|| {
                    y["updatedAt"]
                        .as_f64()
                        .partial_cmp(&x["updatedAt"].as_f64())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
    }
    V::Array(out)
}

fn block(v: &V, key: &V, writing: bool) -> Option<V> {
    if !writing
        && (v["format"] != 1
            || !same_key(&v["key"], key)
            || !v["savedAt"].is_number()
            || !matches!(v["status"].as_str()?, "translated" | "failed")
            || (v["status"] == "translated" && !v["text"].is_string())
            || ["text", "reason"]
                .iter()
                .any(|k| v.get(*k).is_some_and(|x| !x.is_string()))
            || v.get("runs").is_some_and(|x| !x.is_array()))
    {
        return None;
    }
    let edited = v["edited"] == true && v["status"] == "translated";
    let mut out = Map::new();
    if writing {
        out.insert("format".into(), 1.into());
    }
    out.insert(
        "key".into(),
        fields(key, &["pageFingerprint", "textHash", "occurrence"]),
    );
    for k in ["status", "savedAt", "text", "runs", "reason"] {
        if let Some(x) = v.get(k)
            && !(edited && k == "runs")
        {
            out.insert(k.into(), x.clone());
        }
    }
    if edited {
        out.insert("edited".into(), true.into());
    } else if v["status"] == "translated"
        && let Some(text) = v["text"].as_str()
        && pair(v, &V::from(text.encode_utf16().count()))
    {
        for k in ["sourceSentenceEnds", "sentenceEnds"] {
            out.insert(k.into(), v[k].clone());
        }
    }
    Some(V::Object(out))
}

fn job_field(kind: &V) -> Option<&'static str> {
    match kind.as_str()? {
        "translate" | "translate-page" | "summary" => Some("lang"),
        "highlight" => Some("runId"),
        _ => None,
    }
}

fn job(v: &V, a: &V, writing: bool) -> Option<V> {
    let field = job_field(&a["kind"]);
    let mut out = Map::new();
    if writing {
        out.insert("format".into(), 1.into());
    } else if v["format"] != 1
        || v["kind"] != a["kind"]
        || !matches!(v["state"].as_str()?, "running" | "stopped" | "complete")
        || !v["updatedAt"].is_number()
        || !all(&v["outputs"], V::is_string)
        || v.get("last_error").is_some_and(|e| !e.is_string())
        || v.get("resetsAt").is_some_and(|e| !e.is_number())
        || v.get("progress")
            .is_some_and(|p| !p["done"].is_number() || !p["total"].is_number())
        || (if a["mode"] == "easy" {
            v["mode"] != "easy"
        } else {
            v.get("mode").is_some()
        })
    {
        return None;
    }
    out.insert("kind".into(), a["kind"].clone());
    out.insert("state".into(), v["state"].clone());
    out.insert(
        "outputs".into(),
        v.get("outputs").cloned().unwrap_or_else(|| json!([])),
    );
    out.insert(
        "updatedAt".into(),
        if writing { &a["now"] } else { &v["updatedAt"] }.clone(),
    );
    for k in ["lang", "runId"] {
        let key = if field == Some(k) { a.get("key") } else { None };
        if !writing && key != v.get(k) {
            return None;
        }
        if let Some(kv) = key {
            out.insert(k.into(), kv.clone());
        }
    }
    if a["mode"] == "easy" {
        out.insert("mode".into(), "easy".into());
    }
    for k in ["last_error", "resetsAt"] {
        if let Some(x) = v.get(k) {
            out.insert(k.into(), x.clone());
        }
    }
    if let Some(p) = v.get("progress") {
        out.insert("progress".into(), fields(p, &["done", "total"]));
    }
    Some(V::Object(out))
}

fn read_record(op: &str, a: &V) -> Option<V> {
    let v = &a["raw"];
    match op {
        "ai" if v["format"] == 1
            && v["pageFingerprint"] == a["pageFp"]
            && v["payload"]["version"].is_number()
            && v["savedAt"].is_number()
            && ["provider", "model"]
                .iter()
                .all(|k| v.get(*k).is_none_or(V::is_string)) =>
        {
            Some(fields(
                v,
                &["pageFingerprint", "payload", "savedAt", "provider", "model"],
            ))
        }
        "meta"
            if v["format"] == 1
                && v["lang"] == a["lang"]
                && strings(v, &["provider", "model"])
                && v["savedAt"].is_number() =>
        {
            Some(fields(v, &["provider", "model", "savedAt"]))
        }
        "block" => block(v, &a["key"], false),
        "job" => job(v, a, false),
        "passage" => passage(v),
        "run" => highlight_run(v),
        "highlight" => highlight_block(v, &a["key"], &a["states"]),
        "insights" => insights(v),
        _ => None,
    }
}

pub fn dispatch(op: &str, a: &V) -> Result<V, String> {
    Ok(match op {
        "migration" => migration(a)?,
        "segment" => segment(a).into(),
        "normalize" => normalize(&crate::tree::runs_text(a)).into(),
        "keys" => {
            let mut seen = HashMap::new();
            let mut out = Vec::new();
            for u in a.as_array().ok_or("missing units")? {
                let fp = u["pageFingerprint"].as_str().unwrap_or_default();
                let text = normalize(&crate::tree::runs_text(&u["runs"]));
                let hash = crate::hash(text.as_bytes())?;
                let occurrence = seen.entry((fp, hash.clone())).or_insert(0u32);
                out.push(json!({"pageFingerprint":fp,"textHash":hash,"occurrence":*occurrence}));
                *occurrence += 1;
            }
            V::Array(out)
        }
        "ends" => valid_ends(&a["ends"], a.get("length")).into(),
        "pair" if pair(a, &a["translatedLength"]) => {
            fields(a, &["sourceSentenceEnds", "sentenceEnds"])
        }
        "pair" => V::Null,
        "links" => links(a),
        "candidates" => candidates(a),
        "jobField" => json!(job_field(a)),
        "writeBlock" => block(a, &a["key"], true).ok_or("invalid translation block")?,
        "writeJob" => job(&a["raw"], a, true).ok_or("invalid job")?,
        "resolve" => {
            let mut status = a["stored"].clone();
            if status["state"] == "running"
                && a["now"].as_f64().unwrap_or_default()
                    - status["updatedAt"].as_f64().unwrap_or_default()
                    > a["window"].as_f64().unwrap_or_default()
            {
                status["state"] = "stopped".into();
                if status.get("last_error").is_none() {
                    status["last_error"] = "interrupted".into();
                }
            }
            status
        }
        "ai" | "meta" | "block" | "job" | "passage" | "run" | "highlight" | "insights" => {
            read_record(op, a).unwrap_or_default()
        }
        _ => return Err("unknown store operation".into()),
    })
}

// The host reads file timestamps and applies the plan in directory order.
// Migration compares only keys and timestamps, never duplicated page data.
fn migration(a: &V) -> Result<V, String> {
    let pages: HashSet<_> = a["pageFingerprints"]
        .as_array()
        .ok_or("missing migration pages")?
        .iter()
        .filter(|v| segment(v))
        .filter_map(V::as_str)
        .collect();
    let block_key = |v: &V| -> Option<(String, String, u64)> {
        Some((
            v["pageFingerprint"].as_str()?.to_owned(),
            v["textHash"].as_str()?.to_owned(),
            v["occurrence"].as_u64()?,
        ))
    };
    let keep = a["keepBlockKeys"]
        .as_array()
        .map(|keys| keys.iter().filter_map(block_key).collect::<HashSet<_>>());
    let mut plan = Vec::new();
    for (i, record) in a["records"]
        .as_array()
        .ok_or("missing migration records")?
        .iter()
        .enumerate()
    {
        if let Some(old) = record["current"].as_f64()
            && old >= record["savedAt"].as_f64().ok_or("missing save time")?
        {
            continue;
        }
        let survives = match record["kind"].as_str() {
            Some("translation" | "highlight") => {
                let k = &record["key"];
                k["pageFingerprint"]
                    .as_str()
                    .is_some_and(|fp| pages.contains(fp))
                    && (record["kind"] == "highlight"
                        || keep
                            .as_ref()
                            .is_none_or(|keys| block_key(k).is_some_and(|key| keys.contains(&key))))
            }
            Some("passage" | "ai") => record["pageFingerprint"]
                .as_str()
                .is_some_and(|fp| pages.contains(fp)),
            Some("insights") => all(&record["pageFingerprints"], |p| {
                p.as_str().is_some_and(|fp| pages.contains(fp))
            }),
            Some("meta" | "run") => true,
            _ => false,
        };
        if survives {
            plan.push(i);
        }
    }
    Ok(json!(plan))
}
