//! `epub.*` of a chapter: the position-keeping XML reader, the block map, the
//! block notation, marks, edits, range replacements and the chapter text.
//!
//! A chapter's document crosses to the host flat: the elements in document
//! order, each naming its parent and its element children by index, so no
//! nesting reaches JSON and the binding rebuilds the tree with its parents.
//! The source is not sent back; the binding keeps the string it gave. A
//! chapter comes back from the host as `{ source, ids: [[start, id], ...],
//! nextId }`: the engine reads the source again and names its blocks with
//! those ids. The last few chapters it read are kept, by a hash of that
//! reference, so the calls a screen makes on one chapter read it once.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use serde_json::{Value, json};

use crate::epub_api::{
    Out, arg, field_bool, field_number, field_text, list, number, number_value, object, text,
    text_units, thrown, type_error, units_value,
};
use epub_engine::blocks::{
    ChapterBlock, ChapterMap, OpenChapter, chapter_with_ids, find_block, is_flowing_kind,
    open_chapter, remap_chapter,
};
use epub_engine::edits::{
    BlockEdit, EditFailure, EditRefusal, EditsResult, MarkKind, Neighbour, apply_block_edit,
    apply_block_edits, block_edit_replacements,
};
use epub_engine::marks::toggle_mark_in_tree;
use epub_engine::notation::{
    MarkName, MarkSource, NotationContext, NotationError, NotationNode, NotationOptions,
    PlaceholderSource, block_notation, block_plain_text, check_notation, encode_block,
    escape_notation_text, new_block_notation_to_xhtml, notation_plain_text, notation_to_xhtml,
    notation_tree_to_xhtml, parse_block_notation, serialize_notation,
};
use epub_engine::ranges::writing_mode::{css_declares_vertical_writing, is_vertical_writing_mode};
use epub_engine::ranges::{
    RangeReplacement, apply_replacements, compose_replacements, map_offset, sort_replacements,
    validate_replacements,
};
use epub_engine::save::{
    format_modified_timestamp, mask_undefined_entities, modified_replacements,
};
use epub_engine::text::extract_chapter_text;
use epub_engine::utf16::units;
use epub_engine::xml_positions::{
    PositionsHost, check_well_formed, decode_character_data, parse_xml, resolve_html_entity,
};
use epub_engine::xml_positions_types::{
    OtherKind, XmlDocument, XmlNode, XmlParseResult, XmlText, deeper, text_raw_offset,
};

// ---------------------------------------------------------------------------
// Range replacements

pub fn replacement_value(r: &RangeReplacement) -> Value {
    json!({ "start": number_value(r.start), "end": number_value(r.end), "text": units_value(&r.text) })
}

pub fn replacements_value(replacements: &[RangeReplacement]) -> Value {
    Value::Array(replacements.iter().map(replacement_value).collect())
}

pub fn replacement_of(value: &Value) -> Result<RangeReplacement, String> {
    Ok(RangeReplacement {
        start: field_number(value, "start")?,
        end: field_number(value, "end")?,
        text: units(field_text(value, "text")?),
    })
}

pub fn replacements_of(value: &Value) -> Result<Vec<RangeReplacement>, String> {
    list(value, "the replacements")?
        .iter()
        .map(replacement_of)
        .collect()
}

// ---------------------------------------------------------------------------
// Documents

fn attributes_value(attributes: &[epub_engine::xml_positions_types::XmlAttribute]) -> Value {
    Value::Array(
        attributes
            .iter()
            .map(|a| json!({ "name": a.name, "value": a.value }))
            .collect(),
    )
}

fn text_node_value(text: &XmlText) -> Value {
    json!({
        "type": "text",
        "start": text.start,
        "end": text.end,
        "value": units_value(&text.value),
        "cdata": text.cdata,
    })
}

/// The document written flat; the binding puts `source` back.
fn doc_value(doc: &XmlDocument) -> Value {
    let elements: Vec<Value> = doc
        .elements
        .iter()
        .map(|el| {
            let children: Vec<Value> = el
                .children
                .iter()
                .map(|child| match child {
                    XmlNode::Element(id) => json!(id),
                    XmlNode::Text(text) => text_node_value(text),
                    XmlNode::Other(other) => json!({
                        "type": if other.kind == OtherKind::Comment { "comment" } else { "pi" },
                        "start": other.start,
                        "end": other.end,
                    }),
                })
                .collect();
            json!({
                "name": el.name,
                "local": el.local,
                "attributes": attributes_value(&el.attributes),
                "start": el.start,
                "startTagEnd": el.start_tag_end,
                "endTagStart": el.end_tag_start,
                "end": el.end,
                "selfClosing": el.self_closing,
                "parent": el.parent,
                "children": children,
            })
        })
        .collect();
    json!({ "root": doc.root, "hasDoctype": doc.has_doctype, "elements": elements })
}

fn parse_result_value(result: &XmlParseResult) -> Value {
    match result {
        XmlParseResult::Ok(doc) => json!({ "ok": true, "doc": doc_value(doc) }),
        XmlParseResult::Err { error, offset } => {
            json!({ "ok": false, "error": error, "offset": offset })
        }
    }
}

// ---------------------------------------------------------------------------
// Chapters

fn block_value(block: &ChapterBlock) -> Value {
    json!({
        "id": block.id,
        "kind": block.kind.as_str(),
        "tag": block.tag,
        "attributes": attributes_value(&block.attributes),
        "flowing": block.flowing,
        "selfClosing": block.self_closing,
        "outer": { "start": block.outer.start, "end": block.outer.end },
        "inner": { "start": block.inner.start, "end": block.inner.end },
        "element": block.element,
    })
}

pub fn open_chapter_value(map: &OpenChapter) -> Value {
    json!({
        "broken": false,
        "doc": doc_value(&map.doc),
        "blocks": map.blocks.iter().map(block_value).collect::<Vec<_>>(),
        "nextId": map.next_id,
    })
}

/// A chapter map for the binding; the binding puts `source` back.
pub fn chapter_value(map: &ChapterMap) -> Value {
    match map {
        ChapterMap::Open(open) => open_chapter_value(open),
        ChapterMap::Broken(broken) => {
            json!({ "broken": true, "error": broken.error, "offset": broken.offset })
        }
    }
}

/// How many read chapters are kept.
const CHAPTERS_KEPT: usize = 8;

thread_local! {
    static CHAPTERS: RefCell<Vec<(u64, Rc<OpenChapter>)>> = const { RefCell::new(Vec::new()) };
}

/// The open chapter a `{ source, ids, nextId }` from the binding names.
pub fn chapter_of(value: &Value) -> Result<Rc<OpenChapter>, String> {
    let source = field_text(value, "source")?;
    let next_id = field_number(value, "nextId")?;
    if !(next_id.fract() == 0.0 && next_id >= 0.0 && next_id < usize::MAX as f64) {
        return Err(type_error("nextId is not a count"));
    }
    let next_id = next_id as usize;
    let mut ids = Vec::new();
    for pair in list(value.get("ids").unwrap_or(&Value::Null), "the block ids")? {
        let start = pair
            .get(0)
            .and_then(Value::as_u64)
            .ok_or_else(|| type_error("a block id has no start"))?;
        let id = pair
            .get(1)
            .and_then(Value::as_str)
            .ok_or_else(|| type_error("a block id has no id"))?;
        let start = usize::try_from(start).map_err(|_| type_error("block start out of range"))?;
        ids.push((start, id.to_owned()));
    }
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    ids.hash(&mut hasher);
    next_id.hash(&mut hasher);
    let key = hasher.finish();
    if let Some(found) = CHAPTERS.with(|kept| {
        let mut kept = kept.borrow_mut();
        // The parsed map already owns the full key, including the source in UTF-16.
        let at = kept.iter().position(|(hash, map)| {
            *hash == key
                && map.next_id == next_id
                && map
                    .blocks
                    .iter()
                    .map(|b| (b.outer.start, &b.id))
                    .eq(ids.iter().map(|(start, id)| (*start, id)))
                && map.source().iter().copied().eq(source.encode_utf16())
        })?;
        let entry = kept.remove(at);
        let map = Rc::clone(&entry.1);
        kept.push(entry);
        Some(map)
    }) {
        return Ok(found);
    }
    let map =
        match chapter_with_ids(&PositionsHost, &units(source), &ids, next_id).map_err(thrown)? {
            ChapterMap::Open(open) => Rc::new(open),
            ChapterMap::Broken(broken) => {
                return Err(format!(
                    "the chapter given is not open: {} at {}",
                    broken.error, broken.offset
                ));
            }
        };
    CHAPTERS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= CHAPTERS_KEPT {
            kept.remove(0);
        }
        kept.push((key, Rc::clone(&map)));
    });
    Ok(map)
}

/// The block of `map` the binding names by id.
fn block_in<'a>(map: &'a OpenChapter, value: &Value) -> Result<&'a ChapterBlock, String> {
    let id = value
        .as_str()
        .ok_or_else(|| type_error("a block id is not a string"))?;
    find_block(map, &units(id)).ok_or_else(|| format!("no block {id} in this chapter"))
}

// ---------------------------------------------------------------------------
// Notation trees and contexts

fn orig_value(orig: Option<usize>) -> Value {
    orig.map_or(Value::Null, Value::from)
}

pub fn tree_value(tree: &[NotationNode], depth: usize) -> Result<Value, String> {
    let depth = deeper(depth).map_err(thrown)?;
    let mut out = Vec::with_capacity(tree.len());
    for node in tree {
        out.push(match node {
            NotationNode::Text(v) => json!({ "t": "text", "v": units_value(v) }),
            NotationNode::Br { orig } => json!({ "t": "br", "orig": orig_value(*orig) }),
            NotationNode::Mark { t, orig, c } => json!({
                "t": t.as_str(),
                "orig": orig_value(*orig),
                "c": tree_value(c, depth)?,
            }),
            NotationNode::X { n, c } => json!({
                "t": "x",
                "n": number_value(*n),
                "c": match c {
                    Some(c) => tree_value(c, depth)?,
                    None => Value::Null,
                },
            }),
        });
    }
    Ok(Value::Array(out))
}

fn orig_of(value: Option<&Value>) -> Result<Option<usize>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| type_error("orig is not an index")),
    }
}

pub fn tree_of(value: &Value, depth: usize) -> Result<Vec<NotationNode>, String> {
    let depth = deeper(depth).map_err(thrown)?;
    list(value, "a notation tree")?
        .iter()
        .map(|node| {
            Ok(match field_text(node, "t")? {
                "text" => NotationNode::Text(units(field_text(node, "v")?)),
                "br" => NotationNode::Br {
                    orig: orig_of(node.get("orig"))?,
                },
                "b" | "i" => NotationNode::Mark {
                    t: if field_text(node, "t")? == "b" {
                        MarkName::B
                    } else {
                        MarkName::I
                    },
                    orig: orig_of(node.get("orig"))?,
                    c: tree_of(node.get("c").unwrap_or(&Value::Null), depth)?,
                },
                "x" => NotationNode::X {
                    n: field_number(node, "n")?,
                    c: match node.get("c") {
                        None | Some(Value::Null) => None,
                        Some(c) => Some(tree_of(c, depth)?),
                    },
                },
                other => return Err(type_error(format!("unknown notation node {other}"))),
            })
        })
        .collect()
}

fn mark_source_value(mark: &MarkSource) -> Value {
    json!({ "startTag": units_value(&mark.start_tag), "endTag": units_value(&mark.end_tag) })
}

pub fn context_value(context: &NotationContext) -> Value {
    json!({
        "placeholders": context.placeholders.iter().map(|p| json!({
            "n": number_value(p.n),
            "tag": p.tag,
            "empty": p.empty,
            "startTag": units_value(&p.start_tag),
            "endTag": units_value(&p.end_tag),
            "outer": units_value(&p.outer),
        })).collect::<Vec<_>>(),
        "bold": context.bold.iter().map(mark_source_value).collect::<Vec<_>>(),
        "italic": context.italic.iter().map(mark_source_value).collect::<Vec<_>>(),
        "breaks": context.breaks.iter().map(|b| units_value(b)).collect::<Vec<_>>(),
    })
}

fn mark_sources_of(value: &Value) -> Result<Vec<MarkSource>, String> {
    list(value, "the marks of a context")?
        .iter()
        .map(|m| {
            Ok(MarkSource {
                start_tag: units(field_text(m, "startTag")?),
                end_tag: units(field_text(m, "endTag")?),
            })
        })
        .collect()
}

pub fn context_of(value: &Value) -> Result<NotationContext, String> {
    let field = |key: &str| value.get(key).unwrap_or(&Value::Null);
    let mut placeholders = Vec::new();
    for p in list(field("placeholders"), "context.placeholders")? {
        placeholders.push(PlaceholderSource {
            n: field_number(p, "n")?,
            tag: field_text(p, "tag")?.to_owned(),
            empty: field_bool(p, "empty"),
            start_tag: units(field_text(p, "startTag")?),
            end_tag: units(field_text(p, "endTag")?),
            outer: units(field_text(p, "outer")?),
        });
    }
    Ok(NotationContext {
        placeholders,
        bold: mark_sources_of(field("bold"))?,
        italic: mark_sources_of(field("italic"))?,
        breaks: list(field("breaks"), "context.breaks")?
            .iter()
            .map(|b| {
                b.as_str()
                    .map(units)
                    .ok_or_else(|| type_error("a break is not a string"))
            })
            .collect::<Result<_, _>>()?,
    })
}

fn options_of(value: &Value) -> NotationOptions {
    NotationOptions {
        drop_ruby: value.get("dropRuby").and_then(Value::as_bool) == Some(true),
    }
}

/// `{ ok: true, <key>: value } | { ok: false, error }` of a notation function.
fn notation_answer(key: &'static str, result: Result<Value, NotationError>) -> Out {
    match result {
        Ok(value) => Ok(Some(object([("ok", json!(true)), (key, value)]))),
        Err(NotationError::Invalid(error)) => {
            Ok(Some(json!({ "ok": false, "error": units_value(&error) })))
        }
        Err(NotationError::Thrown(error)) => Err(thrown(error)),
    }
}

// ---------------------------------------------------------------------------
// Edits

fn edit_of(value: &Value) -> Result<BlockEdit, String> {
    let block_id = units(field_text(value, "blockId")?);
    Ok(match field_text(value, "op")? {
        "replace" => BlockEdit::Replace {
            block_id,
            text: units(field_text(value, "text")?),
            drop_ruby: value.get("dropRuby").and_then(Value::as_bool) == Some(true),
        },
        "insert_after" => BlockEdit::InsertAfter {
            block_id,
            text: units(field_text(value, "text")?),
        },
        "delete" => BlockEdit::Delete { block_id },
        "split" => BlockEdit::Split {
            block_id,
            offset: field_number(value, "offset")?,
        },
        "merge" => BlockEdit::Merge {
            block_id,
            with: if field_text(value, "with")? == "next" {
                Neighbour::Next
            } else {
                Neighbour::Previous
            },
        },
        "line_break" => BlockEdit::LineBreak {
            block_id,
            offset: field_number(value, "offset")?,
        },
        "toggle_mark" => BlockEdit::ToggleMark {
            block_id,
            mark: if field_text(value, "mark")? == "bold" {
                MarkKind::Bold
            } else {
                MarkKind::Italic
            },
            start: field_number(value, "start")?,
            end: field_number(value, "end")?,
        },
        other => return Err(type_error(format!("unknown edit op {other}"))),
    })
}

fn refusal_value(refusal: &EditRefusal) -> Value {
    json!({ "code": refusal.code.as_str(), "message": units_value(&refusal.message) })
}

/// A chapter the edit left, with its source: `null` when it is the map the binding gave.
fn changed_map(next: Option<&OpenChapter>, given: &OpenChapter) -> Value {
    match next {
        Some(next) if next != given => {
            let mut value = open_chapter_value(next);
            value["source"] = units_value(next.source());
            value
        }
        _ => Value::Null,
    }
}

// ---------------------------------------------------------------------------
// The functions

/// The answer of `name`, or `None` where it is not a chapter function.
pub fn invoke(name: &str, args: &[Value]) -> Option<Out> {
    run(name, args).transpose().map(|r| r.map(Some))
}

fn run(name: &str, args: &[Value]) -> Result<Option<Value>, String> {
    let host = PositionsHost;
    Ok(Some(match name {
        // ranges.ts
        "sortReplacements" => {
            let replacements = replacements_of(arg(args, 0))?;
            Value::Array(
                sort_replacements(&replacements)
                    .into_iter()
                    .map(replacement_value)
                    .collect(),
            )
        }
        "validateReplacements" => {
            match validate_replacements(&replacements_of(arg(args, 0))?, number(args, 1)?) {
                Some(problem) => Value::String(problem),
                None => Value::Null,
            }
        }
        "applyReplacements" => units_value(
            &apply_replacements(&text_units(args, 0)?, &replacements_of(arg(args, 1))?)
                .map_err(|error| format!("RangeError: {}", error.0))?,
        ),
        "mapOffset" => match map_offset(number(args, 0)?, &replacements_of(arg(args, 1))?) {
            Some(at) => number_value(at),
            None => Value::Null,
        },
        "composeReplacements" => replacements_value(&compose_replacements(
            &text_units(args, 0)?,
            &replacements_of(arg(args, 1))?,
            &replacements_of(arg(args, 2))?,
        )),
        // writing-mode.ts
        "isVerticalWritingMode" => json!(is_vertical_writing_mode(arg(args, 0).as_str())),
        "cssDeclaresVerticalWriting" => json!(css_declares_vertical_writing(text(args, 0)?)),
        // xml-positions.ts
        "resolveHtmlEntity" => match resolve_html_entity(&text_units(args, 0)?).map_err(thrown)? {
            Some(value) => Value::String(value),
            None => Value::Null,
        },
        "decodeCharacterData" => units_value(
            &decode_character_data(&text_units(args, 0)?, arg(args, 1).as_bool() == Some(true))
                .map_err(thrown)?,
        ),
        "parseXml" => parse_result_value(&parse_xml(&text_units(args, 0)?)),
        "checkWellFormed" => match check_well_formed(&text_units(args, 0)?) {
            Ok(()) => json!({ "ok": true }),
            Err((error, offset)) => json!({ "ok": false, "error": error, "offset": offset }),
        },
        "textRawOffset" => {
            // the document's source and doctype and the text node: all the walk reads
            let doc = XmlDocument {
                source: text_units(args, 0)?,
                elements: Vec::new(),
                root: 0,
                has_doctype: arg(args, 1).as_bool() == Some(true),
            };
            let node = arg(args, 2);
            let text = XmlText {
                start: field_number(node, "start")? as usize,
                end: field_number(node, "end")? as usize,
                value: Vec::new(),
                cdata: field_bool(node, "cdata"),
            };
            // CDATA includes the nine opening and three closing code units.
            if text.end > doc.source.len()
                || text
                    .end
                    .checked_sub(text.start)
                    .is_none_or(|len| text.cdata && len < 12)
            {
                return Err(type_error("invalid text node range"));
            }
            json!(
                text_raw_offset(&host, &doc, &text, number(args, 3)?.max(0.0) as usize)
                    .map_err(thrown)?
            )
        }
        // blocks.ts
        "isFlowingKind" => json!(is_flowing_kind(text(args, 0)?)),
        "openChapter" => {
            chapter_value(&open_chapter(&host, &text_units(args, 0)?).map_err(thrown)?)
        }
        "remapChapter" => {
            let previous = chapter_of(arg(args, 0))?;
            chapter_value(
                &remap_chapter(
                    &host,
                    &previous,
                    &text_units(args, 1)?,
                    &replacements_of(arg(args, 2))?,
                )
                .map_err(thrown)?,
            )
        }
        // notation.ts
        "escapeNotationText" => units_value(&escape_notation_text(&text_units(args, 0)?)),
        "encodeBlock" => {
            let map = chapter_of(arg(args, 0))?;
            let block = block_in(&map, arg(args, 1))?;
            let (tree, context) =
                encode_block(&map, block, options_of(arg(args, 2))).map_err(thrown)?;
            json!({ "tree": tree_value(&tree, 0)?, "context": context_value(&context) })
        }
        "serializeNotation" => {
            units_value(&serialize_notation(&tree_of(arg(args, 0), 0)?).map_err(thrown)?)
        }
        "blockNotation" => {
            let map = chapter_of(arg(args, 0))?;
            let block = block_in(&map, arg(args, 1))?;
            let notation = block_notation(&map, block, options_of(arg(args, 2))).map_err(thrown)?;
            json!({ "text": units_value(&notation.text), "context": context_value(&notation.context) })
        }
        "notationPlainText" => {
            units_value(&notation_plain_text(&tree_of(arg(args, 0), 0)?).map_err(thrown)?)
        }
        "blockPlainText" => {
            let map = chapter_of(arg(args, 0))?;
            let block = block_in(&map, arg(args, 1))?;
            units_value(&block_plain_text(&map, block).map_err(thrown)?)
        }
        "checkNotation" => {
            let result = check_notation(&text_units(args, 0)?, &context_of(arg(args, 1))?);
            return match result {
                Ok(()) => Ok(Some(json!({ "ok": true }))),
                Err(error) => notation_answer("ok", Err(error)),
            };
        }
        "notationTreeToXhtml" => units_value(
            &notation_tree_to_xhtml(&tree_of(arg(args, 0), 0)?, &context_of(arg(args, 1))?)
                .map_err(thrown)?,
        ),
        "parseBlockNotation" => {
            let result = parse_block_notation(&text_units(args, 0)?, &context_of(arg(args, 1))?);
            return notation_answer(
                "tree",
                match result {
                    Ok(tree) => Ok(tree_value(&tree, 0)?),
                    Err(error) => Err(error),
                },
            );
        }
        "notationToXhtml" => {
            let result = notation_to_xhtml(&text_units(args, 0)?, &context_of(arg(args, 1))?);
            return notation_answer("xhtml", result.map(|xhtml| units_value(&xhtml)));
        }
        "newBlockNotationToXhtml" => {
            let result = new_block_notation_to_xhtml(&text_units(args, 0)?);
            return notation_answer("xhtml", result.map(|xhtml| units_value(&xhtml)));
        }
        // marks.ts
        "toggleMarkInTree" => {
            let mark = match text(args, 1)? {
                "b" => MarkName::B,
                "i" => MarkName::I,
                other => return Err(type_error(format!("unknown mark {other}"))),
            };
            match toggle_mark_in_tree(
                &tree_of(arg(args, 0), 0)?,
                mark,
                number(args, 2)?,
                number(args, 3)?,
            )
            .map_err(thrown)?
            {
                Some(tree) => tree_value(&tree, 0)?,
                None => Value::Null,
            }
        }
        // edits.ts
        "blockEditReplacements" => {
            let map = chapter_of(arg(args, 0))?;
            match block_edit_replacements(&host, &map, &edit_of(arg(args, 1))?) {
                Ok(replacements) => {
                    json!({ "ok": true, "replacements": replacements_value(&replacements) })
                }
                Err(EditFailure::Refused(refusal)) => {
                    json!({ "ok": false, "refusal": refusal_value(&refusal) })
                }
                Err(EditFailure::Thrown(error)) => return Err(thrown(error)),
            }
        }
        "applyBlockEdit" => {
            let map = chapter_of(arg(args, 0))?;
            match apply_block_edit(&host, &map, &edit_of(arg(args, 1))?) {
                Ok(applied) => json!({
                    "ok": true,
                    "map": changed_map(applied.map.as_ref(), &map),
                    "replacements": replacements_value(&applied.replacements),
                    "created": applied.created,
                }),
                Err(EditFailure::Refused(refusal)) => {
                    json!({ "ok": false, "refusal": refusal_value(&refusal) })
                }
                Err(EditFailure::Thrown(error)) => return Err(thrown(error)),
            }
        }
        "applyBlockEdits" => {
            let map = chapter_of(arg(args, 0))?;
            let edits = list(arg(args, 1), "the edits")?
                .iter()
                .map(edit_of)
                .collect::<Result<Vec<_>, _>>()?;
            match apply_block_edits(&host, &map, &edits).map_err(thrown)? {
                EditsResult::Applied {
                    map: next,
                    replacements,
                    created,
                } => json!({
                    "ok": true,
                    "map": changed_map(Some(&next), &map),
                    "replacements": replacements_value(&replacements),
                    "created": created,
                }),
                EditsResult::Refused { index, refusal } => {
                    json!({ "ok": false, "index": index, "refusal": refusal_value(&refusal) })
                }
            }
        }
        // save.ts
        "formatModifiedTimestamp" => {
            Value::String(format_modified_timestamp(number(args, 0)?).map_err(thrown)?)
        }
        "maskUndefinedEntities" => units_value(&mask_undefined_entities(&text_units(args, 0)?)),
        "modifiedReplacements" => {
            match modified_replacements(&text_units(args, 0)?, text(args, 1)?) {
                Some(replacements) => replacements_value(&replacements),
                None => Value::Null,
            }
        }
        // text.ts
        "extractChapterText" => {
            Value::String(extract_chapter_text(text(args, 0)?).map_err(thrown)?)
        }
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_cdata_returns_an_error() {
        let args = [
            json!("ab"),
            json!(false),
            json!({"start":0, "end":2, "cdata":true}),
            json!(1),
        ];
        assert!(run("textRawOffset", &args).is_err());
    }

    #[test]
    fn matching_hashes_do_not_alias_different_chapter_references() {
        let key = json!({"source":"<p>A</p>", "ids":[[0,"a"]], "nextId":2});
        let expected = chapter_of(&key).unwrap();
        for other in [
            json!({"source":"<p>B</p>", "ids":[[0,"a"]], "nextId":2}),
            json!({"source":"<p>A</p>", "ids":[[0,"b"]], "nextId":2}),
            json!({"source":"<p>A</p>", "ids":[[0,"a"]], "nextId":3}),
        ] {
            chapter_of(&other).unwrap();
            // Simulate a collision by giving the other entry the first one's hash.
            CHAPTERS.with(|kept| {
                let mut kept = kept.borrow_mut();
                let hash = kept.remove(0).0;
                kept[0].0 = hash;
            });
            assert_eq!(chapter_of(&key).unwrap(), expected);
            CHAPTERS.with(|kept| {
                kept.borrow_mut().remove(0);
            });
        }
    }
}
