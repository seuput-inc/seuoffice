//! `epub.*` of a whole book: opening behind the zip gate, the entries of an
//! opened book, saving, the translation units of a book and the translated
//! book, and the byte helpers (fonts, SHA-1, text encodings, paths).
//!
//! An opened book stays here, in a table, by the handle `openEpub` answers;
//! the binding's book object reads its entries through it and lets it go with
//! `closeBook` (its `close()`, or a finalizer when the object is collected).
//! A handle that is let go answers an error, never another book.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};

use crate::epub_api::{Out, arg, field_number, list, mode_of, opt_text, text, thrown, type_error};
use crate::epub_api_chapter::replacements_of;
use crate::epub_api_translate::{key_value, unit_value};
use crate::invoke::InvokeEnv;
use epub_engine::open::{EPUB_ZIP_LIMITS, EpubOpenResult, open_epub};
use epub_engine::primitives::{
    DecodedText, decode_entry_text, deobfuscate_font, directory_of, encode_entry_text,
    file_name_of, font_obfuscation_key, has_url_scheme, is_font_obfuscation_algorithm,
    normalize_zip_path, obfuscate_font, obfuscate_font_with_key, resolve_href, sha1,
};
use epub_engine::save::{EpubSaveOptions, EpubSaveResult, SaveOriginal, save_epub};
use epub_engine::translate::book_units::{epub_toc_labels, epub_translation_units};
use epub_engine::translate::keys::epub_document_hash;
use epub_engine::translate::migrate::epub_migration_info;
use epub_engine::translate::output::{
    BuildTranslatedEpubOptions, BuildTranslatedEpubResult, EpubTranslationOutcome,
    EpubTranslationOutputKind, build_translated_epub,
};
use epub_engine::types::EpubBook;
use epub_engine::utf16::units;
use ooxml_pkg::ZipLimits;

thread_local! {
    static BOOKS: RefCell<(u32, HashMap<u32, Rc<EpubBook>>)> = RefCell::new((0, HashMap::new()));
}

/// The request blob argument `index` names.
fn blob<'a>(env: &InvokeEnv<'a>, args: &[Value], index: usize) -> Result<&'a [u8], String> {
    env.blob(arg(args, index))
}

fn book_of(value: &Value) -> Result<Rc<EpubBook>, String> {
    let handle = value
        .as_u64()
        .ok_or_else(|| type_error("a book handle is not a number"))?;
    BOOKS
        .with(|books| books.borrow().1.get(&(handle as u32)).cloned())
        .ok_or_else(|| format!("the book {handle} is closed"))
}

fn keep(book: EpubBook) -> u32 {
    BOOKS.with(|books| {
        let mut books = books.borrow_mut();
        books.0 += 1;
        let handle = books.0;
        books.1.insert(handle, Rc::new(book));
        handle
    })
}

/// `ZipLimits` of zip-gate; absent is the book limits.
fn limits_of(value: &Value) -> Result<ZipLimits, String> {
    if value.is_null() {
        return Ok(EPUB_ZIP_LIMITS);
    }
    let parts = field_number(value, "maxParts")?;
    Ok(ZipLimits {
        max_parts: if parts.is_finite() {
            parts.max(0.0) as usize
        } else if parts > 0.0 {
            usize::MAX
        } else {
            0
        },
        max_part_bytes: field_number(value, "maxPartBytes")?,
        max_total_bytes: field_number(value, "maxTotalBytes")?,
    })
}

fn decoded_value(decoded: &DecodedText) -> Value {
    json!({ "text": decoded.text, "encoding": decoded.encoding.label(), "valid": decoded.valid })
}

fn optional_blob(env: &mut InvokeEnv<'_>, bytes: Option<Vec<u8>>) -> Value {
    bytes.map_or(Value::Null, |bytes| env.put_blob(bytes))
}

fn outcome_of(value: &Value) -> Result<EpubTranslationOutcome, String> {
    Ok(EpubTranslationOutcome {
        translated: value.get("status").and_then(Value::as_str) == Some("translated"),
        text: match value.get("text") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(units(text)),
            Some(_) => return Err(type_error("a result's text is not a string")),
        },
        reason: value
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn chapters_of(value: &Value) -> Result<Option<Vec<f64>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    list(value, "the chapters")?
        .iter()
        .map(crate::epub_api::number_of)
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// `/^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/`: a language tag as the translated book takes one.
fn is_language_tag(lang: &str) -> bool {
    let mut parts = lang.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=8).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// The answer of `name`, or `None` where it is not a book function.
pub fn invoke(env: &mut InvokeEnv<'_>, name: &str, args: &[Value]) -> Option<Out> {
    run(env, name, args).transpose().map(|r| r.map(Some))
}

fn run(env: &mut InvokeEnv<'_>, name: &str, args: &[Value]) -> Result<Option<Value>, String> {
    Ok(Some(match name {
        // paths.ts
        "hasUrlScheme" => json!(has_url_scheme(text(args, 0)?)),
        "normalizeZipPath" => json!(normalize_zip_path(text(args, 0)?)),
        "directoryOf" => json!(directory_of(text(args, 0)?)),
        "fileNameOf" => json!(file_name_of(text(args, 0)?)),
        "resolveHref" => match resolve_href(text(args, 0)?, text(args, 1)?) {
            Some(resolved) => json!({ "path": resolved.path, "fragment": resolved.fragment }),
            None => Value::Null,
        },
        // fonts.ts, sha1.ts, encoding.ts
        "isFontObfuscationAlgorithm" => json!(is_font_obfuscation_algorithm(text(args, 0)?)),
        "fontObfuscationKey" => {
            let key = font_obfuscation_key(text(args, 0)?, text(args, 1)?);
            optional_blob(env, key)
        }
        "obfuscateFontWithKey" => {
            let out =
                obfuscate_font_with_key(blob(env, args, 0)?, text(args, 1)?, blob(env, args, 2)?);
            env.put_blob(out)
        }
        "obfuscateFont" => {
            let out = obfuscate_font(blob(env, args, 0)?, text(args, 1)?, text(args, 2)?);
            optional_blob(env, out)
        }
        "deobfuscateFont" => {
            let out = deobfuscate_font(blob(env, args, 0)?, text(args, 1)?, text(args, 2)?);
            optional_blob(env, out)
        }
        "sha1" => {
            let digest = sha1(blob(env, args, 0)?).to_vec();
            env.put_blob(digest)
        }
        "decodeEntryText" => decoded_value(&decode_entry_text(blob(env, args, 0)?)),
        "encodeEntryText" => {
            let out = encode_entry_text(&units(text(args, 0)?), text(args, 1)?);
            env.put_blob(out)
        }
        // open.ts
        "openEpub" => match open_epub(blob(env, args, 0)?, &limits_of(arg(args, 1))?) {
            EpubOpenResult::Opened(book) => {
                let info = serde_json::to_value(&book.info).map_err(|e| e.to_string())?;
                json!({ "ok": true, "handle": keep(*book), "info": info })
            }
            EpubOpenResult::Refused { reason, detail } => {
                json!({ "ok": false, "reason": reason.as_str(), "detail": detail })
            }
        },
        "closeBook" => {
            let handle = arg(args, 0).as_u64().unwrap_or(0) as u32;
            json!(BOOKS.with(|books| books.borrow_mut().1.remove(&handle).is_some()))
        }
        "openBookCount" => json!(BOOKS.with(|books| books.borrow().1.len())),
        "bookHas" => json!(book_of(arg(args, 0))?.has(text(args, 1)?)),
        "bookRead" => {
            let bytes = book_of(arg(args, 0))?.read(text(args, 1)?)?;
            optional_blob(env, bytes)
        }
        "bookReadText" => match book_of(arg(args, 0))?.read_text(text(args, 1)?)? {
            Some(decoded) => decoded_value(&decoded),
            None => Value::Null,
        },
        "bookReadForRendering" => {
            let bytes = book_of(arg(args, 0))?.read_for_rendering(text(args, 1)?)?;
            optional_blob(env, bytes)
        }
        // save.ts: (bytes | null, handle | null, [[path, replacements]], limits, now)
        "saveEpub" => {
            let mut edits = Vec::new();
            for pair in list(arg(args, 2), "the edits")? {
                let path = pair
                    .get(0)
                    .and_then(Value::as_str)
                    .ok_or_else(|| type_error("an edit has no path"))?;
                edits.push((
                    path.to_owned(),
                    replacements_of(pair.get(1).unwrap_or(&Value::Null))?,
                ));
            }
            let limits = limits_of(arg(args, 3))?;
            let options = EpubSaveOptions {
                limits: &limits,
                now: crate::epub_api::number(args, 4)?,
            };
            let book;
            let original = if arg(args, 1).is_null() {
                SaveOriginal::Bytes(blob(env, args, 0)?)
            } else {
                book = book_of(arg(args, 1))?;
                SaveOriginal::Book(&book)
            };
            match save_epub(original, &edits, &options).map_err(thrown)? {
                EpubSaveResult::Unchanged => json!({ "ok": true, "changed": false }),
                EpubSaveResult::Saved {
                    bytes,
                    changed_chapters,
                } => json!({
                    "ok": true,
                    "changed": true,
                    "bytes": env.put_blob(bytes),
                    "changedChapters": changed_chapters,
                }),
                EpubSaveResult::Refused {
                    reason,
                    path,
                    detail,
                } => {
                    json!({ "ok": false, "reason": reason.as_str(), "path": path, "detail": detail })
                }
            }
        }
        // translate/units.ts, keys.ts, migrate.ts
        "epubTocLabels" => {
            let labels = epub_toc_labels(&*book_of(arg(args, 0))?)?;
            json!({ "nav": labels.nav, "ncx": labels.ncx })
        }
        "epubTranslationUnits" => {
            let book = book_of(arg(args, 0))?;
            let chapters = chapters_of(arg(args, 1))?;
            let result = epub_translation_units(&book, chapters.as_deref()).map_err(thrown)?;
            json!({
                "units": result.units.iter().map(unit_value).collect::<Vec<_>>(),
                "skipped": result.skipped.iter()
                    .map(|s| json!({ "index": s.index, "path": s.path, "reason": s.reason }))
                    .collect::<Vec<_>>(),
            })
        }
        "epubMigrationInfo" => {
            let book = book_of(arg(args, 0))?;
            let keys = epub_translation_units(&book, None)
                .map_err(thrown)?
                .units
                .into_iter()
                .map(|unit| unit.key)
                .collect();
            let paths: Vec<String> = book
                .info
                .spine
                .items
                .iter()
                .map(|item| item.path.clone())
                .collect();
            let info = epub_migration_info(&paths, keys, text(args, 1)?, text(args, 2)?);
            let keys = |list: &[epub_engine::pdf_structure::TranslationBlockKey]| {
                Value::Array(list.iter().map(key_value).collect())
            };
            json!({
                "oldDocHash": info.input.old_doc_hash,
                "newDocHash": info.input.new_doc_hash,
                "pageFingerprints": info.input.page_fingerprints,
                "blockKeys": keys(&info.block_keys),
                "keepBlockKeys": keys(info.input.keep_block_keys.as_deref().unwrap_or_default()),
            })
        }
        "epubDocumentHash" => json!(epub_document_hash(blob(env, args, 0)?)),
        // translate/output.ts: (bytes, { kind, lang, chapters, results: [[key, outcome]], now, uuid, mode, limits })
        "buildTranslatedEpub" => {
            let options = arg(args, 1);
            let field = |key: &str| options.get(key).unwrap_or(&Value::Null);
            let lang = field("lang")
                .as_str()
                .ok_or_else(|| type_error("lang is not a string"))?;
            // the TypeScript refuses a language that is no tag before it looks at the mode
            let mode = match mode_of(field("mode")) {
                Ok(mode) => mode,
                Err(_) if !is_language_tag(lang) => Default::default(),
                Err(error) => return Err(error),
            };
            let mut results = HashMap::new();
            for pair in list(field("results"), "the results")? {
                let key = pair
                    .get(0)
                    .and_then(Value::as_str)
                    .ok_or_else(|| type_error("a result has no key"))?;
                results.insert(
                    key.to_owned(),
                    outcome_of(pair.get(1).unwrap_or(&Value::Null))?,
                );
            }
            let chapters = chapters_of(field("chapters"))?;
            let limits = limits_of(field("limits"))?;
            let uuid = opt_text(&[field("uuid").clone()], 0)?
                .unwrap_or_default()
                .to_owned();
            let built = build_translated_epub(
                blob(env, args, 0)?,
                &BuildTranslatedEpubOptions {
                    limits: &limits,
                    kind: if field("kind").as_str() == Some("bilingual") {
                        EpubTranslationOutputKind::Bilingual
                    } else {
                        EpubTranslationOutputKind::Translated
                    },
                    lang,
                    chapters: chapters.as_deref(),
                    results: &results,
                    now: field_number(options, "now")?,
                    uuid: &uuid,
                    mode,
                },
            )
            .map_err(thrown)?;
            match built {
                BuildTranslatedEpubResult::Refused { reason, detail } => {
                    json!({ "ok": false, "reason": reason.as_str(), "detail": detail })
                }
                BuildTranslatedEpubResult::Built {
                    bytes,
                    report,
                    identifier,
                } => json!({
                    "ok": true,
                    "bytes": env.put_blob(bytes),
                    "identifier": identifier,
                    "report": {
                        "translatedBlocks": report.translated_blocks,
                        "untranslatedBlocks": report.untranslated_blocks.iter().map(|b| json!({
                            "chapter": b.chapter, "path": b.path, "blockId": b.block_id, "reason": b.reason,
                        })).collect::<Vec<_>>(),
                        "originalChapters": report.original_chapters.iter().map(|c| json!({
                            "chapter": c.chapter, "path": c.path, "reason": c.reason,
                        })).collect::<Vec<_>>(),
                    },
                }),
            }
        }
        _ => return Ok(None),
    }))
}
