//! Excel threaded comments, persons and legacy comment mirrors.
use std::collections::{HashMap, HashSet};

use super::super::{
    state::resolve_rel_target,
    xml::{
        EMPTY_RELS, JsonExt, XML_DECL, decode_xlsx_escapes, escape_quot, find_cap, find_span,
        is_match, parse_rels, regex, replace_matches, splice,
    },
};
use super::{Legacy, PackageEditor, append_rel, note_ref, sheets};
use serde_json::Value;

pub(super) const REL_TYPE: &str =
    "http://schemas.microsoft.com/office/2017/10/relationships/threadedComment";
const PERSON_REL: &str = "http://schemas.microsoft.com/office/2017/10/relationships/person";
const THREAD_CONTENT: &str = "application/vnd.ms-excel.threadedcomments+xml";
const PERSON_CONTENT: &str = "application/vnd.ms-excel.person+xml";
const NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const PERSON_PATH: &str = "xl/persons/person.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const NOTICE: &str = "[Threaded comment]\n\nYour version of Excel allows you to read this threaded comment; however, any edits to it will get removed if the file is opened in a newer version of Excel. Learn more: https://go.microsoft.com/fwlink/?linkid=870924\n\nComment:\n    ";

pub(super) struct SyncResult {
    pub legacy: HashMap<String, Legacy>,
    pub part_removed: bool,
    pub part_path: Option<String>,
    pub rels_xml: String,
}

#[derive(Clone)]
struct Entry {
    raw: String,
    id: String,
    person: String,
    dt: String,
    done: bool,
    parent: Option<String>,
    text: String,
}

struct Persons {
    path: String,
    exists: bool,
    xml: String,
    ids: HashSet<String>,
}

fn unescape(text: &str) -> Result<String, String> {
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    let convert = |text: &str, pattern: &str, radix| -> Result<String, String> {
        replace_matches(text, pattern, |_, g| {
            let code = u32::from_str_radix(g[0].unwrap_or(""), radix).map_err(|e| e.to_string())?;
            char::from_u32(code)
                .map(|ch| ch.to_string())
                .ok_or_else(|| "invalid XML character reference".to_owned())
        })
    };
    let text = convert(&text, r"&#(\d+);", 10)?;
    Ok(convert(&text, r"&#x([0-9a-fA-F]+);", 16)?.replace("&amp;", "&"))
}
fn attr(tag: &str, name: &str) -> Result<Option<String>, String> {
    find_cap(
        tag,
        &format!(r#"\s{}="([^"]*)""#, jscompat::regex_escape(name)),
        1,
    )?
    .as_deref()
    .map(unescape)
    .transpose()
}
pub(super) fn legacy_comments(xml: &str) -> Result<HashMap<String, Legacy>, String> {
    let mut authors = Vec::new();
    for m in regex(r"<author>([\s\S]*?)</author>")?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        authors.push(decode_xlsx_escapes(&unescape(m.get(1).unwrap_or(""))?));
    }
    let mut result = HashMap::new();
    for m in regex(r"<comment\b([^>]*)>([\s\S]*?)</comment>")?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        let a = m.get(1).unwrap_or("");
        let Some(reference) = attr(a, "ref")? else {
            continue;
        };
        let author_id = attr(a, "authorId")?
            .map(|v| jscompat::to_number(&v))
            .unwrap_or(-1.0);
        let author = if author_id >= 0.0 && author_id.fract() == 0.0 {
            authors.get(author_id as usize).cloned().unwrap_or_default()
        } else {
            String::new()
        };
        let mut text = String::new();
        for t in regex(r"<t\b[^>]*>([\s\S]*?)</t>")?.try_find_iter(m.get(2).unwrap_or("")) {
            let t = t.map_err(|e| e.to_string())?;
            text.push_str(&decode_xlsx_escapes(&unescape(t.get(1).unwrap_or(""))?));
        }
        result.insert(reference, Legacy { author, text });
    }
    Ok(result)
}
fn threads(xml: &str) -> Result<Vec<(String, Vec<Entry>)>, String> {
    let mut result: Vec<(String, Vec<Entry>)> = Vec::new();
    for m in
        regex(r"<threadedComment\b([^>]*)(?:/>|>([\s\S]*?)</threadedComment>)")?.try_find_iter(xml)
    {
        let m = m.map_err(|e| e.to_string())?;
        let a = m.get(1).unwrap_or("");
        let Some(reference) = attr(a, "ref")? else {
            continue;
        };
        let body = m.get(2).unwrap_or("");
        let text = find_cap(body, r"<text\b[^>]*>([\s\S]*?)</text>", 1)?
            .as_deref()
            .map(unescape)
            .transpose()?
            .unwrap_or_default();
        let entry = Entry {
            raw: m.as_str().into(),
            id: attr(a, "id")?.unwrap_or_default(),
            person: attr(a, "personId")?.unwrap_or_default(),
            dt: attr(a, "dT")?.unwrap_or_default(),
            done: attr(a, "done")?.as_deref() == Some("1"),
            parent: attr(a, "parentId")?,
            text,
        };
        if let Some((_, items)) = result.iter_mut().find(|(key, _)| key == &reference) {
            items.push(entry);
        } else {
            result.push((reference, vec![entry]));
        }
    }
    Ok(result)
}
fn mirror(text: &str, replies: &[Value]) -> String {
    let mut out = format!("{NOTICE}{text}");
    for reply in replies {
        out.push_str("\nReply:\n    ");
        out.push_str(reply.str_or("text"));
    }
    out
}
fn entry_xml(
    reference: &str,
    id: &str,
    person: &str,
    dt: &str,
    text: &str,
    parent: Option<&str>,
    done: bool,
) -> String {
    format!(
        "<threadedComment ref=\"{}\" dT=\"{}\" personId=\"{}\" id=\"{}\"{}{}><text>{}</text></threadedComment>",
        escape_quot(reference),
        escape_quot(dt),
        escape_quot(person),
        escape_quot(id),
        parent
            .map(|p| format!(" parentId=\"{}\"", escape_quot(p)))
            .unwrap_or_default(),
        if done { " done=\"1\"" } else { "" },
        escape_quot(text)
    )
}
fn same_thread(entries: &[Entry], note: &Value, thread: &Value) -> bool {
    let Some(root) = entries.iter().position(|v| v.parent.is_none()) else {
        return false;
    };
    let r = &entries[root];
    let replies = thread.arr_or_empty("replies");
    if r.id != thread.str_or("id")
        || r.person != thread.str_or("personId")
        || r.dt != thread.str_or("dT")
        || r.done != thread.is_true("done")
        || r.text != note.str_or("text")
        || entries.len() != replies.len() + 1
    {
        return false;
    }
    entries
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != root)
        .zip(replies)
        .all(|((_, entry), reply)| {
            entry.id == reply.str_or("id")
                && entry.person == reply.str_or("personId")
                && entry.dt == reply.str_or("dT")
                && entry.text == reply.str_or("text")
                && entry.parent.as_deref() == Some(thread.str_or("id"))
        })
}
fn persons(pkg: &mut PackageEditor<'_>) -> Result<Persons, String> {
    let mut path = PERSON_PATH.to_owned();
    if let Some(rels) = pkg.read_optional(WORKBOOK_RELS)?
        && let Some(r) = parse_rels(&rels)?
            .into_iter()
            .find(|r| r.kind == PERSON_REL && !r.target.is_empty())
    {
        path = resolve_rel_target("xl/workbook.xml", &r.target)?;
    }
    let Some(xml_arc) = pkg.read_optional(&path)? else {
        return Ok(Persons {
            path: PERSON_PATH.into(),
            exists: false,
            xml: format!("{XML_DECL}<personList xmlns=\"{NS}\"></personList>"),
            ids: HashSet::new(),
        });
    };
    let xml = xml_arc.as_ref().clone();
    let mut ids = HashSet::new();
    for m in regex(r"<person\b([^>]*)/?>")?.try_find_iter(&xml) {
        let m = m.map_err(|e| e.to_string())?;
        if let Some(id) = attr(m.get(1).unwrap_or(""), "id")? {
            ids.insert(id);
        }
    }
    Ok(Persons {
        path,
        exists: true,
        xml,
        ids,
    })
}
fn ensure_person(persons: &mut Persons, id: &str, author: &str) -> bool {
    if !persons.ids.insert(id.to_owned()) {
        return false;
    }
    let name = escape_quot(author);
    persons.xml = persons.xml.replacen(
        "</personList>",
        &format!(
            "<person displayName=\"{name}\" id=\"{}\" userId=\"{name}\" providerId=\"None\"/></personList>",
            escape_quot(id)
        ),
        1,
    );
    true
}
fn save_persons(
    pkg: &mut PackageEditor<'_>,
    persons: Persons,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if persons.exists {
        return pkg.write_touched(&persons.path, persons.xml, touched);
    }
    pkg.add_touched(&persons.path, persons.xml, touched);
    let existing = pkg.read_optional(WORKBOOK_RELS)?;
    let rels = existing.as_deref().map_or(EMPTY_RELS, String::as_str);
    let updated = append_rel(
        rels,
        &sheets::next_free_relationship_id(rels),
        PERSON_REL,
        "persons/person.xml",
    );
    pkg.upsert_touched(WORKBOOK_RELS, updated, existing.is_some(), touched)?;
    pkg.ensure_override(&persons.path, PERSON_CONTENT, touched)
}
fn write_thread(
    reference: &str,
    note: &Value,
    thread: &Value,
    people: &mut Persons,
    changed: &mut bool,
    legacy: &mut HashMap<String, Legacy>,
    written: &mut HashSet<String>,
) -> String {
    let id = thread.str_or("id");
    *changed |= ensure_person(people, thread.str_or("personId"), thread.str_or("author"));
    let replies = thread.arr_or_empty("replies");
    for reply in replies {
        *changed |= ensure_person(people, reply.str_or("personId"), reply.str_or("author"));
    }
    legacy.insert(
        reference.into(),
        Legacy {
            author: format!("tc={id}"),
            text: mirror(note.str_or("text"), replies),
        },
    );
    written.insert(reference.into());
    let mut xml = entry_xml(
        reference,
        id,
        thread.str_or("personId"),
        thread.str_or("dT"),
        note.str_or("text"),
        None,
        thread.is_true("done"),
    );
    for reply in replies {
        xml.push_str(&entry_xml(
            reference,
            reply.str_or("id"),
            reply.str_or("personId"),
            reply.str_or("dT"),
            reply.str_or("text"),
            Some(id),
            false,
        ));
    }
    xml
}
fn replace_text(raw: &str, text: &str) -> Result<String, String> {
    let tag = format!("<text>{}</text>", escape_quot(text));
    if let Some((a, b)) = find_span(raw, r"<text\b[^>]*>[\s\S]*?</text>")? {
        return Ok(splice(raw, a, b, &tag));
    }
    if let Some(prefix) = raw.strip_suffix("/>") {
        return Ok(format!("{prefix}>{tag}</threadedComment>"));
    }
    Ok(raw.replacen("</threadedComment>", &format!("{tag}</threadedComment>"), 1))
}

pub(super) fn sync(
    pkg: &mut PackageEditor<'_>,
    worksheet_path: &str,
    rels_xml: &str,
    notes: &[Value],
    existing_comments: Option<&str>,
    touched: &mut HashSet<String>,
) -> Result<SyncResult, String> {
    let mut path = parse_rels(rels_xml)?
        .into_iter()
        .find(|r| r.kind == REL_TYPE && !r.target.is_empty())
        .map(|r| resolve_rel_target(worksheet_path, &r.target))
        .transpose()?;
    if path.as_ref().is_some_and(|p| !pkg.has(p).unwrap_or(false)) {
        path = None;
    }
    let mut ordered: Vec<(String, &Value)> = Vec::new();
    for note in notes {
        let reference = note_ref(note)?;
        if let Some((_, value)) = ordered.iter_mut().find(|(key, _)| key == &reference) {
            *value = note;
        } else {
            ordered.push((reference, note));
        }
    }
    let done = |legacy, part_removed, part_path, rels_xml| {
        Ok(SyncResult {
            legacy,
            part_removed,
            part_path,
            rels_xml,
        })
    };
    let structured = ordered.iter().any(|(_, n)| n.non_null("thread").is_some());
    if path.is_none() && !structured {
        return done(HashMap::new(), false, path, rels_xml.into());
    }
    let xml = path.as_ref().map(|p| pkg.read_text(p)).transpose()?;
    let all = xml
        .as_deref()
        .map(String::as_str)
        .map(threads)
        .transpose()?
        .unwrap_or_default();
    let old = existing_comments
        .map(legacy_comments)
        .transpose()?
        .unwrap_or_default();
    let mut people = persons(pkg)?;
    let (mut changed, mut legacy, mut written) = (false, HashMap::new(), HashSet::new());
    let mut updated = xml.as_ref().map_or_else(
        || format!("{XML_DECL}<ThreadedComments xmlns=\"{NS}\"></ThreadedComments>"),
        |v| v.as_ref().clone(),
    );
    for (reference, entries) in &all {
        let note = ordered
            .iter()
            .find(|(key, _)| key == reference)
            .map(|(_, n)| *n);
        let root_index = entries
            .iter()
            .position(|entry| entry.parent.is_none())
            .unwrap_or(0);
        let root = &entries[root_index];
        if note.is_none()
            || note
                .and_then(|n| n.get("thread"))
                .is_some_and(Value::is_null)
        {
            for entry in entries {
                updated = updated.replacen(&entry.raw, "", 1);
            }
            continue;
        }
        let note = note.expect("note exists");
        let prior = old.get(reference);
        if let Some(thread) = note.get("thread") {
            if same_thread(entries, note, thread) {
                legacy.insert(
                    reference.clone(),
                    prior.cloned().unwrap_or_else(|| Legacy {
                        author: format!("tc={}", root.id),
                        text: mirror(note.str_or("text"), thread.arr_or_empty("replies")),
                    }),
                );
                written.insert(reference.clone());
                continue;
            }
            for (i, entry) in entries.iter().enumerate() {
                if i != root_index {
                    updated = updated.replacen(&entry.raw, "", 1);
                }
            }
            let replacement = write_thread(
                reference,
                note,
                thread,
                &mut people,
                &mut changed,
                &mut legacy,
                &mut written,
            );
            updated = updated.replacen(&root.raw, &replacement, 1);
            continue;
        }
        let displayed = entries
            .iter()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        if let Some(prior) = prior
            && (note.str_or("text") == displayed || prior.text == note.str_or("text"))
        {
            legacy.insert(reference.clone(), prior.clone());
            continue;
        }
        if !people.ids.contains(&root.person) {
            for entry in entries {
                updated = updated.replacen(&entry.raw, "", 1);
            }
            continue;
        }
        for (i, entry) in entries.iter().enumerate() {
            let replacement = if i == root_index {
                replace_text(&entry.raw, note.str_or("text"))?
            } else {
                String::new()
            };
            updated = updated.replacen(&entry.raw, &replacement, 1);
        }
        legacy.insert(
            reference.clone(),
            Legacy {
                author: format!("tc={}", root.id),
                text: format!("{NOTICE}{}", note.str_or("text")),
            },
        );
    }
    let mut additions = String::new();
    for (reference, note) in &ordered {
        if !written.contains(reference)
            && let Some(thread) = note.non_null("thread")
        {
            additions.push_str(&write_thread(
                reference,
                note,
                thread,
                &mut people,
                &mut changed,
                &mut legacy,
                &mut written,
            ));
        }
    }
    if !additions.is_empty() {
        updated = updated.replacen(
            "</ThreadedComments>",
            &format!("{additions}</ThreadedComments>"),
            1,
        );
    }
    if changed {
        save_persons(pkg, people, touched)?;
    }
    let mut rels = rels_xml.to_owned();
    if xml.as_ref().is_some_and(|xml| **xml == updated) {
        return done(legacy, false, path, rels);
    }
    if !is_match(&updated, r"<threadedComment\b")? {
        if let Some(p) = &path {
            pkg.remove_touched(p, touched);
        }
        return done(legacy, path.is_some(), path, rels);
    }
    if let Some(p) = &path {
        pkg.write_touched(p, updated, touched)?;
    } else {
        let p = pkg.allocate_free_path(
            "xl/threadedComments/threadedComment",
            ".xml",
            "No free part name for the threaded comments part.",
        )?;
        pkg.add_touched(&p, updated, touched);
        rels = append_rel(
            &rels,
            &sheets::next_free_relationship_id(&rels),
            REL_TYPE,
            &format!("../{}", p.strip_prefix("xl/").unwrap_or(&p)),
        );
        pkg.ensure_override(&p, THREAD_CONTENT, touched)?;
        path = Some(p);
    }
    done(legacy, false, path, rels)
}

#[cfg(test)]
mod tests {
    use super::super::super::package::MemSource;
    use super::*;
    use serde_json::json;
    const CONTENT_TYPES: &str = "[Content_Types].xml";

    const PART: &str = "xl/threadedComments/threadedComment1.xml";
    fn note() -> Value {
        json!({"row":0,"column":0,"author":"Alice","text":"Root & text","thread":{
            "id":"root","personId":"alice","author":"Alice","dT":"2026-01-01T00:00:00Z","done":false,
            "replies":[{"id":"reply","personId":"bob","author":"Bob","dT":"2026-01-02T00:00:00Z","text":"Hello"}]
        }})
    }
    fn run_sync<T>(
        extra: &[(&str, &str)],
        with_rel: bool,
        notes: &[Value],
        old: Option<&str>,
        check: impl FnOnce(SyncResult, &mut PackageEditor<'_>, &HashSet<String>) -> T,
    ) -> T {
        let mut entries = vec![(CONTENT_TYPES, "<Types></Types>")];
        entries.extend_from_slice(extra);
        let mut source = MemSource::new(entries);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        let rels = if with_rel {
            format!(
                "<Relationships><Relationship Type=\"{REL_TYPE}\" Target=\"../threadedComments/threadedComment1.xml\"/></Relationships>"
            )
        } else {
            "<Relationships></Relationships>".into()
        };
        let res = sync(
            &mut pkg,
            "xl/worksheets/sheet1.xml",
            &rels,
            notes,
            old,
            &mut touched,
        )
        .unwrap();
        check(res, &mut pkg, &touched)
    }

    #[test]
    fn new_thread_writes_persons_relationships_and_legacy_mirror() {
        run_sync(&[], false, &[note()], None, |result, pkg, _| {
            let part = result.part_path.unwrap();
            let xml = pkg.read_text(&part).unwrap();
            assert!(xml.contains("Root &amp; text"));
            assert!(xml.contains("parentId=\"root\""));
            assert!(result.rels_xml.contains(REL_TYPE));
            assert!(
                pkg.read_text(PERSON_PATH)
                    .unwrap()
                    .contains("displayName=\"Bob\"")
            );
            assert!(
                pkg.read_text(CONTENT_TYPES)
                    .unwrap()
                    .contains(THREAD_CONTENT)
            );
            let legacy = result.legacy.get("A1").unwrap();
            assert_eq!(legacy.author, "tc=root");
            assert!(legacy.text.ends_with("Root & text\nReply:\n    Hello"));
        });
    }

    #[test]
    fn untouched_thread_keeps_xml_and_original_mirror() {
        let thread = "<ThreadedComments><threadedComment ref=\"A1\" dT=\"2026-01-01T00:00:00Z\" personId=\"alice\" id=\"root\"><text>Root &amp; text</text></threadedComment><threadedComment ref=\"A1\" dT=\"2026-01-02T00:00:00Z\" personId=\"bob\" id=\"reply\" parentId=\"root\"><text>Hello</text></threadedComment></ThreadedComments>";
        let old = "<comments><authors><author>tc=root</author></authors><commentList><comment ref=\"A1\" authorId=\"0\"><text><t>custom mirror</t></text></comment></commentList></comments>";
        run_sync(
            &[(PART, thread)],
            true,
            &[note()],
            Some(old),
            |result, pkg, touched| {
                assert_eq!(&**pkg.read_text(PART).unwrap(), thread);
                assert!(!touched.contains(PART));
                assert_eq!(result.legacy["A1"].text, "custom mirror");
            },
        );
    }

    #[test]
    fn explicit_plain_note_removes_thread_part() {
        let thread = "<ThreadedComments><threadedComment ref=\"A1\" id=\"root\" personId=\"alice\"><text>Root</text></threadedComment></ThreadedComments>";
        run_sync(
            &[(PART, thread)],
            true,
            &[json!({"row":0,"column":0,"text":"note","thread":null})],
            None,
            |result, pkg, _| {
                assert!(result.part_removed);
                assert!(!pkg.has(PART).unwrap());
                assert!(result.legacy.is_empty());
            },
        );
    }

    #[test]
    fn legacy_edit_folds_replies_into_root_when_person_is_known() {
        let thread = "<ThreadedComments><threadedComment ref=\"A1\" id=\"root\" personId=\"alice\"><text>before</text></threadedComment><threadedComment ref=\"A1\" id=\"reply\" personId=\"alice\" parentId=\"root\"><text>reply</text></threadedComment></ThreadedComments>";
        run_sync(
            &[
                (PART, thread),
                (
                    PERSON_PATH,
                    "<personList><person id=\"alice\"/></personList>",
                ),
            ],
            true,
            &[json!({"row":0,"column":0,"text":"new & value"})],
            None,
            |result, pkg, _| {
                let updated = pkg.read_text(PART).unwrap();
                assert!(updated.contains("<text>new &amp; value</text>"));
                assert!(!updated.contains("id=\"reply\""));
                assert!(result.legacy["A1"].text.ends_with("new & value"));
            },
        );
    }
}
