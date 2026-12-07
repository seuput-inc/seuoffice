//! Worksheet naming rules shared by sheet management and formula rewriting.
use super::cells::{decode_xml, xml_text};
use super::package::PackageEditor;
use super::state::{PlannerState, SheetAllocation, resolve_rel_target, resolve_worksheet_path};
use super::style_entries::{Element, children};
use super::styles::{attr, esc};
use super::xml::{JsonExt, apply_patches, regex, regex_flags, span_in, splice};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) fn validate_sheet_name(name: &str) -> Result<(), String> {
    let length = name.encode_utf16().count();
    if length == 0 || length > 31 {
        return Err(format!(
            "Sheet name \"{name}\" must be 1-31 characters long."
        ));
    }
    if name
        .chars()
        .any(|c| matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
    {
        return Err(format!(
            "Sheet name \"{name}\" contains a forbidden character (\\ / ? * [ ] :)."
        ));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(format!(
            "Sheet name \"{name}\" cannot start or end with an apostrophe."
        ));
    }
    Ok(())
}

pub(super) fn format_sheet_qualifier(name: &str) -> String {
    let bytes = name.as_bytes();
    let identifier = bytes
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'_' | b'.'));
    let letters = bytes.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let cell = (1..=3).contains(&letters)
        && letters < bytes.len()
        && bytes[letters..].iter().all(u8::is_ascii_digit);
    let upper = name.to_ascii_uppercase();
    let r1c1 = upper
        .strip_prefix('R')
        .and_then(|s| s[s.bytes().take_while(u8::is_ascii_digit).count()..].strip_prefix('C'))
        .is_some_and(|s| s.bytes().all(|c| c.is_ascii_digit()));
    if !identifier || cell || matches!(upper.as_str(), "TRUE" | "FALSE") || r1c1 {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_owned()
    }
}

pub(super) fn next_free_relationship_id(xml: &str) -> String {
    let mut used = HashSet::new();
    if let Some(root) = children(xml).into_iter().next() {
        for rel in children(root.inner) {
            if let Some(id) = attr(rel.xml, "Id") {
                used.insert(id.to_owned());
            }
        }
    }
    (1usize..)
        .map(|n| format!("rId{n}"))
        .find(|id| !used.contains(id))
        .unwrap()
}

pub(super) const REFERENCE: &str = concat!(
    "(^|[^\\p{L}\\p{N}_.$'!:])",
    "(?:('(?:[^']|'')+'|[\\p{L}_][\\p{L}\\p{N}_.]*)!)?",
    "(\\$?[A-Z]{1,3}\\$?[0-9]+(?::\\$?[A-Z]{1,3}\\$?[0-9]+)?",
    "|\\$?[A-Z]{1,3}:\\$?[A-Z]{1,3}|\\$?[0-9]+:\\$?[0-9]+)",
    "(?![0-9\\p{L}_(])"
);

pub(super) fn qualifier_matches(qualifier: &str, name: &str) -> bool {
    let unquoted = qualifier
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .map(|s| s.replace("''", "'"))
        .unwrap_or_else(|| qualifier.to_owned());
    unquoted.to_lowercase() == name.to_lowercase()
}

pub(super) fn rename_sheet_in_formula(
    formula: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, String> {
    let re = regex_flags(REFERENCE, "gu")?;
    let mut result = String::new();
    for (index, part) in formula.split('"').enumerate() {
        if index != 0 {
            result.push('"');
        }
        if index % 2 == 1 {
            result.push_str(part);
            continue;
        }
        let rewritten = re
            .try_replace_all(part, |m| {
                if m.get(2).is_some_and(|q| qualifier_matches(q, old_name)) {
                    format!(
                        "{}{}!{}",
                        m.get(1).unwrap_or(""),
                        format_sheet_qualifier(new_name),
                        m.get(3).unwrap_or("")
                    )
                } else {
                    m.as_str().to_owned()
                }
            })
            .map_err(|e| e.to_string())?;
        result.push_str(&rewritten);
    }
    Ok(result)
}

pub(super) fn formula_references_sheet(formula: &str, name: &str) -> Result<bool, String> {
    let re = regex_flags(REFERENCE, "gu")?;
    for (index, part) in formula.split('"').enumerate() {
        if index % 2 == 1 {
            continue;
        }
        for hit in re.try_find_iter(part) {
            if hit
                .map_err(|e| e.to_string())?
                .get(2)
                .is_some_and(|q| qualifier_matches(q, name))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn descendants<'a>(xml: &'a str, found: &mut Vec<Element<'a>>) {
    for element in children(xml) {
        found.push(element);
        if !element.inner.is_empty() {
            descendants(element.inner, found);
        }
    }
}

fn all_descendants(xml: &str) -> Vec<Element<'_>> {
    let mut found = Vec::new();
    descendants(xml, &mut found);
    found
}

pub(super) fn element_text(inner: &str) -> String {
    let (mut result, mut cursor) = (String::new(), 0);
    while let Some(rel) = inner[cursor..].find('<') {
        let at = cursor + rel;
        result.push_str(&decode_xml(&inner[cursor..at]));
        if inner[at..].starts_with("<![CDATA[") {
            let Some(end) = inner[at + 9..].find("]]>") else {
                return result;
            };
            result.push_str(&inner[at + 9..at + 9 + end]);
            cursor = at + 9 + end + 3;
        } else if inner[at..].starts_with("<!--") {
            let Some(end) = inner[at + 4..].find("-->") else {
                return result;
            };
            cursor = at + 4 + end + 3;
        } else {
            let Some(end) = inner[at..].find('>') else {
                return result;
            };
            cursor = at + end + 1;
        }
    }
    result.push_str(&decode_xml(&inner[cursor..]));
    result
}

fn split_location(location: &str) -> Option<(&str, &str)> {
    if !location.starts_with('\'') {
        return location.split_once('!');
    }
    let bytes = location.as_bytes();
    let mut at = 1;
    while at < bytes.len() {
        if bytes[at] == b'\'' {
            if bytes.get(at + 1) == Some(&b'\'') {
                at += 2;
                continue;
            }
            return (bytes.get(at + 1) == Some(&b'!'))
                .then(|| (&location[..=at], &location[at + 2..]));
        }
        at += 1;
    }
    None
}

pub(super) fn rename_sheet_references(
    xml: &str,
    old_name: &str,
    new_name: &str,
    chart: bool,
) -> Result<String, String> {
    let mut replacements = Vec::new();
    for element in all_descendants(xml) {
        let local = element.name.rsplit(':').next().unwrap_or(element.name);
        let formula = if chart {
            element.name == "c:f"
        } else {
            matches!(
                local,
                "f" | "formula" | "formula1" | "formula2" | "definedName"
            )
        };
        if formula && !element.inner.is_empty() {
            let text = element_text(element.inner);
            let renamed = rename_sheet_in_formula(&text, old_name, new_name)?;
            if renamed != text {
                let (s, e) = span_in(xml, element.inner);
                replacements.push((s, e, xml_text(&renamed)));
            }
        }
        if !chart
            && local == "hyperlink"
            && let Some(location) = attr(element.xml, "location")
        {
            let location = decode_xml(location);
            if let Some((qualifier, target)) = split_location(&location)
                && qualifier_matches(qualifier, old_name)
            {
                let updated = set_attribute(
                    element.xml,
                    "location",
                    Some(&format!("{}!{target}", format_sheet_qualifier(new_name))),
                );
                let (s, e) = span_in(xml, element.xml);
                replacements.push((s, e, updated));
            }
        }
    }
    Ok(apply_patches(xml, replacements))
}

pub(super) fn set_attribute(xml: &str, name: &str, value: Option<&str>) -> String {
    let bytes = xml.as_bytes();
    let mut at = xml.find(char::is_whitespace).unwrap_or(xml.len());
    while at < bytes.len() && bytes[at] != b'>' {
        let whitespace = at;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() || matches!(bytes[at], b'/' | b'>') {
            break;
        }
        let start = at;
        while at < bytes.len()
            && !bytes[at].is_ascii_whitespace()
            && !matches!(bytes[at], b'=' | b'/' | b'>')
        {
            at += 1;
        }
        if start == at {
            at += 1;
            continue;
        }
        let key = &xml[start..at];
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let Some(&quote) = bytes.get(at) else { break };
        if !matches!(quote, b'\'' | b'"') {
            break;
        }
        at += 1;
        while at < bytes.len() && bytes[at] != quote {
            at += 1;
        }
        if at == bytes.len() {
            break;
        }
        at += 1;
        if key == name {
            let replacement = value
                .map(|v| format!("{name}=\"{}\"", esc(v)))
                .unwrap_or_default();
            let begin = if value.is_none() { whitespace } else { start };
            return splice(xml, begin, at, &replacement);
        }
    }
    if let Some(value) = value {
        let end = xml
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(xml.len());
        format!("{} {name}=\"{}\"{}", &xml[..end], esc(value), &xml[end..])
    } else {
        xml.to_owned()
    }
}

fn name_is(name: &str, expected: &str) -> bool {
    name.rsplit(':').next() == Some(expected)
}

fn parse_sheet_ops<'a>(
    plan: &'a Value,
    original: &HashSet<&str>,
    additions: &[SheetAllocation],
    require_arrays: bool,
) -> Result<(HashMap<&'a str, &'a str>, HashSet<&'a str>), String> {
    let renames = if require_arrays {
        plan.req_arr("renames", "Invalid sheet renames.")?
    } else {
        plan.arr_f("renames").unwrap_or(&[])
    };
    let removals = if require_arrays {
        plan.req_arr("removals", "Invalid sheet removals.")?
    } else {
        plan.arr_f("removals").unwrap_or(&[])
    };
    let mut rename_map = HashMap::new();
    for rename in renames {
        let name = rename.req_str("sheetName", "Invalid sheet rename.")?;
        let next = rename.req_str("newName", "Invalid sheet rename.")?;
        validate_sheet_name(next)?;
        if !original.contains(name) {
            return Err(format!("Sheet \"{name}\" was not found in the workbook."));
        }
        rename_map.insert(name, next);
    }
    for addition in additions {
        validate_sheet_name(&addition.name)?;
    }
    let mut removed = HashSet::new();
    for value in removals {
        let name = value.as_str().ok_or("Invalid sheet removal.")?;
        if !original.contains(name) {
            return Err(format!("Sheet \"{name}\" was not found in the workbook."));
        }
        if rename_map.contains_key(name) {
            return Err(format!(
                "Sheet \"{name}\" cannot be renamed and removed in one save."
            ));
        }
        removed.insert(name);
    }
    Ok((rename_map, removed))
}

pub(super) fn apply_sheet_plan_to_workbook(
    workbook: &str,
    plan: &Value,
    additions: &[SheetAllocation],
) -> Result<String, String> {
    let root = children(workbook)
        .into_iter()
        .next()
        .ok_or("The workbook has no sheets element.")?;
    let sheets = children(root.inner)
        .into_iter()
        .find(|e| name_is(e.name, "sheets"))
        .ok_or("The workbook has no sheets element.")?;
    let existing: Vec<_> = children(sheets.inner)
        .into_iter()
        .filter(|e| name_is(e.name, "sheet"))
        .filter_map(|e| {
            let name = attr(e.xml, "name")?;
            let hidden = matches!(attr(e.xml, "state"), Some("hidden" | "veryHidden"));
            Some((decode_xml(name), e.xml.to_owned(), hidden))
        })
        .collect();
    let original: Vec<_> = existing.iter().map(|(n, _, _)| n.clone()).collect();
    let orig_set: HashSet<&str> = original.iter().map(String::as_str).collect();
    let (renames, removed) = parse_sheet_ops(plan, &orig_set, additions, false)?;
    let mut final_sheets: HashMap<String, (String, bool)> = HashMap::new();
    for (name, xml, hidden) in existing {
        if removed.contains(name.as_str()) {
            continue;
        }
        let final_name = renames.get(name.as_str()).copied().unwrap_or(&name);
        let xml = if final_name == name {
            xml
        } else {
            set_attribute(&xml, "name", Some(final_name))
        };
        if final_sheets
            .insert(final_name.to_owned(), (xml, hidden))
            .is_some()
        {
            return Err("Two sheets would end up with the same name — aborted.".into());
        }
    }
    for addition in additions {
        let xml = format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"{}\"/>",
            esc(&addition.name),
            addition.sheet_id,
            esc(&addition.relationship_id)
        );
        if final_sheets
            .insert(addition.name.clone(), (xml, false))
            .is_some()
        {
            return Err("Two sheets would end up with the same name — aborted.".into());
        }
    }
    for change in plan.arr_f("hiddenChanges").unwrap_or(&[]) {
        let name = change.req_str("sheetName", "Invalid sheet visibility change.")?;
        let hidden = change.req_bool("hidden", "Invalid sheet visibility change.")?;
        let final_name = renames.get(name).copied().unwrap_or(name);
        let (xml, current) = final_sheets
            .get_mut(final_name)
            .ok_or_else(|| format!("Sheet \"{name}\" was not found for a visibility change."))?;
        if !(hidden && attr(xml, "state") == Some("veryHidden")) {
            *xml = set_attribute(xml, "state", hidden.then_some("hidden"));
        }
        *current = hidden;
    }
    let order = plan.req_arr(
        "order",
        "The sheet order does not match the final sheet set.",
    )?;
    if order.len() != final_sheets.len()
        || order
            .iter()
            .any(|n| n.as_str().is_none_or(|n| !final_sheets.contains_key(n)))
    {
        return Err("The sheet order does not match the final sheet set.".into());
    }
    if order.iter().all(|n| {
        n.as_str()
            .and_then(|n| final_sheets.get(n))
            .is_some_and(|(_, h)| *h)
    }) {
        return Err("A workbook needs at least one visible sheet.".into());
    }
    let inner: String = order
        .iter()
        .filter_map(|n| {
            n.as_str()
                .and_then(|n| final_sheets.get(n))
                .map(|(x, _)| x.as_str())
        })
        .collect();
    let (s, e) = span_in(workbook, sheets.inner);
    let mut result = splice(workbook, s, e, &inner);
    let map_index = |old: usize| -> Option<usize> {
        let name = original.get(old)?;
        if removed.contains(name.as_str()) {
            return None;
        }
        let final_name = renames.get(name.as_str()).copied().unwrap_or(name);
        order.iter().position(|v| v.as_str() == Some(final_name))
    };
    let root = children(&result)
        .into_iter()
        .next()
        .ok_or("The workbook has no sheets element.")?;
    if let Some(names) = children(root.inner)
        .into_iter()
        .find(|e| name_is(e.name, "definedNames"))
    {
        let (mut changed, mut cursor) = (String::new(), 0);
        for name in children(names.inner)
            .into_iter()
            .filter(|e| name_is(e.name, "definedName"))
        {
            let (ns, ne) = span_in(names.inner, name.xml);
            changed.push_str(&names.inner[cursor..ns]);
            if let Some(id) = attr(name.xml, "localSheetId") {
                if let Some(mapped) = id.parse::<usize>().ok().and_then(&map_index) {
                    changed.push_str(&set_attribute(
                        name.xml,
                        "localSheetId",
                        Some(&mapped.to_string()),
                    ));
                }
            } else {
                changed.push_str(name.xml);
            }
            cursor = ne;
        }
        changed.push_str(&names.inner[cursor..]);
        if changed.trim().is_empty() {
            let (s, e) = span_in(&result, names.xml);
            result.replace_range(s..e, "");
        } else {
            let (s, e) = span_in(&result, names.inner);
            result.replace_range(s..e, &changed);
        }
    }
    let root = children(&result)
        .into_iter()
        .next()
        .ok_or("The workbook has no sheets element.")?;
    if let Some(views) = children(root.inner)
        .into_iter()
        .find(|e| name_is(e.name, "bookViews"))
        && let Some(view) = children(views.inner)
            .into_iter()
            .find(|e| name_is(e.name, "workbookView"))
        && let Some(old) = attr(view.xml, "activeTab").and_then(|s| s.parse::<usize>().ok())
    {
        let fallback = order
            .iter()
            .position(|n| {
                n.as_str()
                    .and_then(|n| final_sheets.get(n))
                    .is_some_and(|(_, h)| !h)
            })
            .unwrap_or(0);
        let updated = set_attribute(
            view.xml,
            "activeTab",
            Some(&map_index(old).unwrap_or(fallback).to_string()),
        );
        let (s, e) = span_in(&result, view.xml);
        result.replace_range(s..e, &updated);
    }
    if !additions.is_empty()
        && !result.contains("xmlns:r=")
        && let Some(at) = result.find("<workbook")
    {
        result.insert_str(
            at + "<workbook".len(),
            " xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"",
        );
    }
    Ok(result)
}

#[derive(Clone)]
struct Relationship {
    kind: String,
    target: String,
    external: bool,
}

fn relationships(xml: &str) -> Vec<Relationship> {
    all_descendants(xml)
        .into_iter()
        .filter(|e| e.name == "Relationship" && e.xml.ends_with("/>"))
        .filter_map(|e| {
            Some(Relationship {
                kind: decode_xml(attr(e.xml, "Type")?),
                target: decode_xml(attr(e.xml, "Target")?),
                external: attr(e.xml, "TargetMode") == Some("External"),
            })
        })
        .collect()
}

fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn rels_owner(path: &str) -> Option<String> {
    let (dir, name) = path
        .rsplit_once("/_rels/")
        .or_else(|| path.strip_prefix("_rels/").map(|n| ("", n)))?;
    let file = name.strip_suffix(".rels")?;
    Some(if dir.is_empty() {
        file.to_owned()
    } else {
        format!("{dir}/{file}")
    })
}

fn direct_part(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|p| !p.contains('/') && p.ends_with(".xml"))
}

fn classify_owned(rels: &str, sheet_name: &str) -> Result<Vec<String>, String> {
    let mut targets = Vec::new();
    for entry in relationships(rels) {
        if entry.external
            || entry.kind.ends_with("/hyperlink")
            || entry.kind.ends_with("/printerSettings")
        {
            continue;
        }
        if [
            "drawing",
            "vmlDrawing",
            "comments",
            "threadedComment",
            "ctrlProp",
            "table",
            "image",
        ]
        .iter()
        .any(|k| entry.kind.ends_with(&format!("/{k}")))
        {
            targets.push(entry.target);
            continue;
        }
        let kind = if entry.kind.ends_with("/pivotTable") {
            "a pivot table".to_owned()
        } else {
            format!("a part this build cannot delete safely ({})", entry.kind)
        };
        return Err(format!(
            "Sheet \"{sheet_name}\" carries {kind} — deleting it is not supported yet."
        ));
    }
    Ok(targets)
}

fn references_sheet(
    xml: &str,
    name: &str,
    chart: bool,
    skip_scopes: Option<&HashSet<usize>>,
) -> Result<bool, String> {
    for element in all_descendants(xml) {
        let matches = if chart {
            element.name == "c:f"
        } else {
            matches!(
                element.name,
                "f" | "formula" | "formula1" | "formula2" | "definedName"
            )
        };
        if !matches || element.inner.is_empty() {
            continue;
        }
        if element.name == "definedName"
            && attr(element.xml, "localSheetId")
                .and_then(|s| s.parse::<usize>().ok())
                .is_some_and(|id| skip_scopes.is_some_and(|set| set.contains(&id)))
        {
            continue;
        }
        if formula_references_sheet(&element_text(element.inner), name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn pivot_sources_sheet(xml: &str, name: &str) -> bool {
    all_descendants(xml)
        .into_iter()
        .filter(|e| e.name == "worksheetSource")
        .filter_map(|e| attr(e.xml, "sheet"))
        .any(|s| decode_xml(s).to_lowercase() == name.to_lowercase())
}

fn rename_pivot_source(xml: &str, old: &str, new: &str) -> String {
    let changes = all_descendants(xml)
        .into_iter()
        .filter(|e| e.name == "worksheetSource")
        .filter(|e| {
            attr(e.xml, "sheet").is_some_and(|s| decode_xml(s).to_lowercase() == old.to_lowercase())
        })
        .map(|e| {
            let (s, end) = span_in(xml, e.xml);
            (s, end, set_attribute(e.xml, "sheet", Some(new)))
        })
        .collect();
    apply_patches(xml, changes)
}

fn remove_element(xml: &str, name: &str, attr_name: &str, value: &str) -> String {
    if let Some(el) = all_descendants(xml)
        .into_iter()
        .find(|e| e.name == name && attr(e.xml, attr_name) == Some(value) && e.xml.ends_with("/>"))
    {
        let (start, mut end) = span_in(xml, el.xml);
        while xml.as_bytes().get(end).is_some_and(u8::is_ascii_whitespace) {
            end += 1;
        }
        return splice(xml, start, end, "");
    }
    xml.to_owned()
}

pub(super) fn apply_sheet_plan(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    plan: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let workbook = state.workbook_xml.as_str();
    let elements = all_descendants(workbook);
    let root_prefix = elements
        .first()
        .and_then(|e| e.name.rsplit_once(':'))
        .map(|(p, _)| p)
        .unwrap_or("");
    let id_pattern = regex(r#"([A-Za-z_][\w.-]*:id)\s*=\s*(?:"([^"]*)"|'([^']*)')"#)?;
    let mut sheet_elements = Vec::new();
    for el in elements.into_iter().filter(|e| {
        name_is(e.name, "sheet")
            && e.name.rsplit_once(':').map(|(p, _)| p).unwrap_or("") == root_prefix
    }) {
        let Some(name) = attr(el.xml, "name") else {
            continue;
        };
        let mut id = attr(el.xml, "r:id").map(decode_xml);
        if id.is_none()
            && let Some(found) = id_pattern.try_exec(el.xml).map_err(|e| e.to_string())?
        {
            id = found.get(2).or_else(|| found.get(3)).map(decode_xml);
        }
        sheet_elements.push((decode_xml(name), id));
    }
    let original: HashSet<&str> = sheet_elements.iter().map(|(n, _)| n.as_str()).collect();
    let (rename_map, removed_names) = parse_sheet_ops(plan, &original, &state.additions, true)?;
    let renames = plan.req_arr("renames", "Invalid sheet renames.")?;
    let removals: Vec<&str> = plan
        .req_arr("removals", "Invalid sheet removals.")?
        .iter()
        .map(|v| v.as_str().ok_or("Invalid sheet removal."))
        .collect::<Result<_, _>>()?;
    let mut final_names = HashSet::new();
    for (name, _) in &sheet_elements {
        if removed_names.contains(name.as_str()) {
            continue;
        }
        if !final_names.insert(
            rename_map
                .get(name.as_str())
                .copied()
                .unwrap_or(name)
                .to_owned(),
        ) {
            return Err("Two sheets would end up with the same name — aborted.".into());
        }
    }
    for addition in &state.additions {
        if !final_names.insert(addition.name.clone()) {
            return Err("Two sheets would end up with the same name — aborted.".into());
        }
    }
    let mut removal_paths = HashMap::new();
    for &name in &removals {
        removal_paths.insert(name, resolve_worksheet_path(pkg, name)?);
    }
    let path_set: HashSet<_> = removal_paths.values().cloned().collect();
    let package_paths = pkg.paths()?;
    let worksheets: Vec<_> = package_paths
        .iter()
        .filter(|p| direct_part(p, "xl/worksheets/") && !path_set.contains(*p))
        .cloned()
        .collect();
    let charts: Vec<_> = package_paths
        .iter()
        .filter(|p| p.starts_with("xl/charts/") && p.ends_with(".xml"))
        .cloned()
        .collect();
    let pivots: Vec<_> = package_paths
        .iter()
        .filter(|p| {
            direct_part(p, "xl/pivotCache/")
                && p.rsplit('/')
                    .next()
                    .is_some_and(|n| n.starts_with("pivotCacheDefinition"))
        })
        .cloned()
        .collect();
    let (mut rel_paths, mut owned_by, mut removed_owned) =
        (HashMap::new(), HashMap::new(), HashSet::new());
    for &name in &removals {
        let sheet_path = removal_paths
            .get(name)
            .ok_or("Removed sheet path is missing.")?;
        let path = rels_path(sheet_path);
        rel_paths.insert(name, path.clone());
        let mut owned = HashSet::new();
        if let Some(rels_xml) = pkg.read_optional(&path)? {
            let mut queue: Vec<_> = classify_owned(&rels_xml, name)?
                .into_iter()
                .map(|t| resolve_rel_target(sheet_path, &t))
                .collect::<Result<_, _>>()?;
            while let Some(part) = queue.pop() {
                if owned.contains(&part) || !pkg.has(&part)? {
                    continue;
                }
                owned.insert(part.clone());
                let child = rels_path(&part);
                if let Some(child_xml) = pkg.read_optional(&child)? {
                    owned.insert(child);
                    for rel in relationships(&child_xml)
                        .into_iter()
                        .filter(|r| !r.external)
                    {
                        queue.push(resolve_rel_target(&part, &rel.target)?);
                    }
                }
            }
        }
        removed_owned.extend(owned.iter().cloned());
        owned_by.insert(name, owned);
    }
    let dying_rels: HashSet<_> = rel_paths
        .values()
        .chain(removed_owned.iter().filter(|p| p.ends_with(".rels")))
        .cloned()
        .collect();
    let mut keep = Vec::new();
    for path in &package_paths {
        if !path.ends_with(".rels") || dying_rels.contains(path) {
            continue;
        }
        let Some(owner) = rels_owner(path) else {
            continue;
        };
        if path_set.contains(&owner) {
            continue;
        }
        for rel in relationships(&pkg.read_text(path)?)
            .into_iter()
            .filter(|r| !r.external)
        {
            let target = resolve_rel_target(&owner, &rel.target)?;
            if removed_owned.contains(&target) {
                keep.push(target);
            }
        }
    }
    while let Some(part) = keep.pop() {
        if !removed_owned.remove(&part) {
            continue;
        }
        let rp = rels_path(&part);
        if removed_owned.remove(&rp) {
            for rel in relationships(&pkg.read_text(&rp)?)
                .into_iter()
                .filter(|r| !r.external)
            {
                keep.push(resolve_rel_target(&part, &rel.target)?);
            }
        }
    }
    let removed_ids: HashSet<_> = sheet_elements
        .iter()
        .enumerate()
        .filter_map(|(i, (n, _))| removed_names.contains(n.as_str()).then_some(i))
        .collect();
    for &name in &removals {
        for path in &worksheets {
            let referenced = if pkg.can_patch(path)? {
                references_sheet(&pkg.read_text(path)?, name, false, None)?
            } else {
                pkg.contains_text(path, name)?
            };
            if referenced {
                return Err(format!(
                    "Another sheet's formulas reference \"{name}\" — deleting it is not allowed."
                ));
            }
        }
        for path in &charts {
            if !removed_owned.contains(path)
                && references_sheet(&pkg.read_text(path)?, name, true, None)?
            {
                return Err(format!(
                    "A chart reads its data from \"{name}\" — deleting it is not allowed."
                ));
            }
        }
        if references_sheet(workbook, name, false, Some(&removed_ids))? {
            return Err(format!(
                "A workbook defined name references \"{name}\" — deleting it is not allowed."
            ));
        }
        for path in &pivots {
            if pivot_sources_sheet(&pkg.read_text(path)?, name) {
                return Err(format!(
                    "A pivot table reads its source data from \"{name}\" — deleting it is not allowed."
                ));
            }
        }
        for part in owned_by.get(name).into_iter().flatten() {
            if !removed_owned.contains(part) || !direct_part(part, "xl/tables/") {
                continue;
            }
            let xml = pkg.read_text(part)?;
            let Some(table_name) = children(&xml)
                .into_iter()
                .next()
                .and_then(|r| attr(r.xml, "displayName").or_else(|| attr(r.xml, "name")))
                .map(decode_xml)
            else {
                continue;
            };
            let needle = format!("{table_name}[");
            for path in &worksheets {
                let referenced = if pkg.can_patch(path)? {
                    pkg.read_text(path)?
                        .to_lowercase()
                        .contains(&needle.to_lowercase())
                } else {
                    pkg.contains_text(path, &needle)?
                };
                if referenced {
                    return Err(format!(
                        "Another sheet's formulas use table \"{table_name}\" on \"{name}\" — deleting it is not allowed."
                    ));
                }
            }
            for node in all_descendants(workbook)
                .into_iter()
                .filter(|n| n.name == "definedName")
            {
                if attr(node.xml, "localSheetId")
                    .and_then(|s| s.parse::<usize>().ok())
                    .is_some_and(|id| removed_ids.contains(&id))
                {
                    continue;
                }
                if element_text(node.inner)
                    .to_lowercase()
                    .contains(&needle.to_lowercase())
                {
                    return Err(format!(
                        "A workbook defined name uses table \"{table_name}\" on \"{name}\" — deleting it is not allowed."
                    ));
                }
            }
        }
    }
    for (name, path) in &removal_paths {
        if let Some(rels) = rel_paths.get(name)
            && pkg.has(rels)?
        {
            pkg.remove(rels);
        }
        pkg.remove(path);
    }
    for path in &removed_owned {
        pkg.remove(path);
    }
    let mut workbook = state.workbook_xml.to_string();
    for rename in renames {
        let old = rename.req_str("sheetName", "Invalid sheet rename.")?;
        let new = rename.req_str("newName", "Invalid sheet rename.")?;
        for path in &worksheets {
            if !pkg.can_patch(path)? {
                if pkg.contains_text(path, old)? {
                    return Err(format!(
                        "{path} references \"{old}\" but is too large to rewrite — renaming this sheet cannot be saved."
                    ));
                }
                continue;
            }
            let xml = pkg.read_text(path)?;
            pkg.write_if_changed(
                path,
                &xml,
                rename_sheet_references(&xml, old, new, false)?,
                touched,
            )?;
        }
        for path in charts.iter().filter(|p| !removed_owned.contains(*p)) {
            let xml = pkg.read_text(path)?;
            pkg.write_if_changed(
                path,
                &xml,
                rename_sheet_references(&xml, old, new, true)?,
                touched,
            )?;
        }
        for path in &pivots {
            let xml = pkg.read_text(path)?;
            pkg.write_if_changed(path, &xml, rename_pivot_source(&xml, old, new), touched)?;
        }
        workbook = rename_sheet_references(&workbook, old, new, false)?;
    }
    let rel_path = "xl/_rels/workbook.xml.rels";
    let original_rels = pkg.read_text(rel_path)?;
    let mut rels = original_rels.to_string();
    for &removal in &removals {
        if let Some(id) = sheet_elements
            .iter()
            .find(|(name, _)| name == removal)
            .and_then(|(_, id)| id.as_deref())
        {
            rels = remove_element(&rels, "Relationship", "Id", id);
        }
    }
    pkg.write_if_changed(rel_path, &original_rels, rels, touched)?;
    let types_path = "[Content_Types].xml";
    let original_types = pkg.read_text(types_path)?;
    let mut types = original_types.to_string();
    for path in removal_paths.values().chain(removed_owned.iter()) {
        types = remove_element(&types, "Override", "PartName", &format!("/{path}"));
    }
    for addition in &state.additions {
        if !types.contains("</Types>") {
            return Err("The workbook has no [Content_Types].xml Types element.".into());
        }
        let entry = format!(
            "<Override PartName=\"/{}\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            addition.path
        );
        types = types.replacen("</Types>", &format!("{entry}</Types>"), 1);
    }
    pkg.write_if_changed(types_path, &original_types, types, touched)?;
    state.workbook_xml = std::sync::Arc::new(apply_sheet_plan_to_workbook(
        &workbook,
        plan,
        &state.additions,
    )?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_count_utf16_and_reject_forbidden_characters() {
        assert!(validate_sheet_name(&"😀".repeat(15)).is_ok());
        assert!(validate_sheet_name(&"😀".repeat(16)).is_err());
        assert_eq!(
            validate_sheet_name("bad/name").unwrap_err(),
            "Sheet name \"bad/name\" contains a forbidden character (\\ / ? * [ ] :)."
        );
    }

    #[test]
    fn qualifiers_quote_cell_names_and_escape_apostrophes() {
        assert_eq!(format_sheet_qualifier("Data_2026"), "Data_2026");
        assert_eq!(format_sheet_qualifier("A12"), "'A12'");
        assert_eq!(format_sheet_qualifier("R1C2"), "'R1C2'");
        assert_eq!(format_sheet_qualifier("Owner's"), "'Owner''s'");
    }
    #[test]
    fn workbook_reorders_scopes_and_clamps_active_tab() {
        let xml = "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><bookViews><workbookView activeTab=\"1\"/></bookViews><sheets><sheet name=\"A\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"B\" sheetId=\"2\" r:id=\"rId2\"/></sheets><definedNames><definedName name=\"keep\" localSheetId=\"0\">A!A1</definedName><definedName name=\"drop\" localSheetId=\"1\">B!A1</definedName></definedNames></workbook>";
        let plan = serde_json::json!({"renames":[{"sheetName":"A","newName":"First"}],"removals":["B"],"order":["First"],"hiddenChanges":[]});
        let result = apply_sheet_plan_to_workbook(xml, &plan, &[]).unwrap();
        assert!(result.contains("<sheet name=\"First\" sheetId=\"1\" r:id=\"rId1\"/>"));
        assert!(result.contains("name=\"keep\" localSheetId=\"0\""));
        assert!(!result.contains("name=\"drop\""));
        assert!(result.contains("activeTab=\"0\""));
    }
    #[test]
    fn sheet_references_ignore_literals_and_keep_external_qualifiers() {
        let formula = "SUM('Old Name'!A1:B2)+\"'Old Name'!A1\"+Other!A1";
        assert_eq!(
            rename_sheet_in_formula(formula, "Old Name", "A12").unwrap(),
            "SUM('A12'!A1:B2)+\"'Old Name'!A1\"+Other!A1"
        );
        assert!(formula_references_sheet(formula, "old name").unwrap());
        assert!(!formula_references_sheet("\"'Old Name'!A1\"", "Old Name").unwrap());
    }
}
