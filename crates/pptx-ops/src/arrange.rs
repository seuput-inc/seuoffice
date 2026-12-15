//! Slide-edge distribution and connectors attached to rotated shapes.
use super::{Value, items, json};
use jscompat::{math_cos, math_round, math_sin};

fn number(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or_default()
}

pub fn distribute(rects: &Value, size: &Value, horizontal: bool) -> Result<Value, String> {
    let rects = items(Some(rects));
    if rects.len() > 65_536 {
        return Err("too many rectangles".into());
    }
    let (axis, len, span) = if horizontal {
        ("x", "w", "cx")
    } else {
        ("y", "h", "cy")
    };
    let total = rects.iter().map(|r| number(r, len)).sum::<f64>();
    let gap = (number(size, span) - total) / (rects.len() + 1) as f64;
    let mut order = rects.iter().enumerate().collect::<Vec<_>>();
    order.sort_by(|(_, a), (_, b)| {
        number(a, axis)
            .partial_cmp(&number(b, axis))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out = vec![Value::Null; rects.len()];
    let mut cursor = gap;
    for (i, r) in order {
        if let Some(pos) = out.get_mut(i) {
            *pos = if horizontal {
                json!({"x":cursor,"y":number(r,"y")})
            } else {
                json!({"x":number(r,"x"),"y":cursor})
            };
        }
        cursor += number(r, len) + gap;
    }
    Ok(Value::Array(out))
}

fn midpoint(transform: &Value, side: &str) -> (f64, f64) {
    let o = transform.get("offset").unwrap_or(&Value::Null);
    let hx = number(o, "cx") / 2.;
    let hy = number(o, "cy") / 2.;
    let x = number(o, "x") + hx;
    let y = number(o, "y") + hy;
    let (dx, dy) = match side {
        "top" => (0., -hy),
        "bottom" => (0., hy),
        "left" => (-hx, 0.),
        _ => (hx, 0.),
    };
    let rad = (number(transform, "rot") / 60000.) * std::f64::consts::PI / 180.;
    let cos = math_cos(rad);
    let sin = math_sin(rad);
    (x + dx * cos - dy * sin, y + dx * sin + dy * cos)
}

pub fn connector(from: &Value, to: &Value, args: &[Value]) -> Value {
    let sides = ["top", "left", "bottom", "right"];
    let mut best = (f64::INFINITY, "right", "left");
    let pin = |i: usize| args.get(i).and_then(Value::as_str);
    for a in sides
        .into_iter()
        .filter(|s| pin(2).is_none_or(|side| side == *s))
    {
        let (x, y) = midpoint(from, a);
        for b in sides
            .into_iter()
            .filter(|s| pin(3).is_none_or(|side| side == *s))
        {
            let (u, v) = midpoint(to, b);
            let d = (x - u) * (x - u) + (y - v) * (y - v);
            if d < best.0 {
                best = (d, a, b)
            }
        }
    }
    let (_, a, b) = best;
    let (x, y) = midpoint(from, a);
    let (u, v) = midpoint(to, b);
    json!({"a":a,"b":b,"flipH":x>u,"flipV":y>v,"offset":{"x":math_round(x.min(u)),"y":math_round(y.min(v)),"cx":math_round((u-x).abs()),"cy":math_round((v-y).abs())}})
}

pub fn width(line: &Value) -> Value {
    let width = if let Some(v) = line.get("widthEmu") {
        math_round(v.as_f64().unwrap_or_default())
    } else if let Some(v) = line.get("widthPt") {
        math_round(v.as_f64().unwrap_or_default() * 12700.)
    } else {
        12700.
    };
    json!((width.is_finite() && width > 0.).then_some(width))
}
