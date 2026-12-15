use super::*;
use std::cmp::Ordering;

// Text ranks come from the host's locale-aware numeric collator. The sort
// itself operates on raw cell values, never formatted display strings.
pub(super) fn order(keys: &[Value], ranks: &Value, ascending: &Value) -> Reply {
    if keys.len() > 1_048_576 {
        return Err("Too many rows to sort".into());
    }
    let mut rows = keys
        .iter()
        .enumerate()
        .map(|(i, key)| {
            let (kind, number) = if let Some(n) = js_number(key) {
                if n.is_finite() { (0, n) } else { (1, 0.) }
            } else if key.is_string() {
                (2, ranks.get(i).and_then(Value::as_f64).unwrap_or_default())
            } else if let Some(b) = key.as_bool() {
                (3, if b { 1. } else { 0. })
            } else {
                (4, 0.)
            };
            (i, kind, number)
        })
        .collect::<Vec<_>>();
    rows.sort_by(|(_, ka, a), (_, kb, b)| {
        let cmp = ka
            .cmp(kb)
            .then_with(|| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        if ascending == false && *ka != 4 && *kb != 4 {
            cmp.reverse()
        } else {
            cmp
        }
    });
    Ok(Value::Array(
        rows.into_iter().map(|(i, _, _)| json!(i)).collect(),
    ))
}

fn raw(state: &Value) -> &Value {
    state.get("rawValue").unwrap_or(&state["value"])
}

pub(super) fn changes(rows: &[Value], order: &[Value], bounds: &Value) -> Reply {
    let row = super::formula::integer(&bounds["firstDataRow"])?;
    let col = super::formula::integer(&bounds["startColumn"])?;
    if rows.len() != order.len() || rows.len() > 200_000 {
        return Err("Invalid sort range".into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (offset, index) in order.iter().enumerate() {
        let idx = index
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Invalid sort index")?;
        if !seen.insert(idx) {
            return Err("Repeated sort index".into());
        }
        let source = array(rows.get(idx).ok_or("Invalid sort index")?);
        let target = array(rows.get(offset).ok_or("Invalid sort index")?);
        for (column, (from, to)) in source.iter().zip(target).enumerate() {
            let before = raw(to);
            let after = raw(from);
            let equal = match (js_number(before), js_number(after)) {
                (Some(x), Some(y)) => x == y,
                _ => before == after,
            };
            if !equal {
                let address = format!(
                    "{}{}",
                    formula::label(col + column as i64),
                    row + offset as i64 + 1
                );
                out.push(json!({"address":address,"before":before,"after":after,"expectedValue":to["value"]}));
                if out.len() > 200_000 {
                    return Err("Too many sorted cells".into());
                }
            }
        }
    }
    Ok(Value::Array(out))
}
