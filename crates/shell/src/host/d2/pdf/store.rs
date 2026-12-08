//! Production PDF structure result store adapter.

use super::job_source::value_to_ipc;
use jscompat::{JsObject, JsonValue, json_value_from_serde, json_value_to_serde};
use main_core::packages::pdf_structure::files::SystemEnv;
use main_core::packages::pdf_structure::keys::TranslationBlockKey;
use main_core::packages::pdf_structure::reading::{
    HighlightBlockInput, HighlightBlockStatus, HighlightLabel, HighlightRun, HighlightSuggestion,
    HighlightSuggestionState, PassageCardInput, PassageKind,
};
use main_core::packages::pdf_structure::store::{
    AiReadMeta, JobProgress, JobRecordInput, JobState, MigrateInput, ResultStore,
    ResultStoreOptions, StoreError as CoreError, TranslationBlockInput, TranslationBlockStatus,
    TranslationMetaInput,
};
use main_core::packages::pdf_structure::{JobKind, TranslationMode};
use serde_json::Value;
use shell_contract::IpcValue;
use shell_ipc_d2::pdf::tools::{StoreError, StoreMethod};
use std::path::PathBuf;

type R<T> = Result<T, StoreError>;
fn bad(what: &str) -> StoreError {
    StoreError::Type(format!("argument is not {what}"))
}
fn fail(error: CoreError) -> StoreError {
    match error {
        CoreError::Type(message) => StoreError::Type(message),
        CoreError::Write(error) => StoreError::Write(error.message),
    }
}
fn text(value: Option<&Value>) -> R<&str> {
    value.and_then(Value::as_str).ok_or_else(|| bad("a string"))
}
fn number(value: Option<&Value>) -> R<f64> {
    value.and_then(Value::as_f64).ok_or_else(|| bad("a number"))
}
fn string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}
fn opt_str(v: &Value, k: &str) -> Option<String> {
    string(v.get(k))
}
fn req_str(v: &Value, k: &str) -> R<String> {
    text(v.get(k)).map(str::to_owned)
}
fn req_num(v: &Value, k: &str) -> R<f64> {
    number(v.get(k))
}
fn opt_bool(v: &Value, k: &str) -> Option<bool> {
    v.get(k).and_then(Value::as_bool)
}
fn opt_json(v: &Value, k: &str) -> Option<JsonValue> {
    v.get(k).map(json_value_from_serde)
}
macro_rules! parse_enum {
    ($v:expr, $k:expr, $what:expr => $($lit:literal => $val:expr),+ $(,)?) => {
        match text($v.get($k))? {
            $($lit => $val,)+
            _ => return Err(bad($what)),
        }
    };
}
fn array(value: Option<&Value>) -> R<&Vec<Value>> {
    value
        .and_then(Value::as_array)
        .ok_or_else(|| bad("an array"))
}
fn strings(value: Option<&Value>) -> R<Vec<String>> {
    array(value)?
        .iter()
        .map(|v| text(Some(v)).map(str::to_owned))
        .collect()
}
fn numbers(value: Option<&Value>) -> R<Vec<f64>> {
    array(value)?.iter().map(|v| number(Some(v))).collect()
}
fn mode(args: &[Value], i: usize) -> R<TranslationMode> {
    match args.get(i).filter(|v| !v.is_null()) {
        None => Ok(TranslationMode::Translate),
        Some(value) => TranslationMode::parse(text(Some(value))?).ok_or_else(|| bad("a mode")),
    }
}
fn kind(value: Option<&Value>) -> R<JobKind> {
    JobKind::parse(text(value)?).ok_or_else(|| bad("a job kind"))
}
fn key(value: Option<&Value>) -> R<TranslationBlockKey> {
    let v = value.ok_or_else(|| bad("a block key"))?;
    Ok(TranslationBlockKey {
        page_fingerprint: req_str(v, "pageFingerprint")?,
        text_hash: req_str(v, "textHash")?,
        occurrence: req_num(v, "occurrence")?,
    })
}
fn block(v: &Value) -> R<TranslationBlockInput> {
    let status = parse_enum!(v, "status", "a block status" => "translated" => TranslationBlockStatus::Translated, "failed" => TranslationBlockStatus::Failed);
    Ok(TranslationBlockInput {
        key: key(v.get("key"))?,
        status,
        text: opt_str(v, "text"),
        runs: opt_json(v, "runs"),
        reason: opt_str(v, "reason"),
        edited: opt_bool(v, "edited"),
        source_sentence_ends: opt_json(v, "sourceSentenceEnds"),
        sentence_ends: opt_json(v, "sentenceEnds"),
    })
}
fn job(v: &Value) -> R<JobRecordInput> {
    let state = parse_enum!(v, "state", "a job state" => "idle" => JobState::Idle, "running" => JobState::Running, "stopped" => JobState::Stopped, "complete" => JobState::Complete);
    let mode = v
        .get("mode")
        .map(|m| TranslationMode::parse(text(Some(m))?).ok_or_else(|| bad("a mode")))
        .transpose()?;
    let progress = v
        .get("progress")
        .map(|p| -> R<JobProgress> {
            Ok(JobProgress {
                done: req_num(p, "done")?,
                total: req_num(p, "total")?,
            })
        })
        .transpose()?;
    Ok(JobRecordInput {
        kind: kind(v.get("kind"))?,
        lang: opt_str(v, "lang"),
        run_id: opt_str(v, "runId"),
        mode,
        state,
        last_error: opt_str(v, "last_error"),
        resets_at: v.get("resetsAt").and_then(Value::as_f64),
        outputs: v.get("outputs").map(|o| strings(Some(o))).transpose()?,
        progress,
    })
}
fn passage(v: &Value) -> R<PassageCardInput> {
    let kind = parse_enum!(v, "kind", "a passage kind" => "explain" => PassageKind::Explain, "translate" => PassageKind::Translate);
    let quads = array(v.get("quads"))?
        .iter()
        .map(|q| numbers(Some(q)))
        .collect::<R<Vec<_>>>()?;
    Ok(PassageCardInput {
        id: req_str(v, "id")?,
        kind,
        page: req_num(v, "page")?,
        page_fingerprint: req_str(v, "pageFingerprint")?,
        quads,
        excerpt: req_str(v, "excerpt")?,
        passage_hash: req_str(v, "passageHash")?,
        lang: opt_str(v, "lang"),
        text: req_str(v, "text")?,
        provider: req_str(v, "provider")?,
        model: req_str(v, "model")?,
        created_at: req_num(v, "createdAt")?,
        saved_as_note: opt_bool(v, "savedAsNote"),
    })
}
fn run(v: &Value) -> R<HighlightRun> {
    let labels = array(v.get("labels"))?
        .iter()
        .map(|l| {
            Ok(HighlightLabel {
                id: req_str(l, "id")?,
                name: req_str(l, "name")?,
                color: numbers(l.get("color"))?
                    .try_into()
                    .map_err(|_| bad("a color"))?,
            })
        })
        .collect::<R<Vec<_>>>()?;
    Ok(HighlightRun {
        run_id: req_str(v, "runId")?,
        preset_id: req_str(v, "presetId")?,
        labels,
        pages: numbers(v.get("pages"))?,
        provider: req_str(v, "provider")?,
        model: req_str(v, "model")?,
        created_at: req_num(v, "createdAt")?,
    })
}
fn suggestion_state(value: Option<&Value>) -> R<HighlightSuggestionState> {
    HighlightSuggestionState::parse(text(value)?).ok_or_else(|| bad("a suggestion state"))
}
fn highlight_block(v: &Value) -> R<HighlightBlockInput> {
    let status = parse_enum!(v, "status", "a highlight status" => "done" => HighlightBlockStatus::Done, "failed" => HighlightBlockStatus::Failed);
    let suggestions = array(v.get("suggestions"))?
        .iter()
        .map(|s| {
            Ok(HighlightSuggestion {
                id: req_str(s, "id")?,
                label_id: req_str(s, "labelId")?,
                quote: req_str(s, "quote")?,
                state: suggestion_state(s.get("state"))?,
            })
        })
        .collect::<R<Vec<_>>>()?;
    Ok(HighlightBlockInput {
        key: key(v.get("key"))?,
        status,
        suggestions,
    })
}
fn to_json(value: &IpcValue) -> R<Value> {
    Ok(match value {
        IpcValue::Undefined | IpcValue::Null => Value::Null,
        IpcValue::Bool(v) => Value::Bool(*v),
        IpcValue::Number(v) => serde_json::Number::from_f64(*v).map_or(Value::Null, Value::Number),
        IpcValue::Date(v) => jscompat::to_iso_string(*v).map_or(Value::Null, Value::String),
        IpcValue::String(v) => Value::String(v.clone()),
        IpcValue::Array(v) => Value::Array(v.iter().map(to_json).collect::<R<_>>()?),
        IpcValue::Object(v) => Value::Object(
            v.iter()
                .filter(|(_, v)| !matches!(v, IpcValue::Undefined))
                .map(|(k, v)| Ok((k.clone(), to_json(v)?)))
                .collect::<R<_>>()?,
        ),
        IpcValue::Bytes(shell_contract::BytesKind::ArrayBuffer, _) => {
            Value::Object(Default::default())
        }
        IpcValue::Bytes(shell_contract::BytesKind::Uint8Array, bytes) => Value::Object(
            bytes
                .iter()
                .enumerate()
                .map(|(i, byte)| (i.to_string(), Value::from(*byte)))
                .collect(),
        ),
    })
}
fn native(value: JsonValue) -> Value {
    json_value_to_serde(&value)
}
fn values<V>(map: &jscompat::JsMap<V>, f: impl Fn(&V) -> JsonValue) -> Value {
    Value::Array(map.iter().map(|(_, v)| native(f(v))).collect())
}
fn slice_values<V>(items: &[V], f: impl Fn(&V) -> JsonValue) -> Value {
    Value::Array(items.iter().map(|v| native(f(v))).collect())
}
fn void(res: Result<(), CoreError>) -> R<Value> {
    res.map_err(fail)?;
    Ok(Value::Null)
}

pub(super) fn store(user_data: PathBuf, method: StoreMethod, args: Vec<IpcValue>) -> R<IpcValue> {
    let args = args.iter().map(to_json).collect::<R<Vec<_>>>()?;
    let dir = user_data
        .to_str()
        .ok_or_else(|| bad("a UTF-8 user-data path"))?;
    let _guard = crate::host::d2::RESULT_STORE_LOCK
        .lock()
        .map_err(|e| StoreError::Other(e.to_string()))?;
    let mut store =
        ResultStore::new(dir, ResultStoreOptions::default(), Box::new(SystemEnv)).map_err(fail)?;
    let arg = |i| args.get(i);
    let doc = || text(arg(0));
    let a1 = || text(arg(1));
    let req = |i, what| arg(i).ok_or_else(|| bad(what));
    let opt = |i| arg(i).and_then(Value::as_str);
    let m = |i| mode(&args, i);
    use StoreMethod::*;
    let result = match method {
        ListTranslations => Value::Array(
            store
                .list_translations(doc()?, m(1)?)
                .into_iter()
                .map(Value::String)
                .collect(),
        ),
        ReadTranslation => match store.read_translation(doc()?, a1()?, m(2)?).map_err(fail)? {
            None => Value::Null,
            Some(t) => serde_json::json!({
                "lang": t.lang, "provider": t.provider, "model": t.model,
                "blocks": values(&t.blocks, |b| b.to_value())
            }),
        },
        UnfinishedJobs => slice_values(&store.unfinished_jobs(doc()?), |v| v.to_value()),
        ReadAiReadPages => values(&store.read_ai_read_pages(doc()?), |v| v.to_value()),
        WriteAiReadPage => {
            let meta = AiReadMeta {
                provider: arg(3).and_then(|v| opt_str(v, "provider")),
                model: arg(3).and_then(|v| opt_str(v, "model")),
            };
            void(store.write_ai_read_page(
                doc()?,
                a1()?,
                &json_value_from_serde(arg(2).unwrap_or(&Value::Null)),
                &meta,
            ))?
        }
        WriteTranslationMeta => {
            let v = req(2, "meta")?;
            let meta = TranslationMetaInput {
                provider: req_str(v, "provider")?,
                model: req_str(v, "model")?,
            };
            void(store.write_translation_meta(doc()?, a1()?, &meta, m(3)?))?
        }
        WriteTranslationBlocks => {
            let blocks = array(arg(2))?.iter().map(block).collect::<R<Vec<_>>>()?;
            void(store.write_translation_blocks(doc()?, a1()?, &blocks, m(3)?))?
        }
        DeleteTranslation => void(store.delete_translation(doc()?, a1()?, m(2)?))?,
        WriteJob => void(store.write_job(doc()?, &job(req(1, "a job")?)?))?,
        HeartbeatJob => Value::Bool(
            store
                .heartbeat_job(doc()?, kind(arg(1))?, opt(2), m(3)?)
                .map_err(fail)?,
        ),
        WritePassage => void(store.write_passage(doc()?, &passage(req(1, "a card")?)?))?,
        DeletePassage => void(store.delete_passage(doc()?, a1()?))?,
        WriteHighlightRun => void(store.write_highlight_run(doc()?, &run(req(1, "a run")?)?))?,
        WriteHighlightBlocks => {
            let blocks = array(arg(2))?
                .iter()
                .map(highlight_block)
                .collect::<R<Vec<_>>>()?;
            void(store.write_highlight_blocks(doc()?, a1()?, &blocks))?
        }
        SetHighlightSuggestionStates => {
            let mut states = JsObject::new();
            if let Some(Value::Object(map)) = arg(3) {
                for (id, state) in map {
                    states.set(id.as_str(), suggestion_state(Some(state))?);
                }
            }
            Value::Bool(
                store
                    .set_highlight_suggestion_states(doc()?, a1()?, &key(arg(2))?, &states)
                    .map_err(fail)?,
            )
        }
        DeleteHighlightRun => void(store.delete_highlight_run(doc()?, a1()?))?,
        WriteInsights => {
            void(store.write_insights(doc()?, &json_value_from_serde(req(1, "an entry")?)))?
        }
        WriteEditedTranslationBlock => void(store.write_edited_translation_block(
            doc()?,
            a1()?,
            &key(arg(2))?,
            text(arg(3))?,
            m(4)?,
        ))?,
        DeleteTranslationExceptEdited => Value::from(
            store
                .delete_translation_except_edited(doc()?, a1()?, m(2)?)
                .map_err(fail)?,
        ),
        ReadPassages => slice_values(&store.read_passages(doc()?), |v| v.to_value()),
        ListHighlightRuns => slice_values(&store.list_highlight_runs(doc()?), |v| v.to_value()),
        ReadHighlightBlocks => values(&store.read_highlight_blocks(doc()?, a1()?), |v| {
            v.to_value()
        }),
        ReadInsights => store
            .read_insights(doc()?, a1()?)
            .map_or(Value::Null, |v| native(v.to_value())),
        CountEditedTranslationBlocks => Value::from(
            store
                .count_edited_translation_blocks(doc()?, opt(1), m(2)?)
                .map_err(fail)?,
        ),
        CountPassages => Value::from(store.count_passages(doc()?)),
        MigrateDocument => {
            let input = req(0, "input")?;
            let keep = input
                .get("keepBlockKeys")
                .map(|v| {
                    array(Some(v))?
                        .iter()
                        .map(|v| key(Some(v)))
                        .collect::<R<Vec<_>>>()
                })
                .transpose()?;
            let input = MigrateInput {
                old_doc_hash: req_str(input, "oldDocHash")?,
                new_doc_hash: req_str(input, "newDocHash")?,
                page_fingerprints: strings(input.get("pageFingerprints"))?,
                keep_block_keys: keep,
            };
            native(store.migrate_document(&input).map_err(fail)?.to_value())
        }
        DeleteDocument => void(store.delete_document(doc()?))?,
        ListJobs => slice_values(&store.list_jobs(doc()?), |v| v.to_value()),
        ReadJob => native(
            store
                .read_job(doc()?, kind(arg(1))?, opt(2), m(3)?)
                .to_value(),
        ),
    };
    Ok(value_to_ipc(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn writes_and_reads_real_page_records() {
        let dir = std::env::temp_dir().join(format!(
            "pdf-store-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let args = vec![
            IpcValue::String("document".into()),
            IpcValue::String("page".into()),
            IpcValue::Object(vec![("version".into(), IpcValue::Number(1.0))]),
        ];
        store(dir.clone(), StoreMethod::WriteAiReadPage, args).unwrap();
        let pages = store(
            dir.clone(),
            StoreMethod::ReadAiReadPages,
            vec![IpcValue::String("document".into())],
        )
        .unwrap();
        let IpcValue::Array(pages) = pages else {
            panic!("expected page array")
        };
        assert_eq!(pages.len(), 1);
        assert!(
            matches!(&pages[0], IpcValue::Object(fields) if fields.iter().any(|(key, value)| key == "pageFingerprint" && *value == IpcValue::String("page".into())))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_unsafe_store_segments() {
        let dir = std::env::temp_dir().join("pdf-store-invalid-key");
        let result = store(
            dir,
            StoreMethod::WriteAiReadPage,
            vec![
                IpcValue::String("../outside".into()),
                IpcValue::String("page".into()),
                IpcValue::Object(vec![("version".into(), IpcValue::Number(1.0))]),
            ],
        );
        assert!(matches!(result, Err(StoreError::Type(_))));
    }
}
