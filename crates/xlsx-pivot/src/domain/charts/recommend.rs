use super::*;
use jscompat::{date_parse, math_max};

const MONTHS: &str = "jan feb mar apr may jun jul aug sep oct nov dec january february march april june july august september october november december";

fn time_like(items: &[Value]) -> bool {
    if items.len() < 3 {
        return false;
    }
    let mut last = None;
    let mut dated = false;
    for value in items {
        let raw = Cell::from_json(value).js_string();
        let label = trim(&raw);
        let lower = label.to_lowercase();
        let name = lower.strip_suffix(['.', '\u{6708}']).unwrap_or(&lower);
        let is_month = MONTHS.split_ascii_whitespace().any(|m| m == name)
            || label.strip_suffix('\u{6708}').is_some_and(|n| {
                (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())
            });
        if is_month
            || matches!(lower.as_str(), "q1" | "q2" | "q3" | "q4")
            || (label.contains(['-', '/', '\u{5e74}']) && !date_parse(label).is_nan())
        {
            if last.is_some() {
                return false;
            }
            dated = true;
        } else {
            let year = to_number(label);
            if dated
                || year.fract() != 0.
                || !(1900.0..=2200.).contains(&year)
                || last.is_some_and(|n| n >= year)
            {
                return false;
            }
            last = Some(year);
        }
    }
    true
}

pub(super) fn years(parsed: &Value) -> bool {
    parsed["hasCategoryColumn"] != true
        && array(&parsed["series"]).len() >= 2
        && time_like(array(&parsed["series"][0]["values"]))
}

pub(super) fn recommend(values: &Value) -> Reply {
    let mut parsed = data::parse(values, false, None)?;
    if parsed.is_null() {
        return Ok(Value::Null);
    }
    if years(&parsed) {
        let next = data::parse(values, true, None)?;
        if !next.is_null() {
            parsed = next;
        }
    }
    let categories = array(&parsed["categories"]);
    let series = array(&parsed["series"]);
    let rows = categories.len();
    let count = series.len();
    let labelled = parsed["hasCategoryColumn"] == true;
    let time = labelled && time_like(categories);
    let positive = series.iter().all(|s| {
        array(&s["values"])
            .iter()
            .all(|v| js_number(v).is_some_and(|n| n >= 0.))
    });
    let long = labelled
        && categories
            .iter()
            .map(|v| text(v).encode_utf16().count())
            .sum::<usize>()
            > 12 * rows;
    let spread = |s: &Value| {
        array(&s["values"])
            .iter()
            .filter_map(js_number)
            .map(f64::abs)
            .fold(0., math_max)
    };
    let mixed = if let [a, b] = series {
        let (x, y) = (spread(a), spread(b));
        x > 0. && y > 0. && (x / y > 10. || y / x > 10.)
    } else {
        false
    };
    let mut items = Vec::<Value>::new();
    let mut add = |kind: &str, reason: &str| {
        if items.len() < 5 && items.iter().all(|v| v["kind"] != kind) {
            items.push(json!({"kind":kind,"reason":reason}))
        }
    };
    if !labelled && count >= 2 && rows >= 5 {
        add("scatter", "correlation")
    }
    if time {
        add("line", "time");
        if count > 1 && positive {
            add("area", "time")
        }
        if rows <= 12 {
            add("column", "time")
        }
    }
    if count == 1 && (2..=8).contains(&rows) && positive {
        add("pie", "proportion");
        add("doughnut", "proportion");
    }
    if mixed {
        add("combo", "mixedScales")
    }
    if long {
        add("bar", "longLabels")
    }
    if rows > 20 || count >= 4 {
        add("line", "manyPoints")
    }
    add("column", "comparison");
    add("bar", "comparison");
    if !time && (3..=8).contains(&rows) && (2..=3).contains(&count) {
        add("radar", "comparison")
    }
    add("line", "comparison");
    Ok(json!({"parsed":parsed,"items":items}))
}
