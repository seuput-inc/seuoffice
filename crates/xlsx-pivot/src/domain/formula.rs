//! Unlike shared-formula materialization, copy/fill rewrites individual
//! broken references and continues. Structural moves ignore dollar anchors
//! and shrink a partially deleted span at the deleted endpoint.
use super::*;
use jscompat::{JsMatch, TryJsRegex, try_js_regex};

const ROWS: i64 = 1_048_576;
const COLUMNS: i64 = 16_384;

#[derive(Clone, Copy)]
struct Shift {
    row: bool,
    start: i64,
    delta: i64,
}

pub(super) fn integer(value: &Value) -> Result<i64, String> {
    value
        .as_i64()
        .filter(|n| i32::try_from(*n).is_ok())
        .ok_or_else(|| "Invalid grid coordinate".into())
}

pub(crate) fn column(s: &str) -> Result<i64, String> {
    let upper = trim(s).to_uppercase();
    if upper.is_empty() || !upper.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(format!("Invalid column label: {s}"));
    }
    let n = upper.bytes().try_fold(0_i64, |n, b| {
        n.checked_mul(26)?.checked_add(i64::from(b - 64))
    });
    n.map(|v| v - 1)
        .ok_or_else(|| format!("Invalid column label: {s}"))
}

pub(crate) fn label(mut n: i64) -> String {
    let mut out = String::new();
    while n >= 0 {
        out.insert(0, (65 + (n % 26) as u8) as char);
        n = n / 26 - 1;
    }
    out
}

fn spec(op: &Value) -> Result<Option<Shift>, String> {
    let name = text(&op["op"]);
    let (row, start) = match name {
        "insert_rows" | "delete_rows" => (true, integer(&op["row"])? - 1),
        "insert_cols" | "delete_cols" => (false, column(text(&op["column"]))?),
        _ => return Ok(None),
    };
    let count = integer(&op["count"])?;
    Ok(Some(Shift {
        row,
        start,
        delta: if name.starts_with("insert") {
            count
        } else {
            -count
        },
    }))
}

pub(super) fn spec_json(op: &Value) -> Reply {
    Ok(spec(op)?.map_or(
        Value::Null,
        |s| json!({"axis":if s.row{"row"}else{"column"},"start":s.start,"delta":s.delta}),
    ))
}

fn shifted(n: i64, start: i64, delta: i64) -> Option<i64> {
    if n < start {
        Some(n)
    } else if delta < 0 && n < start.saturating_sub(delta) {
        None
    } else {
        Some(n + delta)
    }
}

pub(super) fn index(n: &Value, spec: &Value) -> Reply {
    Ok(json!(shifted(
        integer(n)?,
        integer(&spec["start"])?,
        integer(&spec["delta"])?
    )))
}

#[derive(Clone, Copy)]
enum Move<'a> {
    Copy(i64, i64),
    Structural(Shift, bool, &'a str),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Cells,
    Rows,
    Columns,
}

impl Kind {
    fn pattern(self) -> &'static TryJsRegex {
        match self {
            Self::Cells => try_js_regex!(
                r"(?<![A-Za-z0-9_.$!])(?:(?:'((?:[^']|'')+)'|([A-Za-z0-9_.]+))!)?(\$?)([A-Z]{1,3})(\$?)([0-9]{1,7})(?::(\$?)([A-Z]{1,3})(\$?)([0-9]{1,7}))?(?![A-Za-z0-9(])",
                "i"
            ),
            Self::Columns => try_js_regex!(
                r"(?<![A-Za-z0-9_.$!:])(?:(?:'((?:[^']|'')+)'|([A-Za-z0-9_.]+))!)?(\$?)([A-Z]{1,3}):(\$?)([A-Z]{1,3})(?![A-Za-z0-9($!:])",
                "i"
            ),
            Self::Rows => try_js_regex!(
                r"(?<![A-Za-z0-9_.$!:])(?:(?:'((?:[^']|'')+)'|([A-Za-z0-9_.]+))!)?(\$?)([0-9]{1,7}):(\$?)([0-9]{1,7})(?![A-Za-z0-9($!:])"
            ),
        }
    }
}

impl Move<'_> {
    fn active(self, row: bool) -> bool {
        match self {
            Self::Copy(r, c) => {
                if row {
                    r != 0
                } else {
                    c != 0
                }
            }
            Self::Structural(s, ..) => s.row == row,
        }
    }

    fn rewrite(self, m: &JsMatch<'_>, kind: Kind, error: &mut bool) -> String {
        let sheet = m
            .get(1)
            .map(|v| v.replace("''", "'"))
            .or_else(|| m.get(2).map(str::to_owned));
        if let Self::Structural(_, local, target) = self
            && !sheet.is_some_and(|s| s.to_lowercase() == target)
            && (m.get(1).is_some() || m.get(2).is_some() || !local)
        {
            return m.as_str().to_owned();
        }
        let prefix = m
            .get(1)
            .map(|q| format!("'{q}'!"))
            .or_else(|| m.get(2).map(|s| format!("{s}!")))
            .unwrap_or_default();
        let stride = if kind == Kind::Cells { 4 } else { 2 };
        let span = m.get(3 + stride).is_some();
        let mut deleted = 0;
        let endpoint = |second: bool, deleted: &mut usize| -> Option<String> {
            let mut result = String::new();
            let mut offset = if second { 3 + stride } else { 3 };
            for row in [false, true] {
                if (row && kind == Kind::Columns) || (!row && kind == Kind::Rows) {
                    continue;
                }
                let anchor = m.get(offset)?;
                let value = m.get(offset + 1)?;
                offset += 2;
                result.push_str(anchor);
                let limit = if row { ROWS } else { COLUMNS };
                let n = if row {
                    value.parse::<i64>().ok()? - 1
                } else {
                    column(value).ok()?
                };
                let moved = match self {
                    Self::Copy(r, c) => {
                        if anchor == "$" && kind != Kind::Cells {
                            result.push_str(&value.to_ascii_uppercase());
                            continue;
                        }
                        let next = if anchor == "$" {
                            n
                        } else if row {
                            n + r
                        } else {
                            n + c
                        };
                        if !(0..limit).contains(&next) {
                            return None;
                        }
                        next
                    }
                    Self::Structural(s, ..) if s.row == row => match shifted(n, s.start, s.delta) {
                        Some(v) if v >= limit => return None,
                        Some(v) => v,
                        None => {
                            *deleted += 1;
                            s.start - i64::from(second)
                        }
                    },
                    _ => n,
                };
                if row {
                    result.push_str(&(moved + 1).to_string())
                } else {
                    result.push_str(&label(moved))
                }
            }
            Some(result)
        };
        let left = endpoint(false, &mut deleted);
        let right = if span {
            endpoint(true, &mut deleted)
        } else {
            Some(String::new())
        };
        if let (Some(a), Some(b)) = (left, right)
            && deleted <= usize::from(span)
        {
            if span {
                format!("{prefix}{a}:{b}")
            } else {
                format!("{prefix}{a}")
            }
        } else {
            *error = true;
            format!("{prefix}#REF!")
        }
    }

    fn segment(self, input: &str, error: &mut bool) -> Result<String, String> {
        let out = Kind::Cells
            .pattern()
            .try_replace_all(input, |m| self.rewrite(m, Kind::Cells, error))
            .map_err(|e| e.to_string())?;
        self.spans(out, error)
    }

    fn spans(self, mut out: String, error: &mut bool) -> Result<String, String> {
        for kind in [Kind::Columns, Kind::Rows] {
            if !out.contains(':') || !self.active(kind == Kind::Rows) {
                continue;
            }
            out = kind
                .pattern()
                .try_replace_all(&out, |m| self.rewrite(m, kind, error))
                .map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

// The cell matches are identical for every follower of a master. Scan each
// unprotected segment once and fan the matches out to the follower offsets.
// Whole-axis spans still see each follower's rewritten text in the same
// order as a scalar copy. Offsets of zero preserve the original spelling.
fn append_segment(input: &str, followers: &mut [(Move<'_>, String)]) -> Result<(), String> {
    let mut start = 0;
    let mut partial = vec![String::new(); followers.len()];
    for found in Kind::Cells.pattern().try_find_iter(input) {
        let m = found.map_err(|e| e.to_string())?;
        let unchanged = input
            .get(start..m.start())
            .ok_or("Invalid formula boundary")?;
        for ((movement, _), out) in followers.iter().zip(&mut partial) {
            out.push_str(unchanged);
            out.push_str(&movement.rewrite(&m, Kind::Cells, &mut false));
        }
        start = m.end();
    }
    let tail = input.get(start..).ok_or("Invalid formula boundary")?;
    for ((movement, out), mut segment) in followers.iter_mut().zip(partial) {
        if matches!(movement, Move::Copy(0, 0)) {
            out.push_str(input);
            continue;
        }
        segment.push_str(tail);
        out.push_str(&movement.spans(segment, &mut false)?);
    }
    Ok(())
}

pub(super) fn batch(input: &str, offsets: &[Value]) -> Reply {
    if offsets.len() > 4096
        || input.len() > 1_048_576
        || input.len().saturating_mul(offsets.len()) > 3 * 1_048_576
    {
        return Err("Shared formula batch too large".into());
    }
    let mut followers = Vec::with_capacity(offsets.len());
    for offset in offsets {
        let r = integer(&offset[0])?;
        let c = integer(&offset[1])?;
        followers.push((Move::Copy(r, c), String::new()));
    }
    let mut start = 0;
    for found in protected().try_find_iter(input) {
        let m = found.map_err(|e| e.to_string())?;
        append_segment(
            input
                .get(start..m.start())
                .ok_or("Invalid formula boundary")?,
            &mut followers,
        )?;
        for (_, out) in &mut followers {
            out.push_str(m.as_str())
        }
        start = m.end();
    }
    append_segment(
        input.get(start..).ok_or("Invalid formula boundary")?,
        &mut followers,
    )?;
    Ok(Value::Array(
        followers
            .into_iter()
            .map(|(_, s)| Value::String(s))
            .collect(),
    ))
}

fn protected() -> &'static TryJsRegex {
    // Skip string literals and a structured reference's bracketed headers.

    try_js_regex!(r#"(?:"(?:[^"]|"")*")|(?:(?<=[A-Za-z0-9_.])\[(?:[^\][]|\[[^\][]*\])*\])"#)
}

pub(super) fn rewrite(name: &str, args: &[Value]) -> Reply {
    let input = text(arg(args, 0));
    if input.len() > 1_048_576 {
        return Err("Formula too long".into());
    }
    let target = text(arg(args, 3)).to_lowercase();
    let movement = if name == "domain.offsetFormulaRefs" {
        let r = integer(arg(args, 1))?;
        let c = integer(arg(args, 2))?;
        if r == 0 && c == 0 {
            return Ok(input.into());
        }
        Move::Copy(r, c)
    } else {
        let Some(s) = spec(arg(args, 1))? else {
            return Ok(json!({"formula":input,"changed":false,"hasRefError":false}));
        };
        Move::Structural(s, arg(args, 2) == true, &target)
    };
    let mut start = 0;
    let mut out = String::new();
    let mut error = false;
    for m in protected().try_find_iter(input) {
        let m = m.map_err(|e| e.to_string())?;
        out.push_str(
            &movement.segment(
                input
                    .get(start..m.start())
                    .ok_or("Invalid formula boundary")?,
                &mut error,
            )?,
        );
        out.push_str(m.as_str());
        start = m.end();
    }
    out.push_str(&movement.segment(
        input.get(start..).ok_or("Invalid formula boundary")?,
        &mut error,
    )?);
    match movement {
        Move::Copy(..) => Ok(Value::String(out)),
        Move::Structural(..) => Ok(json!({"formula":out,"changed":out!=input,"hasRefError":error})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_limits_follower_count_and_expanded_bytes_independently() -> Result<(), String> {
        let mut offsets = vec![json!([1, 1]); 4096];
        assert_eq!(
            batch("=A1", &offsets)?,
            Value::Array(vec![json!("=B2"); 4096])
        );
        offsets.push(json!([1, 1]));
        assert!(batch("=A1", &offsets).is_err());

        // A quoted string literal cannot change when its cell moves.
        let formula = format!("=\"{}\"", "가".repeat(255));
        let offsets = vec![json!([1, 1]); 4096];
        assert_eq!(
            batch(&formula, &offsets)?,
            Value::Array(vec![json!(formula); 4096])
        );
        assert!(batch(&format!("{formula}&A1"), &offsets).is_err());
        assert!(batch(&"가".repeat(349_526), &[json!([0, 0])]).is_err());
        Ok(())
    }

    #[test]
    fn batch_rejects_invalid_offsets_without_returning_partial_results() {
        for bad in [
            json!([1]),
            json!([0, 0.5]),
            json!([2_147_483_648_i64, 0]),
            Value::Null,
        ] {
            assert!(batch("=A1", &[json!([0, 1]), bad]).is_err());
        }
    }
}
