//! `epub.*` of the book translation that work on plain values: store keys,
//! the units of an open chapter and of the titles and contents, the
//! instruction, batching, reading a model answer, and the language defaults.
//! The model call itself awaits the host's provider, so its loop of resends
//! stays in the binding; each answer is read here (`readTranslationAnswer`).

use serde_json::{Value, json};

use crate::epub_api::{
    Out, arg, field_number, field_text, list, mode_of, number_value, object, strings, text, thrown,
    type_error, units_value,
};
use crate::epub_api_chapter::{chapter_of, context_of, context_value};
use epub_engine::notation::NotationContext;
use epub_engine::pdf_structure::{InlineRun, TranslationBlockKey};
use epub_engine::translate::call::{
    Checked, EpubCallUnit, TranslationJobItem, batch_epub_translation_items, check_translation,
    epub_unit_tokens, parse_translation_output,
};
use epub_engine::translate::keys::{
    epub_block_key_string, epub_chapter_fingerprint, epub_translation_keys,
};
use epub_engine::translate::language::{
    default_epub_target_language, epub_book_language, epub_sample_text,
};
use epub_engine::translate::prompt::{
    EpubTranslationRequestBlock, build_epub_translation_request, epub_translation_system_prompt,
};
use epub_engine::translate::units::{
    EpubMetadataLabels, EpubTranslationUnit, EpubUnitSource, chapter_translation_units,
    metadata_translation_units,
};
use epub_engine::utf16::units;

pub fn key_value(key: &TranslationBlockKey) -> Value {
    json!({
        "pageFingerprint": key.page_fingerprint,
        "textHash": key.text_hash,
        "occurrence": key.occurrence,
    })
}

fn key_of(value: &Value) -> Result<TranslationBlockKey, String> {
    let occurrence = field_number(value, "occurrence")?;
    Ok(TranslationBlockKey {
        page_fingerprint: field_text(value, "pageFingerprint")?.to_owned(),
        text_hash: field_text(value, "textHash")?.to_owned(),
        occurrence: occurrence.max(0.0) as usize,
    })
}

fn run_value(run: &InlineRun) -> Value {
    match run {
        InlineRun::Text {
            text,
            bold,
            italic,
            href,
        } => {
            let mut out = vec![("kind", json!("text")), ("text", units_value(text))];
            if *bold {
                out.push(("bold", json!(true)));
            }
            if *italic {
                out.push(("italic", json!(true)));
            }
            if let Some(href) = href {
                out.push(("href", json!(href)));
            }
            object(out)
        }
        InlineRun::FootnoteRef { id, marker } => {
            let mut out = vec![("kind", json!("footnoteRef")), ("id", json!(id))];
            if let Some(marker) = marker {
                out.push(("marker", json!(marker)));
            }
            object(out)
        }
        InlineRun::Math { latex } => json!({ "kind": "math", "latex": units_value(latex) }),
        InlineRun::LineBreak => json!({ "kind": "lineBreak" }),
    }
}

fn run_of(value: &Value) -> Result<InlineRun, String> {
    let flag = |key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
    Ok(match field_text(value, "kind")? {
        "text" => InlineRun::Text {
            text: units(field_text(value, "text")?),
            bold: flag("bold"),
            italic: flag("italic"),
            href: value.get("href").and_then(Value::as_str).map(str::to_owned),
        },
        "footnoteRef" => InlineRun::FootnoteRef {
            id: field_text(value, "id")?.to_owned(),
            marker: value
                .get("marker")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        "math" => InlineRun::Math {
            latex: units(field_text(value, "latex")?),
        },
        "lineBreak" => InlineRun::LineBreak,
        other => return Err(type_error(format!("unknown run kind {other}"))),
    })
}

fn source_value(source: &EpubUnitSource) -> Value {
    match source {
        EpubUnitSource::Block {
            spine_index,
            path,
            block_id,
        } => json!({
            "kind": "block",
            "spineIndex": number_value(*spine_index),
            "path": path,
            "blockId": block_id,
        }),
        EpubUnitSource::Title { index } => json!({ "kind": "title", "index": index }),
        EpubUnitSource::Nav { index } => json!({ "kind": "nav", "index": index }),
        EpubUnitSource::Ncx { index } => json!({ "kind": "ncx", "index": index }),
    }
}

pub fn unit_value(unit: &EpubTranslationUnit) -> Value {
    json!({
        "runs": unit.runs.iter().map(run_value).collect::<Vec<_>>(),
        "pageFingerprint": unit.page_fingerprint,
        "page": number_value(unit.page),
        "key": key_value(&unit.key),
        "text": units_value(&unit.text),
        "plainText": units_value(&unit.plain_text),
        "context": context_value(&unit.context),
        "sources": unit.sources.iter().map(source_value).collect::<Vec<_>>(),
    })
}

/// A unit as far as the model call reads it: its text and context.
struct CallUnit {
    text: Vec<u16>,
    context: NotationContext,
}

impl EpubCallUnit for CallUnit {
    fn text(&self) -> &[u16] {
        &self.text
    }

    fn context(&self) -> &NotationContext {
        &self.context
    }
}

fn call_unit_of(value: &Value, with_context: bool) -> Result<CallUnit, String> {
    Ok(CallUnit {
        text: units(field_text(value, "text")?),
        context: if with_context {
            context_of(value.get("context").unwrap_or(&Value::Null))?
        } else {
            NotationContext::default()
        },
    })
}

fn labels_of(value: &Value) -> Result<Vec<Vec<u16>>, String> {
    Ok(strings(value, "the labels")?
        .iter()
        .map(|label| units(label))
        .collect())
}

/// The answer of `name`, or `None` where it is not a translation function.
pub fn invoke(name: &str, args: &[Value]) -> Option<Out> {
    run(name, args).transpose().map(|r| r.map(Some))
}

fn run(name: &str, args: &[Value]) -> Result<Option<Value>, String> {
    Ok(Some(match name {
        // keys.ts
        "epubChapterFingerprint" => json!(epub_chapter_fingerprint(&units(text(args, 0)?))),
        "epubTranslationKeys" => {
            let mut owned: Vec<(Vec<InlineRun>, String)> = Vec::new();
            for unit in list(arg(args, 0), "the units")? {
                owned.push((
                    list(unit.get("runs").unwrap_or(&Value::Null), "runs")?
                        .iter()
                        .map(run_of)
                        .collect::<Result<_, _>>()?,
                    field_text(unit, "pageFingerprint")?.to_owned(),
                ));
            }
            let pairs: Vec<(&[InlineRun], &str)> = owned
                .iter()
                .map(|(runs, fingerprint)| (runs.as_slice(), fingerprint.as_str()))
                .collect();
            Value::Array(
                epub_translation_keys(&pairs)
                    .iter()
                    .map(key_value)
                    .collect(),
            )
        }
        "epubBlockKeyString" => json!(epub_block_key_string(&key_of(arg(args, 0))?)),
        // units.ts
        "chapterTranslationUnits" => {
            let map = chapter_of(arg(args, 0))?;
            let chapter = arg(args, 1);
            Value::Array(
                chapter_translation_units(
                    &map,
                    field_number(chapter, "index")?,
                    field_text(chapter, "path")?,
                )
                .map_err(thrown)?
                .iter()
                .map(unit_value)
                .collect(),
            )
        }
        "metadataTranslationUnits" => {
            let labels = arg(args, 0);
            let field = |key: &str| labels.get(key).unwrap_or(&Value::Null);
            Value::Array(
                metadata_translation_units(&EpubMetadataLabels {
                    titles: labels_of(field("titles"))?,
                    nav: labels_of(field("nav"))?,
                    ncx: labels_of(field("ncx"))?,
                })
                .iter()
                .map(unit_value)
                .collect(),
            )
        }
        // prompt.ts
        "epubTranslationSystemPrompt" => json!(epub_translation_system_prompt(
            text(args, 0)?,
            mode_of(arg(args, 1))?
        )),
        "buildEpubTranslationRequest" => {
            let blocks = list(arg(args, 1), "the blocks")?
                .iter()
                .map(|b| {
                    Ok(EpubTranslationRequestBlock {
                        id: units(field_text(b, "id")?),
                        text: units(field_text(b, "text")?),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let request =
                build_epub_translation_request(text(args, 0)?, &blocks, mode_of(arg(args, 2))?);
            json!({ "system": request.system, "prompt": request.prompt })
        }
        // call.ts
        "epubUnitTokens" => number_value(epub_unit_tokens(&call_unit_of(arg(args, 0), false)?)),
        "batchEpubTranslationItems" => {
            let items = list(arg(args, 0), "the texts")?
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    Ok(TranslationJobItem {
                        block: CallUnit {
                            text: units(
                                text.as_str()
                                    .ok_or_else(|| type_error("a unit text is not a string"))?,
                            ),
                            context: NotationContext::default(),
                        },
                        key: TranslationBlockKey {
                            page_fingerprint: String::new(),
                            text_hash: String::new(),
                            occurrence: i,
                        },
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let max = match arg(args, 1) {
                Value::Null => None,
                value => Some(crate::epub_api::number_of(value)?),
            };
            let batches = batch_epub_translation_items(&items, max).map_err(thrown)?;
            Value::Array(
                batches
                    .iter()
                    .map(|batch| {
                        batch
                            .iter()
                            .map(|item| json!(item.key.occurrence))
                            .collect()
                    })
                    .collect(),
            )
        }
        // the answer of one model call, read for the units it was asked about:
        // null when nothing of it reads, else per unit what came back
        "readTranslationAnswer" => {
            let Some(parsed) = parse_translation_output(text(args, 0)?) else {
                return Ok(Some(Value::Null));
            };
            let mut out = Vec::new();
            for asked in list(arg(args, 1), "the units asked")? {
                let id = field_text(asked, "id")?;
                let Some(answer) = parsed.get(id) else {
                    out.push(json!({ "status": "missing" }));
                    continue;
                };
                out.push(
                    match check_translation(&call_unit_of(asked, true)?, answer).map_err(thrown)? {
                        Checked::Ok(text) => json!({ "status": "ok", "text": units_value(&text) }),
                        Checked::Failed(reason) => json!({ "status": "failed", "reason": reason }),
                    },
                );
            }
            Value::Array(out)
        }
        // language.ts
        "epubBookLanguage" => {
            match epub_book_language(
                &strings(arg(args, 0), "the languages")?,
                &units(text(args, 1)?),
            ) {
                Some(language) => Value::String(language),
                None => Value::Null,
            }
        }
        "defaultEpubTargetLanguage" => json!(default_epub_target_language(
            text(args, 0)?,
            &strings(arg(args, 1), "the languages")?,
            &units(text(args, 2)?),
            mode_of(arg(args, 3))?,
        )),
        "epubSampleText" => {
            let skeletons = list(arg(args, 0), "the units")?
                .iter()
                .map(|unit| {
                    Ok(EpubTranslationUnit {
                        runs: Vec::new(),
                        page_fingerprint: String::new(),
                        page: field_number(unit, "page")?,
                        key: TranslationBlockKey {
                            page_fingerprint: String::new(),
                            text_hash: String::new(),
                            occurrence: 0,
                        },
                        text: Vec::new(),
                        plain_text: units(field_text(unit, "plainText")?),
                        context: NotationContext::default(),
                        sources: Vec::new(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            units_value(&epub_sample_text(&skeletons))
        }
        _ => return Ok(None),
    }))
}
