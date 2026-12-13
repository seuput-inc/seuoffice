//! Follow cells moved by a cut within one worksheet.
use crate::clipboard::formula::{Coordinate, Reference, rewrite};
use crate::rows::applies;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    start_row: i32,
    start_column: i32,
    end_row: i32,
    end_column: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Destination {
    start_row: i32,
    start_column: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    sheet_name: String,
    from: Source,
    to: Destination,
    formulas: Vec<(bool, String)>,
}

struct Axis {
    first: i32,
    last: i32,
    delta: i32,
    entire: bool,
}

impl Axis {
    fn new(start: i32, end: i32, target: i32, limit: i32) -> Result<Self, String> {
        if start < 0 || start > end || end >= limit || !(0..limit - (end - start)).contains(&target)
        {
            return Err("Invalid move bounds".into());
        }
        // A1 coordinates are one-based. The UI supplies zero-based offsets.
        Ok(Self {
            first: start + 1,
            last: end + 1,
            delta: target - start,
            entire: start == 0 && end == limit - 1,
        })
    }

    fn relocate(&self, coordinate: &mut Option<Coordinate>) -> Option<()> {
        let Some(c) = coordinate else {
            // B:C is enclosed only if every row moves, and similarly for 1:2.
            return self.entire.then_some(());
        };
        if !(self.first..=self.last).contains(&c.index) {
            return None;
        }
        // A cut moves the cell itself, including absolute references to it.
        c.index += self.delta;
        Some(())
    }
}

pub(super) fn run(request: Value) -> Result<Value, String> {
    let Request {
        sheet_name,
        from,
        to,
        formulas,
    } = serde_json::from_value(request).map_err(|e| e.to_string())?;
    if sheet_name.is_empty() {
        return Err("Missing sheet name".into());
    }
    let rows = Axis::new(from.start_row, from.end_row, to.start_row, 1_048_576)?;
    let columns = Axis::new(from.start_column, from.end_column, to.start_column, 16_384)?;
    let name = sheet_name.to_lowercase();
    let quoted = format!("'{}'", name.replace('\'', "''"));
    let relocate = |mut cell: Reference, output: &mut String| {
        rows.relocate(&mut cell.row)?;
        columns.relocate(&mut cell.column)?;
        cell.write(output, 0, 0)
    };
    let update = |(local, formula): (bool, String)| {
        Value::String(rewrite(&formula, |prefix, left, right| {
            if (rows.delta == 0 && columns.delta == 0) || !applies(prefix, local, &name, &quoted) {
                return None;
            }
            let mut output = String::new();
            relocate(left, &mut output)?;
            if let Some(other) = right {
                output.push(':');
                relocate(other, &mut output)?;
            }
            Some(output)
        }))
    };
    Ok(Value::Array(formulas.into_iter().map(update).collect()))
}

#[cfg(test)]
mod tests {
    use crate::dispatch;
    use serde_json::{Value, json};

    fn moved(sheet: &str, formulas: Value) -> Result<Value, String> {
        dispatch(
            &serde_json::to_vec(&json!(["move", {
                "sheetName": sheet,
                "from": {"startRow":1,"startColumn":1,"endRow":3,"endColumn":2},
                "to": {"startRow":0,"startColumn":3},
                "formulas": formulas
            }]))
            .unwrap(),
        )
    }

    #[test]
    fn follows_cells_even_with_anchors_and_preserves_sheet_spelling() {
        let formulas = json!([
            [true, "=B2+$B2+B$2+$B$2+D1+Other!B2"],
            [false, "=data!B2+Data!$B$2+'DATA'!$B2+B2"],
            [true, "=[Book]Data!B2+S1:Data!C4+MyData!B2+Tab[B2]+\"C4\""],
        ]);
        assert_eq!(
            moved("Data", formulas).unwrap(),
            json!([
                "=D1+$D1+D$1+$D$1+D1+Other!B2",
                "=data!D1+Data!$D$1+'DATA'!$D1+B2",
                "=[Book]Data!B2+S1:Data!C4+MyData!B2+Tab[B2]+\"C4\"",
            ])
        );
    }

    #[test]
    fn moves_complete_ranges_only_including_reversed_endpoints() {
        let formulas = json!([
            [true, "=SUM(B2:$C$4,$C4:B$2,A1:B2,B2:C5,B:C,2:3)"],
            [false, "=SUM('Bob''s Data'!C3:B2)+'Bob''s Data'!B2:D4"],
        ]);
        assert_eq!(
            moved("BOB's data", formulas).unwrap(),
            json!([
                "=SUM(D1:$E$3,$E3:D$1,A1:B2,B2:C5,B:C,2:3)",
                "=SUM('Bob''s Data'!E2:D1)+'Bob''s Data'!B2:D4",
            ])
        );
    }

    #[test]
    fn whole_columns_follow_a_cut_up_to_the_last_possible_column() {
        let mut request = json!({
            "sheetName": "Data",
            "from": {"startRow":0,"startColumn":1,"endRow":1048575,"endColumn":2},
            "to": {"startRow":0,"startColumn":16382},
            "formulas": [[true, "=SUM($B:C,B1048576,A:B,1:2)"]]
        });
        assert_eq!(
            super::run(request.clone()).unwrap(),
            json!(["=SUM($XFC:XFD,XFC1048576,A:B,1:2)"])
        );
        request["to"]["startColumn"] = json!(16383);
        assert!(super::run(request).is_err());
    }

    #[test]
    fn rejects_malformed_or_out_of_bounds_moves() {
        assert!(moved("", json!([])).is_err());
        for (start, end, target) in [(1, 0, 0), (-1, 0, 0), (0, 0, -1), (0, i32::MAX, 0)] {
            assert!(super::Axis::new(start, end, target, 1_048_576).is_err());
        }
    }
}
