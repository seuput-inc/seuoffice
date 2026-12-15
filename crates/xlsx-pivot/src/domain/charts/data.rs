use super::*;
use crate::wire::is_undefined;

fn blank(v: &Value) -> bool {
    v.is_null() || is_undefined(Some(v)) || v == ""
}

fn numeric(v: &Value) -> Option<f64> {
    js_number(v).or_else(|| {
        let s = trim(v.as_str()?);
        if s.is_empty() {
            return None;
        }
        let n = to_number(s);
        n.is_finite().then_some(n)
    })
}

fn named_offsets(columns: &[Value], area: &Value) -> Result<Vec<usize>, String> {
    if columns.len() < 2 {
        return Err(
            "add_chart columns needs a label column and at least one series column.".into(),
        );
    }
    if columns.len() > 16_384 {
        return Err("Too many named chart columns".into());
    }
    let mut seen = std::collections::HashSet::new();
    let start = area["startColumn"].as_u64().unwrap_or_default();
    let end = area["endColumn"].as_u64().unwrap_or_default();
    let mut offsets = Vec::new();
    for column in columns {
        let letter = text(column).to_uppercase();
        let (_, col) = point(trim(&format!("{letter}1")))?;
        let col = u64::from(col);
        if col < start || col > end {
            return Err(format!(
                "add_chart column {letter} lies outside the dataRange."
            ));
        }
        seen.insert(col);
        offsets.push((col - start) as usize);
    }
    if seen.len() != offsets.len() {
        return Err("add_chart columns must name distinct columns of the dataRange.".into());
    }
    Ok(offsets)
}

// Index the original grid in either orientation, without allocating a
// rectangular copy for sparse, ragged selections.
pub(super) fn parse(
    source: &Value,
    numeric_category: bool,
    named: Option<(&[Value], &Value)>,
) -> Reply {
    let offsets = named
        .map(|(cols, area)| named_offsets(cols, area))
        .transpose()?
        .unwrap_or_default();
    let rows = array(source);
    let cols = rows.first().map_or(0, |v| array(v).len());
    if cols == 0 || (named.is_some() && rows.len() < 2) {
        return if named.is_some() {
            Err(NO_NUMBERS.into())
        } else {
            Ok(Value::Null)
        };
    }
    let by_row = named.is_none() && cols > 1 && rows.len() <= cols;
    let (height, width) = if by_row {
        (cols, rows.len())
    } else {
        (rows.len(), cols)
    };
    if width > 16_384 {
        return Err("Chart selection too wide".into());
    }
    let cell = |r: usize, c: usize| -> &Value {
        let (y, x) = if by_row { (c, r) } else { (r, c) };
        rows.get(y)
            .and_then(|row| row.get(x))
            .unwrap_or(&Value::Null)
    };
    let is_label = |v: &Value| !blank(v) && numeric(v).is_none();
    let cross =
        height > 1 && width > 1 && blank(cell(0, 0)) && (1..width).all(|i| !blank(cell(0, i)));
    let header = named.is_some()
        || cross
        || (height > 1 && (usize::from(width > 1)..width).any(|i| is_label(cell(0, i))));
    let first = usize::from(header);
    let body = first..height.min(first + 500);
    let numbers = |col| body.clone().any(|i| numeric(cell(i, col)).is_some());
    let mut category = named.is_some()
        || (width > 1
            && (cross
                || body.clone().any(|i| is_label(cell(i, 0)))
                || numeric_category && numbers(0)));
    let series_at = |col: usize, index: usize| {
        let name = if header && !blank(cell(0, col)) {
            Cell::from_json(cell(0, col)).js_string()
        } else {
            format!("Series {}", index + 1)
        };
        let values = body
            .clone()
            .map(|i| num(numeric(cell(i, col)).unwrap_or_default()))
            .collect::<Vec<_>>();
        json!({"name":name,"column":col,"values":values})
    };
    let mut series = Vec::new();
    if let Some((columns, _)) = named {
        for (col, letter) in offsets.iter().zip(columns).skip(1).take(12) {
            if !numbers(*col) {
                return Err(format!(
                    "add_chart column {} has no numbers to chart.",
                    text(letter).to_uppercase()
                ));
            }
            series.push(series_at(*col, series.len()));
        }
    } else {
        for col in (usize::from(category)..width)
            .filter(|col| numbers(*col))
            .take(12)
        {
            series.push(series_at(col, series.len()));
        }
        if series.is_empty() && category && numbers(0) {
            category = false;
            series.push(series_at(0, 0));
        }
    }
    if series.is_empty() {
        return Ok(Value::Null);
    }
    let label = offsets.first().copied().unwrap_or_default();
    let categories = body
        .map(|i| {
            if category {
                Cell::from_json(cell(i, label)).string_or_empty()
            } else {
                (i - first + 1).to_string()
            }
        })
        .collect::<Vec<_>>();
    let mut out = json!({"byRow":by_row,"hasHeaderRow":header,"hasCategoryColumn":category,"categories":categories,"series":series});
    if named.is_some() {
        out["categoryColumnOffset"] = json!(label)
    }
    Ok(out)
}
