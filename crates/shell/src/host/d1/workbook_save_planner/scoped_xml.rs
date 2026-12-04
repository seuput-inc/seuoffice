//! Elements of an XML part with the namespace bindings in scope at each one.
//! A prefix may be bound on any element, rebound lower down, or bound only on
//! the element that uses it, so the bindings are tracked as a stack that
//! follows the element nesting. Read strictly, a part that is not well-formed
//! is an error; read leniently, the scan keeps what it can.

/// The relationships namespace of the transitional format and of the strict one.
pub(super) const RELATIONSHIP_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

#[derive(Debug)]
pub(super) struct ScopedElement {
    pub local: String,
    /// The namespace the element's own name is in, when one is bound.
    pub namespace: Option<String>,
    /// Qualified attribute names with their decoded values.
    pub attributes: Vec<(String, String)>,
    /// The value of the element's `id` attribute in the relationships
    /// namespace, under whatever prefix the scope binds to it.
    pub relationship_id: Option<String>,
}

impl ScopedElement {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

const MALFORMED: &str = "is not well-formed XML";

/// The elements of `xml` in document order whose local name `keep` accepts.
/// Strict reading fails on anything that is not well-formed: an unterminated
/// tag, comment or attribute, an end tag that closes another element, an
/// element left open, or no single root.
pub(super) fn elements(
    xml: &str,
    strict: bool,
    keep: &dyn Fn(&str) -> bool,
) -> Result<Vec<ScopedElement>, String> {
    let bytes = xml.as_bytes();
    let mut open: Vec<&str> = Vec::new();
    // one frame of declarations per open element, plus the element being read
    let mut frames: Vec<Vec<(String, String)>> = Vec::new();
    let mut roots = 0usize;
    let mut out = Vec::new();
    let mut cursor = 0;
    let malformed = || Err::<Vec<ScopedElement>, String>(MALFORMED.into());
    while let Some(relative) = xml[cursor..].find('<') {
        let start = cursor + relative;
        if strict && !references_are_defined(&xml[cursor..start]) {
            return malformed();
        }
        let rest = &xml[start..];
        let skip_to = |opening: usize, closing: &str| {
            rest[opening..]
                .find(closing)
                .map(|end| start + opening + end + closing.len())
        };
        let special = if rest.starts_with("<!--") {
            Some(skip_to(4, "-->"))
        } else if rest.starts_with("<![CDATA[") {
            Some(skip_to(9, "]]>"))
        } else if rest.starts_with("<?") {
            Some(skip_to(2, "?>"))
        } else if rest.starts_with("<!") {
            Some(skip_to(2, ">"))
        } else {
            None
        };
        if let Some(next) = special {
            match next {
                Some(next) => cursor = next,
                None if strict => return malformed(),
                None => break,
            }
            continue;
        }
        let mut at = start + 1;
        let mut quote = 0u8;
        while at < bytes.len() {
            let byte = bytes[at];
            if quote != 0 {
                if byte == quote {
                    quote = 0;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = byte;
            } else if byte == b'>' {
                break;
            }
            at += 1;
        }
        if at >= bytes.len() {
            if strict {
                return malformed();
            }
            break;
        }
        cursor = at + 1;
        let closing = rest.as_bytes().get(1) == Some(&b'/');
        let body = &xml[start + 1 + usize::from(closing)..at];
        let self_closing = !closing && body.ends_with('/');
        let body = if self_closing {
            &body[..body.len() - 1]
        } else {
            body
        };
        let name_end = body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(body.len());
        let name = &body[..name_end];
        if name.is_empty() {
            if strict {
                return malformed();
            }
            continue;
        }
        if closing {
            if strict {
                if open.pop() != Some(name) || !body[name_end..].trim().is_empty() {
                    return malformed();
                }
                frames.pop();
            } else if let Some(index) = open.iter().rposition(|candidate| *candidate == name) {
                open.truncate(index);
                frames.truncate(index);
            }
            continue;
        }
        if open.is_empty() {
            roots += 1;
            if strict && roots > 1 {
                return malformed();
            }
        }
        let local = name.rsplit_once(':').map_or(name, |(_, local)| local);
        let kept = keep(local);
        // strict reading checks every tag's attributes, collected or not
        let attributes = if kept || strict || body[name_end..].contains("xmlns") {
            match attributes(&body[name_end..], strict) {
                Some(attributes) => attributes,
                None if strict => return malformed(),
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        frames.push(
            attributes
                .iter()
                .filter_map(|(key, value)| {
                    let prefix = if key == "xmlns" {
                        ""
                    } else {
                        key.strip_prefix("xmlns:")?
                    };
                    Some((prefix.to_owned(), value.clone()))
                })
                .collect(),
        );
        if kept {
            let bound = |prefix: &str| {
                frames.iter().rev().find_map(|frame| {
                    frame
                        .iter()
                        .rev()
                        .find(|(declared, _)| declared == prefix)
                        .map(|(_, uri)| uri.as_str())
                })
            };
            let namespace = bound(name.rsplit_once(':').map_or("", |(prefix, _)| prefix));
            let relationship_id = attributes.iter().find_map(|(key, value)| {
                let prefix = key.strip_suffix(":id")?;
                if prefix.contains(':') || prefix == "xmlns" {
                    return None;
                }
                let is_relationship = match bound(prefix) {
                    Some(uri) => RELATIONSHIP_NAMESPACES.contains(&uri),
                    // an `r` nobody declares is read the conventional way
                    None => prefix == "r",
                };
                is_relationship.then(|| value.clone())
            });
            out.push(ScopedElement {
                local: local.to_owned(),
                namespace: namespace.map(str::to_owned),
                attributes,
                relationship_id,
            });
        }
        if self_closing {
            frames.pop();
        } else {
            open.push(name);
        }
    }
    if strict && (!open.is_empty() || roots == 0 || !references_are_defined(&xml[cursor..])) {
        return malformed();
    }
    Ok(out)
}

/// The attributes of a start tag after its name, or None when one is cut
/// short or unquoted. Strict reading also refuses an attribute given twice and
/// a value holding `<` or a reference XML does not define.
fn attributes(text: &str, strict: bool) -> Option<Vec<(String, String)>> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let name_end = rest.find(|c: char| c == '=' || c.is_ascii_whitespace())?;
        let name = &rest[..name_end];
        let after = rest[name_end..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = after[1..].find(quote)?;
        let raw = &after[1..1 + close];
        if strict
            && (found.iter().any(|(seen, _)| seen == name)
                || raw.contains('<')
                || !references_are_defined(raw))
        {
            return None;
        }
        found.push((name.to_owned(), super::cells::decode_xml(raw)));
        rest = after[1 + close + 1..].trim_start();
    }
    Some(found)
}

/// Whether every `&` in `text` starts one of the five entities XML defines or
/// a character reference to a character XML allows.
fn references_are_defined(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        let Some(end) = rest[at..].find(';') else {
            return false;
        };
        let name = &rest[at + 1..at + end];
        let defined = matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
            || name
                .strip_prefix("#x")
                .filter(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    name.strip_prefix('#')
                        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                        .map(|digits| digits.parse::<u32>().ok())
                })
                .flatten()
                .is_some_and(|code| {
                    matches!(code, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF)
                });
        if !defined {
            return false;
        }
        rest = &rest[at + end + 1..];
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn ids(xml: &str) -> Vec<Option<String>> {
        elements(xml, false, &|local| local == "part")
            .unwrap()
            .into_iter()
            .map(|element| element.relationship_id)
            .collect()
    }

    #[test]
    fn a_binding_reaches_only_the_elements_inside_it() {
        let xml =
            format!(r#"<root><a xmlns:q="{REL}"><part q:id="one"/></a><part q:id="two"/></root>"#);
        assert_eq!(ids(&xml), [Some("one".into()), None]);
    }

    #[test]
    fn an_inner_binding_shadows_the_outer_one() {
        let xml = format!(
            r#"<root xmlns:r="{REL}"><part r:id="one"/><a xmlns:r="urn:other"><part r:id="two"/></a></root>"#
        );
        assert_eq!(ids(&xml), [Some("one".into()), None]);
    }

    #[test]
    fn a_binding_on_the_element_itself_counts() {
        let xml = format!(r#"<root><part xmlns:x='{REL}' x:id='one'/></root>"#);
        assert_eq!(ids(&xml), [Some("one".into())]);
    }

    #[test]
    fn strict_reading_checks_the_attributes_of_elements_it_does_not_collect() {
        for xml in [
            r#"<a dup="1" dup="2"><b/></a>"#,
            r#"<a><c x="&bogus;"/><b/></a>"#,
            r#"<a><c x="<"/><b/></a>"#,
            "<a><c x=1/><b/></a>",
        ] {
            assert!(elements(xml, true, &|local| local == "b").is_err(), "{xml}");
            assert!(elements(xml, false, &|local| local == "b").is_ok(), "{xml}");
        }
    }

    #[test]
    fn strict_reading_refuses_what_is_not_well_formed() {
        for xml in [
            "",
            "<a>",
            "<a><b></a>",
            "<a/><b/>",
            r#"<a b="1/>"#,
            r#"<a b=1/>"#,
            "<a><!-- open</a>",
            r#"<a b="1" b="2"/>"#,
            r#"<a b="&bogus;"/>"#,
            r#"<a b="a & b"/>"#,
            r#"<a b="&#0;"/>"#,
            r#"<a b="<"/>"#,
            "<a>&bogus;</a>",
        ] {
            assert!(elements(xml, true, &|_| true).is_err(), "{xml}");
        }
        assert!(
            elements(
                r#"<?xml version="1.0"?><a><b c='1 &amp; &#x41;&#66;'/><!-- x &bogus; -->&lt;</a>"#,
                true,
                &|_| true
            )
            .is_ok()
        );
    }
}
