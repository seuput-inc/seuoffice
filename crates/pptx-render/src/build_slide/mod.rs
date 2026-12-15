//! Slide composition, z-order and nested coordinate spaces.
mod shape;
mod table;
use crate::{
    coords::{n, px},
    render_tree::{array, copy, set, text},
    wire::{Host, arg, call},
};
use jscompat::{JsNum, Slot};
use jscompat::{math_cos, math_sin, value_truthy};
use pptx_engine::{
    background_promote::is_background_like_element,
    identity::{element_durable_id, group_child_durable_id},
    types::{ByteAnchor, SlideElement, SlideSize, TextElement},
};
use serde_json::{Value, json};

type ResultNode = Result<Value, String>;
struct Slide<'a> {
    host: &'a dyn Host,
    vp: Value,
    scale: f64,
    options: &'a Value,
    media: &'a Value,
    background: &'a Value,
    number: Option<String>,
    remaining: std::cell::Cell<usize>,
}

pub fn wire(name: &str, args: &[Value], host: &dyn Host) -> Option<ResultNode> {
    if name != "buildRenderSlide" {
        return None;
    }
    Some(build(arg(args, 0), arg(args, 1), arg(args, 2), host))
}

fn build(slide: &Value, size: &Value, options: &Value, host: &dyn Host) -> ResultNode {
    let mut result = call(
        "makeViewport",
        &[size.clone(), options["fitWidthPx"].clone()],
        host,
    )?;
    let ctx = Slide {
        remaining: std::cell::Cell::new(192 * 1024 * 1024),
        host,
        options,
        vp: result.clone(),
        scale: n(&result["scale"]),
        media: &options["media"],
        background: &slide["background"],
        number: options["slideNo"].as_f64().map(jscompat::number_to_string),
    };
    let mut nodes = vec![];
    let mut leading = true;
    let page = SlideSize {
        cx: JsNum(n(&size["cx"])),
        cy: JsNum(n(&size["cy"])),
    };
    for (decoration, key) in [(true, "decorations"), (false, "elements")] {
        for el in array(&slide[key]) {
            if !decoration && leading {
                leading = matches!(text(&el["type"]), "text" | "shape" | "picture")
                    && jscompat::reading_leniently(|| {
                        serde_json::from_value::<SlideElement>(el.clone())
                    })
                    .is_ok_and(|v| is_background_like_element(&v, &page))
            }
            let node = ctx.node(el, &Value::Null, None, 0, true)?;
            push(&mut nodes, node, decoration, !decoration && leading);
            if !decoration && el["type"] == "chart" {
                for overlay in array(&el["userShapes"]) {
                    push(
                        &mut nodes,
                        ctx.node(overlay, &Value::Null, None, 0, false)?,
                        true,
                        false,
                    );
                }
            }
        }
    }
    result["nodes"] = Value::Array(nodes);
    result["background"] = ctx.fill(ctx.background, &Value::Null)?;
    set(&mut result, "partPath", slide["path"].clone());
    if slide["bgOwn"] == true {
        result["bgOwn"] = json!(true)
    }
    if slide["masterSpHidden"] == true {
        result["bgGraphicsHidden"] = json!(true)
    }
    if pptx_engine::generate::read_slide_hidden_xml(text(&slide["bodyPrefix"])) {
        result["hidden"] = json!(true)
    }
    Ok(result)
}
fn push(nodes: &mut Vec<Value>, mut node: Value, decoration: bool, bg: bool) {
    if !node.is_object() || (decoration && node["type"] == "placeholder-chip") {
        return;
    }
    if decoration {
        node["decoration"] = json!(true)
    }
    if bg {
        node["background"] = json!(true)
    }
    nodes.push(node);
}
fn base(el: &Value, b: &Value, kind: &str) -> Value {
    let id = text(&el["id"]);
    json!({"id":format!("r_{id}"),"sourceId":id,"box":b,"type":kind})
}
fn chip(el: &Value, b: &Value, kind: &str) -> Value {
    let mut node = base(el, b, "placeholder-chip");
    node["kind"] = json!(kind);
    node["label"] = json!(match kind {
        "chart" => "Chart",
        "table" => "Table",
        "smartart" => "SmartArt",
        "ole" => "Embedded object",
        "connector" => "Connector",
        "media" => "Media",
        "unknown" => "Unsupported element",
        _ => kind,
    });
    node
}
impl Slide<'_> {
    fn fill(&self, f: &Value, frame: &Value) -> ResultNode {
        call(
            "resolveFill",
            &[
                f.clone(),
                self.vp.clone(),
                self.media.clone(),
                frame.clone(),
            ],
            self.host,
        )
    }
    fn layout(&self, body: &Value, w: f64, h: f64, trim: bool, sub: bool) -> ResultNode {
        let mut body = body.clone();
        if sub
            && let Some(num) = &self.number
            && let Some(paras) = body.get_mut("paragraphs").and_then(Value::as_array_mut)
        {
            for p in paras {
                if let Some(runs) = p.get_mut("runs").and_then(Value::as_array_mut) {
                    for r in runs.iter_mut().filter(|r| r["field"] == "slidenum") {
                        r["text"] = json!(num)
                    }
                }
            }
        }
        let mut input = json!({"boxWidthPx":w,"boxHeightPx":h,"vp":self.vp,"trimEdgeSpacing":trim});
        input["body"] = body;
        copy(
            &mut input,
            self.options,
            &["metrics", "media", "defaultEaLang", "segmentWords"],
        );
        crate::text_layout::layout(&input, self.host)
    }
    fn node(
        &self,
        el: &Value,
        parent: &Value,
        group: Option<&Value>,
        depth: usize,
        sub: bool,
    ) -> ResultNode {
        if depth > 48 {
            return Err("slide group nesting exceeds 48".into());
        }
        let b = call(
            "placeTransform",
            &[el["transform"].clone(), self.vp.clone(), parent.clone()],
            self.host,
        )?;
        let mut node = match text(&el["type"]) {
            "text" | "shape" => self.shape(el, &b, sub)?,
            "picture" => self.picture(el, &b)?,
            "table" => self.table(el, b)?,
            "group" => self.group(el, b, depth, sub, false)?,
            "chart" => self.chart(el, &b)?,
            "passthrough" if !array(&el["previewShapes"]).is_empty() => {
                self.group(el, b, depth, false, true)?
            }
            "passthrough" if el["previewPicture"].is_object() => {
                let mut p = el["previewPicture"].clone();
                p["id"] = el["id"].clone();
                let mut pic = self.picture(&p, &b)?;
                pic["ole"] = json!(true);
                if pic["fill"].is_null() {
                    pic["bgColor"] = json!("#FFFFFF")
                }
                pic
            }
            "passthrough" if el["noChip"] != true => chip(el, &b, text(&el["kind"])),
            _ => return Ok(Value::Null),
        };
        let own = identity(el);
        let durable = if let Some(group) = group {
            group_child_durable_id(&identity(group), &own)?
        } else {
            element_durable_id(&own)?
        };
        if let Some(id) = durable {
            node["durableId"] = Value::String(id)
        }
        if !matches!(text(&node["type"]), "group" | "table") {
            let mut bytes = self.remaining.get();
            crate::wire::charge(&node, &mut bytes, 0)?;
            self.remaining.set(bytes);
        }
        Ok(node)
    }
    fn group(&self, el: &Value, b: Value, depth: usize, sub: bool, preview: bool) -> ResultNode {
        let children = array(&el[if preview { "previewShapes" } else { "children" }]);
        let offset = &el["transform"]["offset"];
        let ch = &el["childOffset"];
        let [mut x, mut y] = ["x", "y"].map(|k| ch[k].as_f64().unwrap_or(n(&offset[k])));
        let [mut cx, mut cy] = ["cx", "cy"].map(|k| {
            if value_truthy(ch.get(k)) {
                n(&ch[k])
            } else {
                n(&offset[k])
            }
        });
        if preview {
            x = 0.;
            y = 0.;
            let mut bx = 0f64;
            let mut by = 0f64;
            for child in children {
                let t = &child["transform"];
                let o = &t["offset"];
                let th = n(&t["rot"]) / 60000. * std::f64::consts::PI / 180.;
                let (w, h) = (n(&o["cx"]) / 2., n(&o["cy"]) / 2.);
                let (c, s) = (math_cos(th), math_sin(th));
                bx = bx.max(n(&o["x"]) + w + ((w * c).abs() + (h * s).abs()));
                by = by.max(n(&o["y"]) + h + ((w * s).abs() + (h * c).abs()));
            }
            if bx > cx * 1.2 {
                cx = bx
            }
            if by > cy * 1.2 {
                cy = by
            }
        }
        let scale = |v: f64, k: &str| {
            let extent = px(v, self.scale);
            if extent > 0. { n(&b[k]) / extent } else { 1. }
        };
        let (sx, sy) = (scale(cx, "w"), scale(cy, "h"));
        let parent =
            json!({"x":-px(x,self.scale)*sx,"y":-px(y,self.scale)*sy,"scaleX":sx,"scaleY":sy});
        let mut result = base(el, &b, "group");
        let mut out = vec![];
        for child in children {
            push(
                &mut out,
                self.node(child, &parent, Some(el), depth + 1, sub)?,
                false,
                false,
            );
        }
        result["children"] = Value::Array(out);
        if (sx - 1.).abs() > 1e-6 {
            result["childScaleX"] = json!(sx)
        }
        if (sy - 1.).abs() > 1e-6 {
            result["childScaleY"] = json!(sy)
        }
        Ok(result)
    }
    fn chart(&self, el: &Value, b: &Value) -> ResultNode {
        let m = &el["chart"];
        let mut node = crate::build_chart::build(
            &[
                m.clone(),
                b.clone(),
                json!(self.scale),
                self.options["metrics"]["measure"].clone(),
                self.media.clone(),
            ],
            self.host,
        );
        if !node.is_object() {
            return Ok(chip(el, b, "chart"));
        }
        if let Value::Object(fields) = base(el, b, "chart") {
            for (key, value) in fields {
                node[key] = value
            }
        }
        if el["descr"] == "aislides-chart" {
            node["appCreated"] = json!(true)
        }
        copy(&mut node, el, &["redact"]);
        node["styleInfo"] = style(m);
        for (key, plot) in [("bgFill", false), ("plotFill", true)] {
            if m[key].is_null() || (plot && !node["plotRect"].is_object()) {
                continue;
            }
            let f = self.fill(&m[key], &Value::Null)?;
            if f["kind"] != "none" {
                if plot {
                    node["plotRect"]["fill"] = f
                } else {
                    node["bgFill"] = f
                }
            }
        }
        if let Some(border) = m.get("border").filter(|v| v.is_object()) {
            node["border"] =
                json!({"color":border["color"],"widthPx":px(n(&border["widthEmu"]),self.scale)});
        }
        if let Some(lines) = node.get_mut("axisLines").and_then(Value::as_array_mut) {
            for l in array(&m["userLines"]) {
                let mut line = json!({"color":l["color"],"widthPx":px(n(&l["widthEmu"]),self.scale).max(0.75)});
                for (k, dim) in [("x1", "w"), ("x2", "w"), ("y1", "h"), ("y2", "h")] {
                    line[k] = json!(n(&l[k]) * n(&b[dim]))
                }
                lines.push(line);
            }
        }
        Ok(node)
    }
}
fn style(m: &Value) -> Value {
    let kind = match text(&m["kind"]) {
        "bar" if array(&m["series"]).iter().any(|s| s["plotKind"] == "line") => "comboBarLine",
        "bar" if matches!(text(&m["grouping"]), "stacked" | "percentStacked") => "barStacked",
        "bar" if m["pseudo3D"] == true => "bar3D",
        "pie" if n(&m["holePct"]) > 0. => "doughnut",
        "pie" if m["pseudo3D"] == true => "pie3D",
        "funnel" | "sunburst" => "unknown",
        other => other,
    };
    let pos = match m["legendPos"].as_str() {
        None => "none",
        Some("tr") => "r",
        Some(p) => p,
    };
    let mut out = json!({"kind":kind,"legendPos":pos,"dataLabels":value_truthy(m.get("dataLabels")),"gridlines":value_truthy(m["valAxis"].get("gridColor"))});
    copy(&mut out, m, &["title"]);
    for k in ["catAxis", "valAxis"] {
        if value_truthy(m[k].get("title")) {
            out[format!("{k}Title")] = m[k]["title"].clone()
        }
    }
    set(&mut out, "gapWidthPct", m["gapWidthPct"].clone());
    out
}

// Identity reads only the anchor and non-visual id. Avoid decoding siblings
// and child trees again for every group member.
fn identity(el: &Value) -> SlideElement {
    let xml = el["anchor"]["originalXml"].as_str();
    let id = match &el["nvId"] {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    };
    SlideElement::Text(Box::new(TextElement {
        anchor: Slot::maybe(xml.map(|s| ByteAnchor {
            sp_index: 0,
            range: [0; 2],
            gap_after: None,
            original_xml: s.into(),
        })),
        nv_id: Slot::maybe(id),
        ..TextElement::default()
    }))
}
