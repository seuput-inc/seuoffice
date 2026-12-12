//! Shift unsaved formula text when rows or columns are inserted or removed.
use crate::clipboard::formula::{Coordinate, Reference, rewrite};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Edit {
    InsertRows,
    InsertCols,
    RemoveRows,
    RemoveCols,
}

impl Edit {
    fn coordinate(self, reference: &mut Reference) -> Option<&mut Coordinate> {
        match self {
            Self::InsertRows | Self::RemoveRows => reference.row.as_mut(),
            Self::InsertCols | Self::RemoveCols => reference.column.as_mut(),
        }
    }

    // A partially deleted range shrinks to its remaining cells. A reversed
    // range keeps its orientation and each endpoint keeps its own anchors.
    fn shift(self, a: &mut i32, b: &mut i32, start: i32, count: i32) -> bool {
        let (lo, hi) = if *a <= *b { (a, b) } else { (b, a) };
        if matches!(self, Self::InsertRows | Self::InsertCols) {
            if *lo >= start {
                *lo += count;
            }
            if *hi >= start {
                *hi += count;
            }
        } else {
            if *lo >= start {
                *lo = (*lo - count).max(start);
            }
            if *hi >= start {
                *hi = (*hi - count).max(start - 1);
            }
        }
        *lo <= *hi
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    kind: Edit,
    index: i32,
    count: i32,
    sheet_name: String,
    formulas: Vec<(bool, String)>,
}

pub(super) fn applies(prefix: &str, local: bool, name: &str, quoted: &str) -> bool {
    let Some(prefix) = prefix.strip_suffix('!') else {
        return local;
    };
    let sheet = if prefix.ends_with('\'') { quoted } else { name };
    // Examine the last qualifier only. Exclude external and 3D names and
    // matches inside a longer sheet name, including doubled apostrophes.
    let Some((offset, _)) = prefix.char_indices().rev().nth(sheet.chars().count() - 1) else {
        return false;
    };
    !prefix[..offset].ends_with(|ch: char| ch.is_alphanumeric() || "_.'\\]:".contains(ch))
        && prefix[offset..].to_lowercase() == sheet
}

pub(super) fn run(request: Value) -> Result<Value, String> {
    let Request {
        kind,
        index,
        count,
        sheet_name,
        formulas,
    } = serde_json::from_value(request).map_err(|e| e.to_string())?;
    if !(0..1_048_576).contains(&index)
        || !(1..=1_048_576).contains(&count)
        || sheet_name.is_empty()
    {
        return Err("Invalid structural shift".into());
    }
    let name = sheet_name.to_lowercase();
    let quoted = format!("'{}'", name.replace('\'', "''"));
    let shift = |(local, formula): (bool, String)| {
        Value::String(rewrite(&formula, |prefix, mut a, mut b| {
            if !applies(prefix, local, &name, &quoted) {
                return None;
            }
            let start = &mut kind.coordinate(&mut a)?.index;
            let mut single = *start;
            let end = match &mut b {
                Some(reference) => &mut kind.coordinate(reference)?.index,
                None => &mut single,
            };
            if (*start).max(*end) <= index {
                return None;
            }
            let mut output = String::new();
            if !kind.shift(start, end, index + 1, count)
                || a.write(&mut output, 0, 0).is_none()
                || b.is_some_and(|other| {
                    output.push(':');
                    other.write(&mut output, 0, 0).is_none()
                })
            {
                return Some("#REF!".into());
            }
            Some(output)
        }))
    };
    Ok(Value::Array(formulas.into_iter().map(shift).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shifted(kind: &str, index: usize, count: usize, formulas: Value) -> Value {
        run(json!({
            "kind":kind, "index":index, "count":count,
            "sheetName":"Bob's data", "formulas":formulas
        }))
        .unwrap()
    }

    #[test]
    fn inserts_move_even_absolute_references_but_only_on_the_target_sheet() {
        let source = json!([
            [true, "=SUM(A1:$B$5)+A2+LOG10(B4)+Other!A2+\"A2\""],
            [false, "=A2+'Bob''s data'!$B$3+Other!B2"],
            [false, "=Other!$A$5+A2"]
        ]);
        assert_eq!(
            shifted("insert-rows", 1, 2, source),
            json!([
                "=SUM(A1:$B$7)+A4+LOG10(B6)+Other!A2+\"A2\"",
                "=A2+'Bob''s data'!$B$5+Other!B2",
                "=Other!$A$5+A2"
            ])
        );
    }

    #[test]
    fn deleted_columns_shrink_ranges_or_leave_ref_errors() {
        let source = json!([
            [true, "=SUM(A1:B3)+SUM(C3:F4)+$B$4+$D5"],
            [true, "=SUM($B1:C9)+SUM(A1:$F$2)"]
        ]);
        assert_eq!(
            shifted("remove-cols", 1, 2, source),
            json!([
                "=SUM(A1:A3)+SUM(B3:D4)+#REF!+$B5",
                "=SUM(#REF!)+SUM(A1:$D$2)"
            ])
        );
    }

    #[test]
    fn undo_of_insert_restores_original_references() {
        let formula = "=A1+A3+SUM($B2:D$5)";
        let after = shifted("insert-cols", 1, 2, json!([[true, formula]]));
        assert_eq!(after, json!(["=A1+A3+SUM($D2:F$5)"]));
        assert_eq!(
            shifted("remove-cols", 1, 2, json!([[true, after[0]]])),
            json!([formula])
        );
    }
}
