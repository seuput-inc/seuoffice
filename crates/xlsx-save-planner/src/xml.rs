//! Quote-aware OOXML element scanner used by text-preserving workbook writes.
use jscompat::TryJsRegex;

pub(super) const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
pub(super) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const EMPTY_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"></Relationships>";

const TOKEN: &str = r#"<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<!DOCTYPE[^>]*>|<(\/?)([^\s/>!?]+)((?:"[^"]*"|'[^']*'|[^>"'])*)>"#;
const ATTR: &str = r#"([^\s=<>/"']+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#;
static ATTR_RE: std::sync::LazyLock<Result<TryJsRegex, String>> =
    std::sync::LazyLock::new(|| regex(ATTR));
#[derive(Debug, Clone)]
pub(super) struct Element {
    pub name: String,
    pub start: usize,
    pub open_end: usize,
    pub close_start: usize,
    pub end: usize,
    pub attributes: Vec<(String, String)>,
}
impl Element {
    pub fn attribute(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}
struct Open {
    name: String,
    start: usize,
    open_end: usize,
    attributes: Vec<(String, String)>,
}
pub(super) fn regex(pattern: &str) -> Result<TryJsRegex, String> {
    TryJsRegex::new(pattern, "").map_err(|e| e.to_string())
}
pub(super) fn regex_flags(pattern: &str, flags: &str) -> Result<TryJsRegex, String> {
    TryJsRegex::new(pattern, flags).map_err(|e| e.to_string())
}
pub(super) fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
pub(super) fn escape_quot(value: &str) -> String {
    escape_text(value).replace('"', "&quot;")
}
pub(super) fn escape(value: &str) -> String {
    escape_quot(value).replace('\'', "&apos;")
}
pub(super) fn decode_basic(value: &str) -> String {
    if !value.contains('&') {
        return value.to_owned();
    }
    value
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}
pub(super) fn splice(xml: &str, start: usize, end: usize, value: &str) -> String {
    format!("{}{}{}", &xml[..start], value, &xml[end..])
}
pub(super) fn insert_at(xml: &str, at: usize, value: &str) -> String {
    splice(xml, at, at, value)
}
pub(super) fn span_in(haystack: &str, slice: &str) -> (usize, usize) {
    let start = slice.as_ptr() as usize - haystack.as_ptr() as usize;
    (start, start + slice.len())
}
pub(super) fn apply_patches(xml: &str, mut patches: Vec<(usize, usize, String)>) -> String {
    let mut out = xml.to_owned();
    patches.sort_unstable_by_key(|(start, _, _)| *start);
    for (start, end, replacement) in patches.into_iter().rev() {
        out.replace_range(start..end, &replacement);
    }
    out
}
pub(super) fn find_span(xml: &str, pattern: &str) -> Result<Option<(usize, usize)>, String> {
    let found = regex(pattern)?
        .try_find_iter(xml)
        .next()
        .transpose()
        .map_err(|e| e.to_string())?;
    Ok(found.map(|m| (m.start(), m.end())))
}
pub(super) fn find_str<'a>(xml: &'a str, pattern: &str) -> Result<Option<&'a str>, String> {
    Ok(find_span(xml, pattern)?.map(|(a, b)| &xml[a..b]))
}
pub(super) fn find_cap(xml: &str, pattern: &str, group: usize) -> Result<Option<String>, String> {
    let found = regex(pattern)?
        .try_find_iter(xml)
        .next()
        .transpose()
        .map_err(|e| e.to_string())?;
    Ok(found.and_then(|m| m.get(group).map(str::to_owned)))
}
pub(super) fn find_last_end(xml: &str, pattern: &str) -> Result<Option<usize>, String> {
    let mut at = None;
    for found in regex_flags(pattern, "g")?.try_find_iter(xml) {
        at = Some(found.map_err(|e| e.to_string())?.end());
    }
    Ok(at)
}
pub(super) fn is_match(xml: &str, pattern: &str) -> Result<bool, String> {
    regex(pattern)?.try_test(xml).map_err(|e| e.to_string())
}
pub(super) fn remove_matches(xml: &str, pattern: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut at = 0;
    for found in regex_flags(pattern, "g")?.try_find_iter(xml) {
        let found = found.map_err(|e| e.to_string())?;
        out.push_str(&xml[at..found.start()]);
        at = found.end();
    }
    out.push_str(&xml[at..]);
    Ok(out)
}
pub(super) fn max_u64_cap(xml: &str, pattern: &str, init: u64) -> Result<u64, String> {
    let mut max = init;
    for found in regex_flags(pattern, "g")?.try_find_iter(xml) {
        let found = found.map_err(|e| e.to_string())?;
        if let Some(n) = found.get(1).and_then(|v| v.parse::<u64>().ok()) {
            max = max.max(n);
        }
    }
    Ok(max)
}
pub(super) fn find_caps(xml: &str, pattern: &str, group: usize) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for m in regex_flags(pattern, "g")?.try_find_iter(xml) {
        if let Some(v) = m.map_err(|e| e.to_string())?.get(group) {
            out.push(v.to_owned());
        }
    }
    Ok(out)
}
pub(super) fn find_all_spans(xml: &str, pattern: &str) -> Result<Vec<(usize, usize)>, String> {
    regex_flags(pattern, "g")?
        .try_find_iter(xml)
        .map(|m| m.map(|m| (m.start(), m.end())).map_err(|e| e.to_string()))
        .collect()
}
pub(super) fn replace_first(xml: &str, pattern: &str, replacement: &str) -> Result<String, String> {
    Ok(match find_span(xml, pattern)? {
        Some((a, b)) => splice(xml, a, b, replacement),
        None => xml.to_owned(),
    })
}
pub(super) fn replace_matches(
    xml: &str,
    pattern: &str,
    mut f: impl FnMut(&str, &[Option<&str>]) -> Result<String, String>,
) -> Result<String, String> {
    let re = regex(pattern)?;
    let (mut out, mut at) = (String::new(), 0);
    for found in re.try_find_iter(xml) {
        let m = found.map_err(|e| e.to_string())?;
        out.push_str(&xml[at..m.start()]);
        let groups = [m.get(1), m.get(2), m.get(3)];
        out.push_str(&f(m.as_str(), &groups)?);
        at = m.end();
    }
    out.push_str(&xml[at..]);
    Ok(out)
}
pub(super) fn remove_blocks(
    mut xml: String,
    pattern: &str,
    predicate: impl Fn(&str) -> bool,
) -> Result<String, String> {
    for (a, b) in find_all_spans(&xml, pattern)?.into_iter().rev() {
        if predicate(&xml[a..b]) {
            xml.replace_range(a..b, "");
        }
    }
    Ok(xml)
}
pub(super) fn find_attr_dq(xml: &str, name: &str) -> Result<Option<String>, String> {
    find_cap(xml, &format!(r#"\b{name}="([^"]*)""#), 1)
}
pub(super) fn insert_before_or_end(
    xml: &str,
    element: &str,
    anchor: &str,
    closing: &str,
    err: &str,
) -> Result<String, String> {
    let at = find_span(xml, anchor)?
        .map(|(a, _)| a)
        .or_else(|| xml.rfind(closing))
        .ok_or_else(|| err.to_owned())?;
    Ok(insert_at(xml, at, element))
}
pub(super) fn column_index(letters: &str) -> Option<i64> {
    if letters.is_empty() || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    letters
        .bytes()
        .try_fold(0i64, |acc, b| {
            acc.checked_mul(26)?.checked_add(i64::from(b - b'A' + 1))
        })
        .map(|c| c - 1)
}
pub(super) fn parse_a1(s: &str) -> Option<(i64, i64)> {
    let split = s.bytes().take_while(u8::is_ascii_uppercase).count();
    let (letters, digits) = s.split_at(split);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((
        digits.parse::<i64>().ok()?.checked_sub(1)?,
        column_index(letters)?,
    ))
}
pub(super) fn column_letters(mut column: i64) -> String {
    let mut letters = Vec::new();
    column += 1;
    while column > 0 {
        letters.push(char::from(
            b'A' + u8::try_from((column - 1) % 26).unwrap_or(0),
        ));
        column = (column - 1) / 26;
    }
    letters.into_iter().rev().collect()
}
pub(super) fn encode_xlsx_escapes(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for (i, c) in value.char_indices() {
        let b = &value.as_bytes()[i..];
        let escaped_literal = c == '_'
            && b.get(1) == Some(&b'x')
            && b.get(2..6)
                .is_some_and(|d| d.iter().all(u8::is_ascii_hexdigit))
            && b.get(6) == Some(&b'_');
        if escaped_literal {
            encoded.push_str("_x005F_");
        } else if matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\r' | '\u{fffe}' | '\u{ffff}')
        {
            encoded.push_str(&format!("_x{:04X}_", c as u32));
        } else {
            encoded.push(c);
        }
    }
    encoded
}
pub(super) fn decode_xlsx_escapes(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut cursor) = (String::with_capacity(text.len()), 0);
    while cursor < bytes.len() {
        if bytes[cursor] == b'_'
            && bytes.get(cursor + 1) == Some(&b'x')
            && bytes.get(cursor + 6) == Some(&b'_')
            && let Some(hex) = text.get(cursor + 2..cursor + 6)
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(code) = u32::from_str_radix(hex, 16)
            && let Some(ch) = char::from_u32(code)
        {
            out.push(ch);
            cursor += 7;
            continue;
        }
        let Some(ch) = text[cursor..].chars().next() else {
            break;
        };
        out.push(ch);
        cursor += ch.len_utf8();
    }
    out
}
/// The index of the `>` that ends the start tag `xml` begins with: a `>` or
/// `/>` inside a quoted attribute value ends nothing.
pub(super) fn start_tag_end(xml: &str) -> Option<usize> {
    let mut quote = 0u8;
    xml.bytes().position(|b| {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            false
        } else if b == b'\'' || b == b'"' {
            quote = b;
            false
        } else {
            b == b'>'
        }
    })
}
pub(super) fn find_attr_span(xml: &str, name: &str) -> Option<(usize, usize, usize, usize)> {
    let end = start_tag_end(xml).unwrap_or(xml.len());
    let opening = &xml[..end];
    let bytes = opening.as_bytes();
    let mut at = opening.find(char::is_whitespace)?;
    while at < bytes.len() {
        let ws = at;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] == b'/' {
            break;
        }
        let start = at;
        while at < bytes.len()
            && !bytes[at].is_ascii_whitespace()
            && !matches!(bytes[at], b'=' | b'/')
        {
            at += 1;
        }
        if start == at {
            at += 1;
            continue;
        }
        let key = &opening[start..at];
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
        let &q = bytes.get(at)?;
        if !matches!(q, b'"' | b'\'') {
            return None;
        }
        at += 1;
        let val_start = at;
        while at < bytes.len() && bytes[at] != q {
            at += 1;
        }
        if at == bytes.len() {
            return None;
        }
        let val_end = at;
        at += 1;
        if key == name {
            return Some((ws, start, val_start, val_end));
        }
    }
    None
}
pub(super) fn rels_path(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/_rels/{name}.rels"),
        None => format!("_rels/{path}.rels"),
    }
}
/// Removes the relationship `id` and the whitespace after it, as the
/// gateway's `removeRelationshipById` (`…/>\s*`) does.
pub(super) fn remove_rel_by_id(xml: &str, id: &str) -> Result<String, String> {
    Ok(match parse_rels(xml)?.into_iter().find(|r| r.id == id) {
        Some(r) => {
            let rest = &xml[r.end..];
            let end = r.end + rest.len() - rest.trim_start_matches(jscompat::is_js_space).len();
            splice(xml, r.start, end, "")
        }
        None => xml.to_owned(),
    })
}
pub(super) fn set_kv_attr(attrs: &mut Vec<(String, String)>, key: &str, value: Option<String>) {
    if let Some(pos) = attrs.iter().position(|(k, _)| k == key) {
        if let Some(value) = value {
            attrs[pos].1 = value;
        } else {
            attrs.remove(pos);
        }
    } else if let Some(value) = value {
        attrs.push((key.into(), value));
    }
}
pub(super) fn open_non_empty(tag: &str) -> String {
    if let Some(prefix) = tag.strip_suffix("/>") {
        format!("{prefix}>")
    } else {
        tag.to_owned()
    }
}
pub(super) fn open_tag(name: &str, attrs: &[(String, String)], closed: bool) -> String {
    let attrs: String = attrs
        .iter()
        .map(|(k, v)| format!(" {k}=\"{}\"", escape(v)))
        .collect();
    format!("<{name}{attrs}{}>", if closed { "/" } else { "" })
}
pub(super) fn set_el_attr(xml: &str, el: &Element, key: &str, val: Option<String>) -> String {
    let mut attrs = el.attributes.clone();
    set_kv_attr(&mut attrs, key, val);
    splice(
        xml,
        el.start,
        el.open_end,
        &open_tag(&el.name, &attrs, el.open_end == el.end),
    )
}
pub(super) fn ensure_root_xmlns_r(xml: &str, rel_ns: &str) -> Result<String, String> {
    let Some((start, end)) = find_span(xml, r#"<(?![?!])(?:[^>"']|"[^"]*"|'[^']*')*?/?>"#)? else {
        return Ok(xml.to_owned());
    };
    let tag = &xml[start..end];
    if is_match(tag, r#"\bxmlns:r\s*="#)? {
        return Ok(xml.to_owned());
    }
    let name_end = tag
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(tag.len());
    let patched = format!(
        "{} xmlns:r=\"{rel_ns}\"{}",
        &tag[..name_end],
        &tag[name_end..]
    );
    Ok(splice(xml, start, end, &patched))
}
pub(super) fn strip_empty_block(xml: &str, tag: &str) -> String {
    let open_tag = format!("<{tag}>");
    let close_tag = format!("</{tag}>");
    let mut out = xml.to_owned();
    if let Some(open) = out.rfind(&open_tag) {
        let content = open + open_tag.len();
        if let Some(rel_close) = out[content..].find(&close_tag) {
            let close = content + rel_close;
            if out[content..close].trim().is_empty() {
                out.replace_range(open..close + close_tag.len(), "");
            }
        }
    }
    out
}

#[derive(Clone)]
pub(super) struct RelEntry {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
    pub start: usize,
    pub end: usize,
}
/// The `<Relationship>` elements of a relationships part, as the gateway's
/// `/<Relationship\b[^>]*?(?:\/>|>[\s\S]*?<\/Relationship>)/g` finds them, with
/// the `Id`, `Type`, `Target` and `TargetMode` attributes its attribute pattern
/// reads. A hand scan: a regex engine takes most of a second on a part with a
/// hundred thousand relationships, and a save reads the part more than once.
pub(super) fn parse_rels(xml: &str) -> Result<Vec<RelEntry>, String> {
    const OPEN: &str = "<Relationship";
    const CLOSE: &str = "</Relationship>";
    let bytes = xml.as_bytes();
    let mut result = Vec::new();
    let mut from = 0;
    while let Some(found) = xml[from..].find(OPEN) {
        let start = from + found;
        from = start + 1;
        let mut at = start + OPEN.len();
        // \b: the name ends here, not in a longer word
        if bytes
            .get(at)
            .is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        // [^>]*? then `/>`, or `>` and the nearest `</Relationship>`
        let end = loop {
            match bytes.get(at) {
                None => break None,
                Some(b'/') if bytes.get(at + 1) == Some(&b'>') => break Some(at + 2),
                Some(b'>') => break xml[at + 1..].find(CLOSE).map(|i| at + 1 + i + CLOSE.len()),
                Some(_) => at += 1,
            }
        };
        let Some(end) = end else { continue };
        let (mut id, mut kind, mut target, mut external) =
            (String::new(), String::new(), String::new(), false);
        for (name, value) in attributes(&xml[start..end]) {
            match name {
                "Id" => id = decode_basic(value),
                "Type" => kind = decode_basic(value),
                "Target" => target = decode_basic(value),
                "TargetMode" => external = value == "External",
                _ => {}
            }
        }
        result.push(RelEntry {
            id,
            kind,
            target,
            external,
            start,
            end,
        });
        from = end;
    }
    Ok(result)
}

/// What `/([A-Za-z_][\w.:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')/g` matches in
/// `row`, as (name, value) pairs.
fn attributes(row: &str) -> Vec<(&str, &str)> {
    let bytes = row.as_bytes();
    let name_char = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-');
    let skip_space = |mut at: usize| {
        while let Some(c) = row[at..]
            .chars()
            .next()
            .filter(|&c| jscompat::is_js_space(c))
        {
            at += c.len_utf8();
        }
        at
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        if !(b.is_ascii_alphabetic() || b == b'_') {
            at += 1;
            continue;
        }
        let name_end = at
            + 1
            + bytes[at + 1..]
                .iter()
                .take_while(|&&b| name_char(b))
                .count();
        let eq = skip_space(name_end);
        let value = (bytes.get(eq) == Some(&b'='))
            .then(|| skip_space(eq + 1))
            .and_then(|open| {
                let quote = *bytes.get(open).filter(|&&q| q == b'"' || q == b'\'')?;
                let close = open + 1 + row[open + 1..].find(quote as char)?;
                Some((open + 1, close))
            });
        match value {
            Some((from, close)) => {
                out.push((&row[at..name_end], &row[from..close]));
                at = close + 1;
            }
            // a later start inside this name has the same tail, so fails the same way
            None => at = name_end,
        }
    }
    out
}

pub(super) fn owner_for_rels(path: &str) -> String {
    if path == "_rels/.rels" {
        return String::new();
    }
    match path.rsplit_once("/_rels/") {
        Some((dir, name)) => format!("{dir}/{}", name.strip_suffix(".rels").unwrap_or(name)),
        None => path
            .strip_prefix("_rels/")
            .and_then(|n| n.strip_suffix(".rels"))
            .unwrap_or("")
            .to_owned(),
    }
}

pub(super) trait JsonExt {
    fn str_f(&self, key: &str) -> Option<&str>;
    fn str_or(&self, key: &str) -> &str {
        self.str_f(key).unwrap_or("")
    }
    fn bool_f(&self, key: &str) -> Option<bool>;
    fn is_true(&self, key: &str) -> bool {
        self.bool_f(key) == Some(true)
    }
    fn is_false(&self, key: &str) -> bool {
        self.bool_f(key) == Some(false)
    }
    fn f64_f(&self, key: &str) -> Option<f64>;
    fn i64_f(&self, key: &str) -> Option<i64>;
    fn u64_f(&self, key: &str) -> Option<u64>;
    fn usize_f(&self, key: &str) -> Option<usize>;
    fn num_f(&self, key: &str) -> Option<&serde_json::Number>;
    fn arr_f(&self, key: &str) -> Option<&[serde_json::Value]>;
    fn arr_or_empty(&self, key: &str) -> &[serde_json::Value] {
        self.arr_f(key).unwrap_or(&[])
    }
    fn opt_arr(&self, key: &str) -> Result<&[serde_json::Value], String> {
        match self.non_null(key) {
            None => Ok(&[]),
            Some(v) => v
                .as_array()
                .map(Vec::as_slice)
                .ok_or_else(|| format!("{key} must be an array")),
        }
    }
    fn non_null(&self, key: &str) -> Option<&serde_json::Value>;
    fn req_str(&self, key: &str, err: &str) -> Result<&str, String> {
        self.str_f(key).ok_or_else(|| err.to_owned())
    }
    fn req_arr(&self, key: &str, err: &str) -> Result<&[serde_json::Value], String> {
        self.arr_f(key).ok_or_else(|| err.to_owned())
    }
    fn req_bool(&self, key: &str, err: &str) -> Result<bool, String> {
        self.bool_f(key).ok_or_else(|| err.to_owned())
    }
    fn req_i64(&self, key: &str, err: &str) -> Result<i64, String> {
        self.i64_f(key).ok_or_else(|| err.to_owned())
    }
    fn req_u64(&self, key: &str, err: &str) -> Result<u64, String> {
        self.u64_f(key).ok_or_else(|| err.to_owned())
    }
    fn req_num(&self, key: &str, err: &str) -> Result<&serde_json::Number, String> {
        self.num_f(key).ok_or_else(|| err.to_owned())
    }
}
impl JsonExt for serde_json::Value {
    fn str_f(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Self::as_str)
    }
    fn bool_f(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Self::as_bool)
    }
    fn f64_f(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Self::as_f64)
    }
    fn i64_f(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Self::as_i64)
    }
    fn u64_f(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(Self::as_u64)
    }
    fn usize_f(&self, key: &str) -> Option<usize> {
        self.u64_f(key).and_then(|v| usize::try_from(v).ok())
    }
    fn num_f(&self, key: &str) -> Option<&serde_json::Number> {
        self.get(key).and_then(Self::as_number)
    }
    fn arr_f(&self, key: &str) -> Option<&[serde_json::Value]> {
        self.get(key).and_then(Self::as_array).map(Vec::as_slice)
    }
    fn non_null(&self, key: &str) -> Option<&serde_json::Value> {
        self.get(key).filter(|v| !v.is_null())
    }
}
pub(super) fn attrs(raw: &str) -> Result<Vec<(String, String)>, String> {
    let re = ATTR_RE.as_ref().map_err(Clone::clone)?;
    let mut attrs: Vec<(String, String)> = Vec::new();
    for found in re.try_find_iter(raw) {
        let found = found.map_err(|e| e.to_string())?;
        let key = found.get(1).unwrap_or("");
        let value = file_parse::xlsx::workbook_decode_xml_entities(
            found.get(2).or_else(|| found.get(3)).unwrap_or(""),
        );
        if let Some((_, current)) = attrs.iter_mut().find(|(name, _)| name == key) {
            *current = value;
        } else {
            attrs.push((key.to_owned(), value));
        }
    }
    Ok(attrs)
}
fn finish(out: &mut Vec<Element>, open: Open, local: &str, close_start: usize, end: usize) {
    if open.name.rsplit(':').next() == Some(local) {
        out.push(Element {
            name: open.name,
            start: open.start,
            open_end: open.open_end,
            close_start,
            end,
            attributes: open.attributes,
        });
    }
}
pub(super) fn root_elements(xml: &str, local: &str) -> Result<Vec<Element>, String> {
    elements(xml, local, true)
}
pub(super) fn elements(xml: &str, local: &str, root_only: bool) -> Result<Vec<Element>, String> {
    let token = regex(TOKEN)?;
    let root_re = regex(r"<(?![?!])([^\s/>]+)")?;
    let root = root_re.try_exec(xml).map_err(|e| e.to_string())?;
    let root_prefix = root
        .as_ref()
        .and_then(|m| m.get(1))
        .and_then(|name| name.split_once(':').map(|p| p.0))
        .unwrap_or("");
    let mut stack: Vec<Open> = Vec::new();
    let mut out = Vec::new();
    for found in token.try_find_iter(xml) {
        let found = found.map_err(|e| e.to_string())?;
        let Some(name) = found.get(2) else {
            continue;
        };
        let attr_text = found.get(3).unwrap_or("");
        if found.get(1) == Some("/") {
            if let Some(index) = stack.iter().rposition(|open| open.name == name) {
                let mut items = stack.split_off(index).into_iter();
                let Some(matched) = items.next() else {
                    return Err("Malformed XML element stack.".into());
                };
                for open in items {
                    finish(&mut out, open, local, found.start(), found.start());
                }
                finish(&mut out, matched, local, found.start(), found.end());
            }
        } else {
            let open = Open {
                name: name.into(),
                start: found.start(),
                open_end: found.end(),
                attributes: attrs(attr_text)?,
            };
            if attr_text.ends_with('/') {
                finish(&mut out, open, local, found.end(), found.end());
            } else {
                stack.push(open);
            }
        }
    }
    for open in stack {
        finish(&mut out, open, local, xml.len(), xml.len());
    }
    if root_only {
        out.retain(|element| element.name.split_once(':').map_or("", |p| p.0) == root_prefix);
    }
    out.sort_by_key(|element| element.start);
    Ok(out)
}
pub(super) fn remove_elements(xml: &str, elements: &[Element]) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut at = 0;
    for element in elements {
        if element.start < at {
            continue;
        }
        out.push_str(&xml[at..element.start]);
        at = element.end;
    }
    out.push_str(&xml[at..]);
    out
}
pub(super) fn first_element(xml: &str, local: &str) -> Result<Option<Element>, String> {
    Ok(root_elements(xml, local)?.into_iter().next())
}
pub(super) fn sheet_rel_id(el: &Element) -> Option<String> {
    el.attribute("r:id").map(str::to_owned).or_else(|| {
        el.attributes.iter().find_map(|(k, v)| {
            let p = k.strip_suffix(":id")?;
            let ok = !p.is_empty()
                && p.bytes()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c));
            ok.then(|| v.clone())
        })
    })
}
pub(super) fn remove_empty_ext(
    xml: &str,
    ext_start: usize,
    ext_end: usize,
) -> Result<String, String> {
    if let Some(list) = root_elements(xml, "extLst")?
        .into_iter()
        .find(|e| e.start < ext_start && e.end >= ext_end)
        && !xml[list.open_end..ext_start].contains('<')
        && !xml[ext_end..list.close_start].contains('<')
    {
        return Ok(splice(xml, list.start, list.end, ""));
    }
    Ok(splice(xml, ext_start, ext_end, ""))
}
fn strip_self_close<'a>(open: &'a str, err: &str) -> Result<&'a str, String> {
    Ok(open
        .strip_suffix('>')
        .and_then(|s| s.trim_end_matches(jscompat::is_js_space).strip_suffix('/'))
        .ok_or(err)?
        .trim_end_matches(jscompat::is_js_space))
}
pub(super) fn append_defined_names(xml: &str, additions: &str) -> Result<String, String> {
    let prefix_entries = |prefix: &str| {
        if prefix.is_empty() {
            additions.to_owned()
        } else {
            additions
                .replace("<definedName", &format!("<{prefix}:definedName"))
                .replace("</definedName", &format!("</{prefix}:definedName"))
        }
    };
    if let Some(section) = first_element(xml, "definedNames")? {
        let prefix = section.name.split_once(':').map_or("", |(p, _)| p);
        let entries = prefix_entries(prefix);
        if section.close_start == section.end {
            if entries.is_empty() {
                return Ok(xml.to_owned());
            }
            let open = strip_self_close(
                &xml[section.start..section.open_end],
                "Malformed definedNames.",
            )?;
            return Ok(splice(
                xml,
                section.start,
                section.end,
                &format!("{open}>{entries}</{}>", section.name),
            ));
        }
        if xml[section.open_end..section.close_start].is_empty() && entries.is_empty() {
            return Ok(splice(xml, section.start, section.end, ""));
        }
        return Ok(insert_at(xml, section.close_start, &entries));
    }
    if additions.is_empty() {
        return Ok(xml.to_owned());
    }
    let anchor = first_element(xml, "sheets")?.ok_or("workbook.xml has no sheets element.")?;
    let at = first_element(xml, "externalReferences")?
        .or(first_element(xml, "functionGroups")?)
        .map_or(anchor.end, |e| e.end);
    let prefix = anchor.name.split_once(':').map_or("", |(p, _)| p);
    let tag = if prefix.is_empty() {
        "definedNames".to_owned()
    } else {
        format!("{prefix}:definedNames")
    };
    Ok(insert_at(
        xml,
        at,
        &format!("<{tag}>{}</{tag}>", prefix_entries(prefix)),
    ))
}
pub(super) fn append_to_root(
    xml: &str,
    root: &str,
    child: impl FnOnce(&str) -> String,
) -> Result<String, String> {
    let element = first_element(xml, root)?
        .ok_or_else(|| format!("The package part has no {root} element."))?;
    let prefix = element.name.split_once(':').map_or("", |p| p.0);
    let prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}:")
    };
    let added = child(&prefix);
    if element.close_start == element.end {
        let without =
            strip_self_close(&xml[element.start..element.open_end], "Malformed XML root.")?;
        Ok(splice(
            xml,
            element.start,
            element.end,
            &format!("{without}>{added}</{}>", element.name),
        ))
    } else {
        Ok(insert_at(xml, element.close_start, &added))
    }
}

#[cfg(test)]
mod tests {
    /// The gateway's two patterns, run by the regex engine: what the scan must find.
    fn rels_by_regex(xml: &str) -> Vec<(String, String, String, bool, usize, usize)> {
        let rows = super::regex_flags(r"<Relationship\b[^>]*?(?:/>|>[\s\S]*?</Relationship>)", "g")
            .unwrap();
        let attr = super::regex_flags(r#"([A-Za-z_][\w.:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')"#, "g")
            .unwrap();
        let mut out = Vec::new();
        for row in rows.try_find_iter(xml) {
            let row = row.unwrap();
            let (mut id, mut kind, mut target, mut external) =
                (String::new(), String::new(), String::new(), false);
            for a in attr.try_find_iter(row.as_str()) {
                let a = a.unwrap();
                let val = a.get(2).or_else(|| a.get(3)).unwrap_or("");
                match a.get(1).unwrap_or("") {
                    "Id" => id = super::decode_basic(val),
                    "Type" => kind = super::decode_basic(val),
                    "Target" => target = super::decode_basic(val),
                    "TargetMode" => external = val == "External",
                    _ => {}
                }
            }
            out.push((id, kind, target, external, row.start(), row.end()));
        }
        out
    }

    #[test]
    fn the_relationship_scan_finds_what_the_gateways_patterns_find() {
        let pieces = [
            "<Relationship Id=\"rId1\" Type=\"t\" Target=\"a\"/>",
            "<Relationship Id='rId2' Target = 'b&amp;c' TargetMode=\"External\"/>",
            "<Relationships xmlns=\"x\">",
            "</Relationships>",
            "<Relationship Id=\"rId3\">body</Relationship>",
            "<Relationship Id=\"rId4\">open",
            "<RelationshipX Id=\"rId5\"/>",
            "<Relationship Id=\"a>b\"/>",
            "<Relationship x:Id=\"rId6\" Id\u{a0}=\u{2028}\"rId7\" 9Id=\"n\" Id=\"unterminated/>",
            "<Relationship Id=rId8 Target=\"c\"/>",
            "<Relationship/ Id=\"rId9\"/>",
            "<Relationship",
            "\u{d55c}<Relationship Id=\"\u{d55c}\"/>",
            "</Relationship>",
            " \n",
            "<Relationship Type=\"t\" Id=\"rId10\" Id=\"rId11\"/>",
        ];
        // every ordered pair and triple of pieces
        let mut cases = Vec::new();
        for a in pieces {
            for b in pieces {
                cases.push(format!("{a}{b}"));
                for c in pieces {
                    cases.push(format!("{a}{b}{c}"));
                }
            }
        }
        for xml in &cases {
            let scanned: Vec<_> = super::parse_rels(xml)
                .unwrap()
                .into_iter()
                .map(|r| (r.id, r.kind, r.target, r.external, r.start, r.end))
                .collect();
            assert_eq!(scanned, rels_by_regex(xml), "{xml}");
        }
    }

    #[test]
    fn a_removed_relationship_takes_its_trailing_whitespace() {
        let xml = "<Relationships>\n  <Relationship Id=\"rId1\" Type=\"t\" Target=\"a\"/>\n  <Relationship Id=\"rId2\" Type=\"t\" Target=\"b\"/>\n</Relationships>";
        assert_eq!(
            remove_rel_by_id(xml, "rId1").unwrap(),
            "<Relationships>\n  <Relationship Id=\"rId2\" Type=\"t\" Target=\"b\"/>\n</Relationships>"
        );
    }

    use super::*;
    #[test]
    fn ignores_comments_and_handles_greater_than_in_attribute() {
        let input = r#"<p:root><!-- <p:item id="wrong"/> --><p:item id="a>b"/><q:item id="other"/></p:root>"#;
        let elements = root_elements(input, "item").unwrap();
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].attribute("id"), Some("a>b"));
        assert_eq!(
            remove_elements(input, &elements),
            r#"<p:root><!-- <p:item id="wrong"/> --><q:item id="other"/></p:root>"#
        );
    }
    #[test]
    fn opens_prefixed_empty_root_when_appending() {
        let output = append_to_root(
            r#"<r:Relationships xmlns:r="urn:x"/>"#,
            "Relationships",
            |prefix| format!("<{prefix}Relationship/>"),
        )
        .unwrap();
        assert_eq!(
            output,
            r#"<r:Relationships xmlns:r="urn:x"><r:Relationship/></r:Relationships>"#
        );
    }
}
