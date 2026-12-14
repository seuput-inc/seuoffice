//! Field result ranges in Word character positions.
use serde_json::{Value, json};

pub struct Field {
    pub start: usize,
    pub end: usize,
    pub link: Option<Value>,
    pub live: Option<String>,
}
fn hyperlink(mut text: &str) -> Option<Value> {
    let mut href = String::new();
    let mut anchor = None;
    let mut tooltip = None;
    let mut switch = "";
    while !text.trim_start().is_empty() {
        text = text.trim_start();
        let (word, rest) = if let Some(s) = text.strip_prefix('"') {
            s.split_once('"').unwrap_or((s, ""))
        } else {
            text.split_once(char::is_whitespace).unwrap_or((text, ""))
        };
        text = rest;
        if word.starts_with('\\') {
            switch = word;
            continue;
        }
        match switch {
            "\\l" | "\\L" => anchor = Some(word),
            "\\o" | "\\O" => tooltip = Some(word),
            _ if href.is_empty() => href = word.to_string(),
            _ => (),
        }
        switch = "";
    }
    if let Some(a) = anchor {
        href.push('#');
        href.push_str(a);
    }
    if href.is_empty() {
        return None;
    }
    let mut out = json!({"href":href});
    if let Some(t) = tooltip {
        out["tooltip"] = json!(t);
    }
    Some(out)
}
pub fn parse(raw: &[u16], warnings: &mut Vec<String>) -> Vec<Field> {
    let mut fields = vec![];
    let mut stack = vec![];
    for (cp, &v) in raw.iter().enumerate() {
        match v {
            19 => stack.push((Vec::new(), None)),
            20 => {
                if let Some((_, sep)) = stack.last_mut() {
                    sep.get_or_insert(cp + 1);
                }
            }
            21 => {
                if let Some((units, sep)) = stack.pop() {
                    let inst = String::from_utf16_lossy(&units);
                    let text = inst.trim();
                    let key = text
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_ascii_uppercase();
                    let Some(start) = sep else {
                        if !key.is_empty() {
                            warnings.push(format!("a {key} field has no result separator and was imported as plain text"));
                        }
                        continue;
                    };
                    let mut f = Field {
                        start,
                        end: cp,
                        link: None,
                        live: None,
                    };
                    match key.as_str() {
                        "HYPERLINK" => {
                            f.link = hyperlink(&text[9..]);
                            if let Some(link) = &mut f.link
                                && stack.iter().any(|(instr, sep)| {
                                    sep.is_some()
                                        && String::from_utf16_lossy(instr)
                                            .trim_start()
                                            .to_ascii_uppercase()
                                            .starts_with("TOC ")
                                })
                            {
                                link["plain"] = json!(true);
                            }
                            if f.link.is_none() {
                                warnings.push(
                                    "a HYPERLINK field is malformed and was imported as plain text"
                                        .into(),
                                );
                            }
                        }
                        "PAGE" | "NUMPAGES" | "SECTIONPAGES" => f.live = Some(text.into()),
                        "" => continue,
                        _ => {
                            warnings.push(format!("the {key} field is not supported yet; its result text is imported as plain text"));
                            continue;
                        }
                    }
                    fields.push(f);
                }
            }
            _ => {
                if let Some((units, None)) = stack.last_mut() {
                    units.push(v);
                }
            }
        }
    }
    if !stack.is_empty() {
        warnings
            .push("the document ends inside a field; its text was imported as plain text".into());
    }
    fields
}

pub fn marker(raw: &[u16]) -> String {
    // At most log2(n) rounds: each chosen suffix occurs at most half as
    // often as its prefix. Filtering controls avoids creating a marker when
    // non-printing characters disappear during mapping.
    let mut prefix = String::from("\u{e000}");
    if raw.contains(&0xe000) {
        let text = crate::Mapper::default().map(raw);
        while text.contains(&prefix) {
            let mut a = prefix.clone();
            a.push('a');
            let mut b = prefix.clone();
            b.push('b');
            prefix = if text.matches(&a).count() <= text.matches(&b).count() {
                a
            } else {
                b
            };
        }
    }
    prefix
}

pub fn expand(xml: &mut String, fields: &[String], prefix: &str) {
    for (i, inst) in fields.iter().enumerate() {
        let marker = format!("{prefix}field{i};");
        let Some(at) = xml.find(&marker) else {
            continue;
        };
        let Some(start) = xml[..at].rfind("<w:r>") else {
            continue;
        };
        let Some(end) = xml[at..].find("</w:r>") else {
            continue;
        };
        let end = at + end + 6;
        let props = xml[start + 5..at].split("<w:t ").next().unwrap_or_default();
        let result = xml[start..end].replace(&marker, "");
        let inst = crate::escape(inst);
        let field = format!(
            r#"<w:r>{props}<w:fldChar w:fldCharType="begin"/></w:r><w:r>{props}<w:instrText xml:space="preserve"> {inst} </w:instrText></w:r><w:r>{props}<w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r>{props}<w:fldChar w:fldCharType="end"/></w:r>"#
        );
        xml.replace_range(start..end, &field);
    }
}
