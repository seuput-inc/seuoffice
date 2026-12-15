//! Literal search. In the non-Unicode JS /i mode a UTF-16 unit is replaced
//! by its single-unit upper case only, with no folding into ASCII.
use super::*;

fn canonical(c: char) -> char {
    if c.len_utf16() != 1 {
        return c;
    }
    let mut upper = c.to_uppercase();
    match upper.next() {
        Some(u)
            if upper.next().is_none() && u.len_utf16() == 1 && (c.is_ascii() || !u.is_ascii()) =>
        {
            u
        }
        _ => c,
    }
}

fn append(out: &mut String, s: &str, limit: usize) -> Result<()> {
    if out.len().saturating_add(s.len()) > limit {
        return Err("Replacement text exceeds the memory limit.".into());
    }
    out.push_str(s);
    Ok(())
}

pub(super) fn replace(
    content: &str,
    needle: &str,
    replacement: &str,
    exact: bool,
    limit: usize,
) -> Result<String> {
    if needle.is_empty() {
        return Ok(content.to_owned());
    }
    let mut result = String::new();
    if exact {
        for (i, part) in content.split(needle).enumerate() {
            if i > 0 {
                append(&mut result, replacement, limit)?;
            }
            append(&mut result, part, limit)?;
        }
    } else {
        // A folded codepoint can occupy a different number of bytes. Count
        // scalars in each unmatched slice to advance the original iterator.
        let folded: String = content.chars().map(canonical).collect();
        let find: String = needle.chars().map(canonical).collect();
        let length = needle.chars().count();
        let mut chars = content.chars();
        for (i, part) in folded.split(&find).enumerate() {
            if i > 0 {
                chars.by_ref().take(length).for_each(drop);
                append(&mut result, replacement, limit)?;
            }
            let start = chars.as_str();
            chars.by_ref().take(part.chars().count()).for_each(drop);
            let raw = start
                .get(..start.len() - chars.as_str().len())
                .ok_or("Invalid replacement boundary.")?;
            append(&mut result, raw, limit)?;
        }
    }
    Ok(result)
}

pub(super) fn changes(op: &Value, values: &[Value]) -> Result<Value> {
    let area = range(op)?;
    if area.count() > MAX_EDITS || area.count() != values.len() as u64 {
        return Err("Invalid number of cells for find_replace.".into());
    }
    let case = op.get("matchCase") == Some(&Value::Bool(true));
    let whole = op.get("wholeCell") == Some(&Value::Bool(true));
    let find = text(op, "find");
    let replacement = text(op, "replace");
    let key = |s: &str| if case { s.to_owned() } else { lower(s) };
    let needle = key(find);
    let mut changes = Vec::new();
    let mut budget = MAX_OUTPUT;
    for ((row, col), current) in area.points().zip(values) {
        if current.get("formula").is_some() {
            continue;
        }
        let Some(content) = current
            .get("rawValue")
            .or_else(|| current.get("value"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let haystack = key(content);
        let next = if whole {
            if haystack.trim_matches(' ') != trim(&needle) {
                continue;
            }
            replacement.to_owned()
        } else {
            if !haystack.contains(&needle) {
                continue;
            }
            replace(content, find, replacement, case, budget)?
        };
        if next == content {
            continue;
        }
        budget = budget
            .checked_sub(next.len())
            .ok_or("Replacement text exceeds the memory limit.")?;
        changes.push(json!({"address":address(row,col),"value":next}));
    }
    Ok(Value::Array(changes))
}
