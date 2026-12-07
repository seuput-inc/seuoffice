//! Quote-aware OOXML element scanner used by text-preserving workbook writes.
use jscompat::TryJsRegex;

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
pub(super) fn parse_rels(xml: &str) -> Result<Vec<RelEntry>, String> {
    let rows = regex_flags(r"<Relationship\b[^>]*?(?:/>|>[\s\S]*?</Relationship>)", "g")?;
    let attr = regex_flags(r#"([A-Za-z_][\w.:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')"#, "g")?;
    let mut result = Vec::new();
    for row in rows.try_find_iter(xml) {
        let row = row.map_err(|e| e.to_string())?;
        let (mut id, mut kind, mut target, mut external) =
            (String::new(), String::new(), String::new(), false);
        for a in attr.try_find_iter(row.as_str()) {
            let a = a.map_err(|e| e.to_string())?;
            let val = a.get(2).or_else(|| a.get(3)).unwrap_or("");
            match a.get(1).unwrap_or("") {
                "Id" => id = decode_basic(val),
                "Type" => kind = decode_basic(val),
                "Target" => target = decode_basic(val),
                "TargetMode" => external = val == "External",
                _ => {}
            }
        }
        result.push(RelEntry {
            id,
            kind,
            target,
            external,
            start: row.start(),
            end: row.end(),
        });
    }
    Ok(result)
}
pub(super) fn owner_for_rels(path: &str) -> String {
    if path == "_rels/.rels" {
        return String::new();
    }
    match path.rsplit_once("/_rels/") {
        Some((dir, name)) => format!("{dir}/{}", name.strip_suffix(".rels").unwrap_or(name)),
        None => String::new(),
    }
}

pub(super) trait JsonExt {
    fn str_f(&self, key: &str) -> Option<&str>;
    fn bool_f(&self, key: &str) -> Option<bool>;
    fn is_true(&self, key: &str) -> bool {
        self.bool_f(key) == Some(true)
    }
    fn f64_f(&self, key: &str) -> Option<f64>;
    fn i64_f(&self, key: &str) -> Option<i64>;
    fn u64_f(&self, key: &str) -> Option<u64>;
    fn usize_f(&self, key: &str) -> Option<usize>;
    fn num_f(&self, key: &str) -> Option<&serde_json::Number>;
    fn arr_f(&self, key: &str) -> Option<&[serde_json::Value]>;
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
fn attrs(raw: &str) -> Result<Vec<(String, String)>, String> {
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
    out.retain(|element| element.name.split_once(':').map_or("", |p| p.0) == root_prefix);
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
pub(super) fn append_to_root(
    xml: &str,
    root: &str,
    child: impl FnOnce(&str) -> String,
) -> Result<String, String> {
    let element = root_elements(xml, root)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("The package part has no {root} element."))?;
    let prefix = element.name.split_once(':').map_or("", |p| p.0);
    let prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}:")
    };
    let added = child(&prefix);
    if element.close_start == element.end {
        let open = &xml[element.start..element.open_end];
        let without = open
            .strip_suffix('>')
            .and_then(|s| s.trim_end_matches(jscompat::is_js_space).strip_suffix('/'))
            .ok_or("Malformed XML root.")?
            .trim_end_matches(jscompat::is_js_space);
        Ok(format!(
            "{}{without}>{added}</{}>{}",
            &xml[..element.start],
            element.name,
            &xml[element.end..]
        ))
    } else {
        Ok(format!(
            "{}{added}{}",
            &xml[..element.close_start],
            &xml[element.close_start..]
        ))
    }
}

#[cfg(test)]
mod tests {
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
