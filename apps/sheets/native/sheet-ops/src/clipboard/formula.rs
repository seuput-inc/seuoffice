//! Translate relative A1 addresses on a copy. Keep strings, quoted sheet
//! names, structured references, function names and defined names intact.

const MAX_ROW: i32 = 1_048_576;
const MAX_COL: i32 = 16_384;

#[derive(Clone, Copy)]
pub(crate) struct Coordinate {
    pub(crate) absolute: bool,
    pub(crate) index: i32,
}

impl Coordinate {
    fn shifted(self, delta: i32, limit: i32) -> Option<i32> {
        let index = self
            .index
            .checked_add(if self.absolute { 0 } else { delta })?;
        (1..=limit).contains(&index).then_some(index)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Reference {
    pub(crate) column: Option<Coordinate>,
    pub(crate) row: Option<Coordinate>,
}

impl Reference {
    fn parse(token: &str) -> Option<Self> {
        let text = token.strip_prefix('$').unwrap_or(token);
        let letters = text.bytes().take_while(u8::is_ascii_alphabetic).count();
        let column = if letters == 0 {
            None
        } else {
            if letters > 3 {
                return None;
            }
            let index = text[..letters].bytes().fold(0, |value, letter| {
                value * 26 + i32::from(letter.to_ascii_uppercase() - b'A' + 1)
            });
            if index > MAX_COL {
                return None;
            }
            Some(Coordinate {
                absolute: token.starts_with('$'),
                index,
            })
        };
        let suffix = if column.is_some() {
            &text[letters..]
        } else {
            token
        };
        let row = if suffix.is_empty() {
            None
        } else {
            let digits = suffix.strip_prefix('$').unwrap_or(suffix);
            let index = digits.parse::<i32>().ok()?;
            if !(1..=MAX_ROW).contains(&index) {
                return None;
            }
            Some(Coordinate {
                absolute: suffix.starts_with('$'),
                index,
            })
        };
        Some(Self { column, row })
    }

    pub(crate) fn write(&self, output: &mut String, rows: i32, columns: i32) -> Option<()> {
        if let Some(column) = self.column {
            if column.absolute {
                output.push('$');
            }
            let mut n = column.shifted(columns, MAX_COL)?;
            let mut label = [0_u8; 3];
            let mut start = label.len();
            while n != 0 {
                n -= 1;
                start -= 1;
                label[start] = b'A' + (n % 26) as u8;
                n /= 26;
            }
            output.push_str(std::str::from_utf8(&label[start..]).ok()?);
        }
        if let Some(row) = self.row {
            if row.absolute {
                output.push('$');
            }
            output.push_str(&row.shifted(rows, MAX_ROW)?.to_string());
        }
        Some(())
    }
}

fn token(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '$' | '\\')
}

fn token_end(text: &str) -> usize {
    text.find(|ch| !token(ch)).unwrap_or(text.len())
}

fn quoted_end(text: &str, delimiter: char) -> usize {
    // An escaped quote closes one segment and opens the next.
    if delimiter != '[' {
        return text[1..].find(delimiter).map_or(text.len(), |i| i + 2);
    }
    let mut depth = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => (),
        }
    }
    text.len()
}

pub(super) fn shift(formula: &str, rows: i32, columns: i32) -> String {
    if rows == 0 && columns == 0 {
        return formula.to_owned();
    }
    rewrite(formula, |_, left, right| {
        let mut out = String::new();
        if left.write(&mut out, rows, columns).is_none()
            || right.is_some_and(|b| {
                out.push(':');
                b.write(&mut out, rows, columns).is_none()
            })
        {
            return Some("#REF!".to_owned());
        }
        Some(out)
    })
}

/// The visitor receives the original prefix, so it can check which sheet
/// the reference belongs to. Returning None keeps the original spelling.
pub(crate) fn rewrite(
    formula: &str,
    mut visit: impl FnMut(&str, Reference, Option<Reference>) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut rest = formula;
    while let Some(ch) = rest.chars().next() {
        if matches!(ch, '"' | '\'' | '[') {
            let end = quoted_end(rest, ch);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if token(ch) {
            let end = token_end(rest);
            let first = &rest[..end];
            let second = rest[end..]
                .strip_prefix(':')
                .map(|tail| &tail[..token_end(tail)]);
            let pair_end = end + second.map_or(0, |s| s.len() + 1);
            if rest[pair_end..].starts_with('!') {
                // A sheet qualifier (including a 3D qualifier such as S1:S2).
                out.push_str(&rest[..pair_end]);
                rest = &rest[pair_end..];
                continue;
            }
            let left = Reference::parse(first);
            let right = second.and_then(Reference::parse);
            // Only consume the colon if both endpoints form an A1 range.
            // INDEX and defined names can supply the other endpoint.
            let pair = left.zip(right).is_some_and(|(a, b)| {
                a.column.is_some() == b.column.is_some()
                    && a.row.is_some() == b.row.is_some()
                    && !rest[pair_end..].starts_with(['(', '['])
            });
            let len = if pair { pair_end } else { end };
            let reference = left.filter(|a| pair || (a.column.is_some() && a.row.is_some()));
            let right = right.filter(|_| pair);
            let replacement = reference
                .filter(|_| !rest[len..].starts_with(['!', '(', '[']))
                .and_then(|a| visit(&formula[..formula.len() - rest.len()], a, right));
            out.push_str(replacement.as_deref().unwrap_or(&rest[..len]));
            rest = &rest[len..];
        } else {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_the_reference_next_to_a_calculated_range_endpoint() {
        assert_eq!(
            shift("=SUM(A1:INDEX(A1:A5,3))+SUM(StartCell:C3)", 1, 2),
            "=SUM(C2:INDEX(C2:C6,3))+SUM(StartCell:E4)"
        );
        assert_eq!(shift("=SUM(S1:S2!A1)", 1, 2), "=SUM(S1:S2!C2)");
    }

    #[test]
    fn handles_axis_ranges_and_grid_limits() {
        assert_eq!(
            shift("=SUM(A:$Z,$2:5,XFD1,A1048576)", 2, 3),
            "=SUM(D:$Z,$2:7,#REF!,#REF!)"
        );
        assert_eq!(
            shift("=A1:B2+$A1+B$2+$A$1", -1, -1),
            "=#REF!+#REF!+A$2+$A$1"
        );
        assert_eq!(
            shift("=A1:B2+'A1''s'!A1+열A1+PI()", 1, 26),
            "=AA2:AB3+'A1''s'!AA2+열A1+PI()"
        );
    }
}
