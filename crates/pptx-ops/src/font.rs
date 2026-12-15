//! PowerPoint's discrete size ladder and the separate one-point nudge.
use super::Value;

pub fn step(size: &Value, step: &Value, ladder: &[Value]) -> f64 {
    let from = size.as_f64().filter(|n| n.is_finite()).unwrap_or(18.);
    let grow = step
        .get("dir")
        .and_then(Value::as_f64)
        .is_some_and(|n| n > 0.);
    if step.get("mode").and_then(Value::as_str) != Some("ladder") {
        return (from + if grow { 1. } else { -1. }).clamp(1., 4000.);
    }
    let mut rungs = ladder.iter().filter_map(Value::as_f64);
    match grow {
        true if from >= 96. => (from + 8.).min(4000.),
        true if from < 8. => (from + 1.).min(8.),
        true => rungs.find(|n| *n > from).unwrap_or(18.),
        false if from > 96. => (from - 8.).max(96.),
        false if from <= 8. => (from - 1.).max(1.),
        false => rungs.rfind(|n| *n < from).unwrap_or(8.),
    }
}
