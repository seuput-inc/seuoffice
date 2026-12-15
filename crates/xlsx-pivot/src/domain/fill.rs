use super::*;

const LIMIT: usize = 1_048_576;

pub(super) fn apply(template: &[Value], source: &[Value]) -> Result<String, String> {
    let mut out = String::new();
    for token in template {
        let addition = if token["kind"] == "literal" {
            text(&token["text"])
        } else {
            let v = token["index"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|i| source.get(i));
            trim(v.and_then(Value::as_str).unwrap_or_default())
        };
        if out.len().saturating_add(addition.len()) > LIMIT {
            return Err("Flash fill output too long".into());
        }
        out.push_str(addition);
    }
    Ok(out)
}

pub(super) fn infer(examples: &[Value]) -> Reply {
    let Some(first) = examples.first() else {
        return Ok(Value::Null);
    };
    let mut rest = text(&first["output"]);
    let source = array(&first["source"]);
    if rest.len() > LIMIT || source.len().saturating_mul(rest.len()) > 20_000_000 {
        return Err("Flash fill input too large".into());
    }
    let fields: Vec<_> = source
        .iter()
        .enumerate()
        .filter_map(|(index, field)| {
            let value = trim(text(field));
            (value.encode_utf16().nth(1).is_some()).then_some((index, value))
        })
        .collect();
    let mut tokens = Vec::new();
    let mut literal = String::new();
    while !rest.is_empty() {
        // All matches are prefixes of the same string, so byte length has
        // the same order as UTF-16 length. The first equal match wins.
        let longest = fields
            .iter()
            .rev()
            .filter(|(_, v)| rest.starts_with(v))
            .max_by_key(|(_, v)| v.len());
        if let Some((index, field)) = longest {
            if !literal.is_empty() {
                tokens.push(json!({"kind":"literal","text":literal}));
                literal.clear()
            }
            tokens.push(json!({"kind":"field","index":index}));
            rest = rest
                .strip_prefix(field)
                .ok_or("Invalid flash fill prefix")?;
        } else if let Some(ch) = rest.chars().next() {
            literal.push(ch);
            rest = rest
                .strip_prefix(ch)
                .ok_or("Invalid flash fill character")?;
        }
        if tokens.len() > 65_536 {
            return Err("Flash fill template too large".into());
        }
    }
    if tokens.is_empty() {
        return Ok(Value::Null);
    }
    if !literal.is_empty() {
        tokens.push(json!({"kind":"literal","text":literal}))
    }
    for example in examples {
        if apply(&tokens, array(&example["source"]))? != text(&example["output"]) {
            return Ok(Value::Null);
        }
    }
    Ok(Value::Array(tokens))
}
