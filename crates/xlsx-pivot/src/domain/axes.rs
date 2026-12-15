//! Excel's automatic axis spacing with explicit OOXML bounds taking priority.
use super::*;
use jscompat::{math_max, math_min, math_pow, number_truthy};

fn nice(value: f64) -> f64 {
    let mut exponent = value.log10().floor() - 1.;
    for _ in 0..8 {
        for base in [1., 2., 2.5, 5.] {
            let step = base * math_pow(10., exponent);
            let intervals = (value / step - 1e-9).ceil();
            if intervals <= 9. {
                return intervals * step;
            }
        }
        exponent += 1.;
    }
    value
}

fn auto_unit(span: f64) -> f64 {
    let mut exponent = span.log10().floor() - 1.;
    for _ in 0..6 {
        for base in [1., 2., 5.] {
            let unit = base * math_pow(10., exponent);
            if span / unit <= 10. + 1e-9 {
                return unit;
            }
        }
        exponent += 1.;
    }
    math_pow(10., span.log10().ceil())
}

fn ticks(min: f64, max: f64, unit: f64) -> Vec<Value> {
    if unit.is_finite() && unit > 0. {
        let count = (((max - min) / unit + 1e-6).floor() + 1.) as usize;
        let ticks: Vec<_> = (0..count.min(10_000))
            .map(|i| min + i as f64 * unit)
            .take_while(|n| *n <= max + unit * 1e-6)
            .map(|n| num(to_number(&format!("{n:.11e}"))))
            .collect();
        if ticks.len() >= 2 {
            return ticks;
        }
    }
    vec![num(min), num(max)]
}

pub(super) fn scatter(values: &Value, bounds: &Value) -> Value {
    let mut finite = array(values)
        .iter()
        .filter_map(js_number)
        .filter(|n| n.is_finite());
    let (low, high) = finite.next().map_or((0., 1.), |first| {
        finite.fold((first, first), |(a, b), n| (a.min(n), b.max(n)))
    });
    let min = js_number(&bounds["min"]).unwrap_or_else(|| if low >= 0. { 0. } else { -nice(-low) });
    let max = js_number(&bounds["max"]).unwrap_or_else(|| if high <= 0. { 0. } else { nice(high) });
    let max = if max > min { max } else { min + 1. };
    let ticks = match js_number(&bounds["majorUnit"]).filter(|v| number_truthy(*v)) {
        Some(unit) => ticks(min, max, unit),
        None => [0., 0.25, 0.5, 0.75, 1.]
            .map(|v| num(min + v * (max - min)))
            .to_vec(),
    };
    json!({"min":num(min),"max":num(max),"ticks":ticks})
}

pub(super) fn scale(high: &Value, bounds: &Value, low: &Value) -> Value {
    let high = js_number(high).unwrap_or_default();
    let low = js_number(low).filter(|n| n.is_finite()).unwrap_or_default();
    let floor = math_min(low, high);
    let explicit = js_number(&bounds["majorUnit"]);
    let min = js_number(&bounds["min"]).unwrap_or_else(|| {
        if floor >= 0. {
            0.
        } else if let Some(unit) = explicit.filter(|v| number_truthy(*v)) {
            -(-floor * 1.05 / unit).ceil() * unit
        } else {
            -nice(-floor * 1.05)
        }
    });
    let top = js_number(&bounds["max"]);
    let zero = top.is_none() && high <= 0.;
    let span = top.unwrap_or_else(|| if zero { 0. } else { math_max(high, min) }) - min;
    let (max, unit) = if span > 0. {
        let bumped = if top.is_none() && !zero {
            span * 1.05
        } else {
            span
        };
        let unit = explicit.unwrap_or_else(|| auto_unit(bumped));
        (
            top.unwrap_or_else(|| min + (bumped / unit - 1e-9).ceil() * unit),
            unit,
        )
    } else {
        (min + 1., 0.2)
    };
    json!({"min":num(min),"max":num(if max>min{max}else{min+unit}),"ticks":ticks(min,max,unit)})
}
