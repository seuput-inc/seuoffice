//! Edit scripts target the viewport. The engine expects document EMUs,
//! with group children converted against the group's live post-move box.
use super::{Value, items, json};
use jscompat::{math_round, value_truthy};

pub fn map(width: &Value, req: &Value) -> Result<Value, String> {
    let scale = req
        .get("fitWidthPx")
        .and_then(Value::as_f64)
        .unwrap_or_default()
        / (width.as_f64().unwrap_or_default() / 9525.);
    let slide = req.get("slideIndex");
    let mut ops = Vec::new();
    let boxes = items(req.get("boxes"));
    let edits = items(req.get("edits"));
    if boxes.len().saturating_add(edits.len().saturating_mul(2)) > 65_536 {
        return Err("too many edit script actions".into());
    }
    for child in [false, true] {
        for b in boxes
            .iter()
            .filter(|b| value_truthy(b.get("groupId")) == child)
        {
            let emu = |key: &str| {
                math_round((b.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN) / scale) * 9525.)
            };
            let geometry = json!({"x":emu("x"),"y":emu("y"),"cx":emu("w"),"cy":emu("h")});
            let mut op = json!({"op":"setTransform","target":{"slide":slide,"el":b.get("id")},"rotDeg":b.get("rotation")});
            if child {
                op["group"] = b.get("groupId").cloned().unwrap_or_default();
                op["absBox"] = geometry;
            } else {
                op["box"] = geometry
            }
            ops.push(op);
        }
    }
    for e in edits {
        let mut add = |name: &str, field: &str, payload: Value| {
            let mut op = json!({"op":name,"target":{"slide":slide,"el":e.get("id")}});
            if let Some(group) = e.get("groupId").filter(|g| value_truthy(Some(g))) {
                op["group"] = group.clone()
            }
            op[field] = payload;
            ops.push(op);
        };
        let field = |key: &str| e.get(key).cloned().unwrap_or_default();
        match e.get("kind").and_then(Value::as_str) {
            Some("text") => add("setText", "paragraphs", field("paragraphs")),
            Some("style") => {
                let mut font = e
                    .get("style")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let align = font.remove("align");
                if let Some(size) = font.remove("fontSize") {
                    font.insert("fontSizePt".into(), size);
                }
                if !font.is_empty() {
                    add("setFont", "font", Value::Object(font))
                }
                if value_truthy(align.as_ref()) {
                    add("setParagraphFormat", "format", json!({"align":align}))
                }
            }
            Some("fill") => add("setFill", "fill", field("fill")),
            _ => {
                let stroke = e.get("stroke").filter(|s| value_truthy(Some(s))).map(|s| {
                    let width = s.get("widthPt").and_then(Value::as_f64).unwrap_or(f64::NAN);
                    json!({"color":s.get("color"),"widthEmu":math_round(width*12700.)})
                });
                add("setStroke", "stroke", stroke.unwrap_or_default())
            }
        }
    }
    Ok(Value::Array(ops))
}
