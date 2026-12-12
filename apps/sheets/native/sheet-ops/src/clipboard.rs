//! One clipboard codec for keyboard paste, the ribbon and Paste Special.
use serde::Deserialize;
use serde_json::Value;

pub(crate) mod formula;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Request {
    Serialize {
        rows: Vec<Vec<String>>,
    },
    Parse {
        text: String,
    },
    Table {
        text: String,
    },
    Html {
        rows: Vec<Vec<HtmlCell>>,
    },
    Shift {
        formula: String,
        rows: i32,
        columns: i32,
    },
}

pub(super) fn run(request: Value) -> Result<Value, String> {
    let request = serde_json::from_value(request).map_err(|error| error.to_string())?;
    Ok(match request {
        Request::Serialize { rows } => serialize(&rows).into(),
        Request::Parse { text } => parse(&text).into(),
        Request::Table { text } => table(&parse(&text)).into(),
        Request::Html { rows } => html_rows(rows)?.into(),
        Request::Shift {
            formula,
            rows,
            columns,
        } => formula::shift(&formula, rows, columns).into(),
    })
}

fn serialize(rows: &[Vec<String>]) -> String {
    let mut text = String::new();
    for (r, row) in rows.iter().enumerate() {
        if r != 0 {
            text.push('\n');
        }
        for (c, field) in row.iter().enumerate() {
            if c != 0 {
                text.push('\t');
            }
            if field.contains(['\t', '\n', '\r', '"']) {
                text.push('"');
                text.push_str(
                    &field
                        .replace("\r\n", "\n")
                        .replace('\r', "\n")
                        .replace('"', "\"\""),
                );
                text.push('"');
            } else {
                text.push_str(field);
            }
        }
    }
    text
}

// Only open a quoted field if a closing quote is followed by a separator
// or the end of input. A stray quote must not consume the rest of the grid.
fn quoted(field: &str) -> Option<(String, usize)> {
    let mut i = 1;
    while let Some(offset) = field[i..].find('"') {
        i += offset;
        match field.as_bytes().get(i + 1) {
            Some(b'"') => i += 2,
            None | Some(b'\t' | b'\n') => return Some((field[1..i].replace("\"\"", "\""), i + 1)),
            _ => return None,
        }
    }
    None
}

fn parse(text: &str) -> Vec<Vec<String>> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut rest = normalized.as_str();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    loop {
        let (value, end) = rest
            .starts_with('"')
            .then(|| quoted(rest))
            .flatten()
            .unwrap_or_else(|| {
                let end = rest.find(['\t', '\n']).unwrap_or(rest.len());
                (rest[..end].to_owned(), end)
            });
        row.push(value);
        match rest.as_bytes().get(end) {
            Some(b'\t') => (),
            _ => {
                rows.push(std::mem::take(&mut row));
                if end + 1 >= rest.len() {
                    break;
                }
            }
        }
        rest = &rest[end + 1..];
    }
    rows
}

// The grid's HTML import already handles merge conflicts, tiling, number
// formats and undo. Give it a table whose only markup is ours.
fn table(rows: &[Vec<String>]) -> String {
    let mut html = String::from("<table>");
    for row in rows {
        html.push_str("<tr>");
        for field in row {
            html.push_str("<td>");
            for ch in field.chars() {
                match ch {
                    '&' => html.push_str("&amp;"),
                    '<' => html.push_str("&lt;"),
                    '>' => html.push_str("&gt;"),
                    '\n' => html.push_str("<br>"),
                    _ => html.push(ch),
                }
            }
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    html
}

// The inert browser DOM decodes entities and supplies text and spans.
// Compute logical cell positions before transpose or values-only paste.
#[derive(Deserialize)]
struct HtmlCell(String, usize, usize);

fn html_rows(rows: Vec<Vec<HtmlCell>>) -> Result<Vec<Vec<String>>, String> {
    let height = rows.len();
    let mut grid = Vec::with_capacity(height);
    let mut occupied_until = Vec::new();
    for (r, cells) in rows.into_iter().enumerate() {
        let mut row = Vec::new();
        for HtmlCell(text, rowspan, colspan) in cells {
            while occupied_until.get(row.len()).is_some_and(|end| *end > r) {
                row.push(String::new());
            }
            let start = row.len();
            let end = start.saturating_add(colspan.max(1));
            // Count the expanded rectangle. A tiny table can claim huge spans.
            if end > 16_384 || end.saturating_mul(height) > 1_000_000 {
                return Err("Clipboard table is too large".into());
            }
            occupied_until.resize(end.max(occupied_until.len()), 0);
            let until = if rowspan == 0 {
                height
            } else {
                r.saturating_add(rowspan)
            };
            occupied_until[start..end].fill(until);
            row.push(text.replace("\r\n", "\n").replace('\r', "\n"));
            row.resize(end, String::new());
        }
        grid.push(row);
    }
    for row in &mut grid {
        row.resize(occupied_until.len(), String::new());
    }
    Ok(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quoted_fields_round_trip_with_empty_edge_cells() {
        let rows = json!([
            ["", "one\ttwo", "three\nfour", "say \"hi\""],
            ["", "", "", ""]
        ]);
        let text = run(json!({"kind":"serialize", "rows": rows})).unwrap();
        assert_eq!(
            text,
            "\t\"one\ttwo\"\t\"three\nfour\"\t\"say \"\"hi\"\"\"\n\t\t\t"
        );
        assert_eq!(run(json!({"kind":"parse","text":text})).unwrap(), rows);
    }

    #[test]
    fn preserve_newlines_inside_fields_and_ignore_one_record_terminator() {
        let text = "\"a\r\nb\r\"\t2\r\n\"a\tb\"\t\r\n";
        assert_eq!(
            run(json!({"kind":"parse","text":text})).unwrap(),
            json!([["a\nb\n", "2"], ["a\tb", ""]])
        );
    }

    #[test]
    fn tsv_paste_handles_literal_markup_and_keeps_cell_boundaries() {
        let text = "\t\"a\nb\"\t<b>&\r\n";
        assert_eq!(
            run(json!({"kind":"table","text":text})).unwrap(),
            "<table><tr><td></td><td>a<br>b</td><td>&lt;b&gt;&amp;</td></tr></table>"
        );
    }

    #[test]
    fn html_table_preserves_span_positions_and_rejects_excessive_expansion() {
        let cells = json!([[["a", 2, 1], ["b", 1, 2]], [["c", 1, 1], ["d", 1, 1]]]);
        assert_eq!(
            run(json!({"kind":"html","rows":cells})).unwrap(),
            json!([["a", "b", ""], ["", "c", "d"]])
        );
        let too_wide = json!([[["x", 1, 16385]]]);
        assert!(run(json!({"kind":"html","rows":too_wide})).is_err());
    }

    #[test]
    fn shifts_mixed_references_and_respects_strings_and_names() {
        let formula =
            r#"=A1+$B3+C$8+$D$4+SUM('Test 2'!$C4:F5)+LOG10(A1)+Q1!B3+LEN("A1")+Items[A1]"#;
        assert_eq!(
            run(json!({"kind":"shift","formula":formula,"rows":2,"columns":3})).unwrap(),
            r#"=D3+$B5+F$8+$D$4+SUM('Test 2'!$C6:I7)+LOG10(D3)+Q1!E5+LEN("A1")+Items[A1]"#
        );
    }
}
