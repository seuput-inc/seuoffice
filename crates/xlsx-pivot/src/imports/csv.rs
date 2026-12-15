//! Parse complete rows from a bounded window. If the window ends inside a
//! record, the host resubmits just that suffix, extending it as necessary.
//! The summary pass never materializes a grid, even for delimiter detection.
use super::{COLS, ROWS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn sniff(input: &str) -> Value {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    if text
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sep="))
        && let Some(rest) = text.get(4..)
        && let Some(ch) = rest.chars().next()
        && ch.len_utf16() == 1
        && !matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}')
        && let Some(tail) = rest.strip_prefix(ch)
        && let Some(body) = tail
            .strip_prefix("\r\n")
            .or_else(|| tail.strip_prefix('\n'))
    {
        return json!({"declared":ch, "delimiter":ch, "skip":input.encode_utf16().count() - body.encode_utf16().count()});
    }
    let (mut commas, mut semis, mut tabs) = (0, 0, 0);
    let mut quoted = false;
    for line in jscompat::prefix_utf16(input, 65536).split('\n').take(20) {
        for ch in line.chars() {
            match ch {
                '"' => quoted = !quoted, // doubled quotes toggle twice
                ',' if !quoted => commas += 1,
                ';' if !quoted => semis += 1,
                '\t' if !quoted => tabs += 1,
                _ => {}
            }
        }
    }
    let delimiter = if commas >= semis && commas >= tabs {
        ','
    } else if semis >= tabs {
        ';'
    } else {
        '\t'
    };
    json!({"delimiter":delimiter,"skip":0})
}

#[derive(Default, Deserialize, Serialize)]
struct Summary {
    count: usize,
    rows: usize,
    columns: usize,
    header: usize,
    widest: usize,
    last_width: usize,
    widths: BTreeMap<usize, usize>,
    dominant: usize,
    agree: bool,
}

impl Summary {
    fn record(&mut self, row: &[String], guard: bool) -> Result<bool, String> {
        if self.count >= ROWS {
            return Err(format!("CSV import rejected: too many rows (cap {ROWS})"));
        }
        self.count += 1;
        if self.count == 1 {
            self.header = row.len();
        }
        self.widest = self.widest.max(row.len());
        if guard && self.count > 1 && row.len() > 1 {
            let value = self.widths.entry(row.len()).or_default();
            *value = value.saturating_add(1);
            self.dominant = self.dominant.max(*value);
        }
        if let Some(column) = row.iter().rposition(|cell| !cell.is_empty()) {
            self.rows = self.count;
            self.columns = self.columns.max(column + 1);
            self.last_width = self.widest;
            self.agree = self.dominant >= 2 && self.dominant as f64 >= (self.rows - 1) as f64 * 0.6;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

fn push(row: &mut Vec<String>, field: &mut String) -> Result<(), String> {
    if row.len() >= COLS {
        return Err(format!(
            "CSV import rejected: too many columns (cap {COLS})"
        ));
    }
    row.push(std::mem::take(field));
    Ok(())
}

pub(super) fn scan(
    input: &str,
    delimiter: &str,
    last: bool,
    mode: &str,
    state: &Value,
) -> Result<Value, String> {
    // A long first record can require a larger window. Never fill the
    // remainder of that window with millions of small JSON records.
    const PAGE: usize = 256 * 1024;
    if input.len() > 24 * 1024 * 1024 + 4 {
        return Err("CSV import rejected: record too large".into());
    }
    let mut summary = if state.is_null() {
        Summary {
            columns: 1,
            ..Summary::default()
        }
    } else {
        serde_json::from_value(state.clone()).map_err(|e| e.to_string())?
    };
    let mut output = vec![];
    let mut finish = |row: &mut Vec<String>| -> Result<(), String> {
        let populated = summary.record(row, mode == "guard")?;
        if mode == "read" {
            // Empty rows are kept by width until a nonempty row follows.
            output.push(if populated {
                Value::Array(row.drain(..).map(Value::String).collect())
            } else {
                Value::from(row.len())
            });
        }
        row.clear();
        Ok(())
    };
    let delim = delimiter
        .chars()
        .next()
        .filter(|c| c.len_utf8() == delimiter.len() && c.len_utf16() == 1);
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = input.chars().peekable();
    let (mut offset, mut consumed) = (0usize, 0usize);
    let mut full = false;
    while let Some(ch) = chars.next() {
        offset += ch.len_utf16();
        if quoted {
            match ch {
                '"' if chars.next_if_eq(&'"').is_some() => {
                    offset += 1;
                    field.push('"');
                }
                '"' => quoted = false,
                '\r' => {
                    offset += usize::from(chars.next_if_eq(&'\n').is_some());
                    field.push('\n');
                }
                _ => field.push(ch),
            }
        } else if ch == '"' && field.is_empty() {
            quoted = true;
        } else if Some(ch) == delim {
            push(&mut row, &mut field)?;
        } else if matches!(ch, '\r' | '\n') {
            if ch == '\r' {
                if chars.peek().is_none() && !last {
                    break;
                }
                offset += usize::from(chars.next_if_eq(&'\n').is_some());
            }
            push(&mut row, &mut field)?;
            finish(&mut row)?;
            consumed = offset;
            if consumed >= PAGE {
                full = true;
                break;
            }
        } else {
            field.push(ch);
        }
    }
    if last && !full {
        if !field.is_empty() || !row.is_empty() {
            push(&mut row, &mut field)?;
            finish(&mut row)?;
        }
        consumed = offset;
    }
    let mut result = json!({"consumed":consumed,"state":summary});
    if let Value::Object(map) = &mut result {
        map.insert("batch".into(), Value::Array(output));
    }
    Ok(result)
}

/// Keep leading zeroes, phone numbers, and integers past Excel precision as text.
pub(super) fn numeric(text: &str) -> bool {
    let rest = text.strip_prefix('-').unwrap_or(text);
    if text.starts_with('+')
        || rest
            .strip_prefix('0')
            .and_then(|s| s.as_bytes().first())
            .is_some_and(u8::is_ascii_digit)
        || (rest.len() > 15 && !rest.contains(['.', 'e', 'E']))
    {
        return false;
    }
    text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// Only an exact ="..." with doubled quotes is unwrapped.
pub(super) fn quoted(text: &str) -> Option<String> {
    let body = text.strip_prefix("=\"")?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == '"' && chars.next() != Some('"') {
            return None;
        }
        out.push(c);
    }
    Some(out)
}
