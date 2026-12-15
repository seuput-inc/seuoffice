//! Lower Chromium measurements to a constructor tree. Binary screenshots stay
//! in the host, referenced by id, and are bound by the docx library adapter.
use serde_json::{Value as V, json};
use std::collections::HashSet;
mod cards;
mod document;
mod flow;
mod kpi;
mod shots;
mod tables;
mod text;
use document::*;
use text::*;

trait Field {
    fn s(&self, k: &str) -> &str;
    fn n(&self, k: &str) -> f64;
    fn num(&self, k: &str, d: f64) -> f64;
    fn or(&self, k: &str, d: f64) -> f64;
    fn b(&self, k: &str) -> bool;
    fn a(&self, k: &str) -> &[V];
    fn val(&self, k: &str) -> Option<&V>;
    fn set(&mut self, k: &str, v: V);
}
impl Field for V {
    fn s(&self, k: &str) -> &str {
        self[k].as_str().unwrap_or_default()
    }
    fn n(&self, k: &str) -> f64 {
        self.num(k, 0.)
    }
    fn num(&self, k: &str, d: f64) -> f64 {
        self[k].as_f64().unwrap_or(d)
    }
    fn or(&self, k: &str, d: f64) -> f64 {
        if self.n(k) == 0. { d } else { self.n(k) }
    }
    fn b(&self, k: &str) -> bool {
        self.val(k).is_some()
    }
    fn val(&self, k: &str) -> Option<&V> {
        self.get(k).filter(|v| match v {
            V::Null => false,
            V::Bool(b) => *b,
            V::Number(n) => n.as_f64() != Some(0.),
            V::String(s) => !s.is_empty(),
            _ => true,
        })
    }
    fn a(&self, k: &str) -> &[V] {
        self[k].as_array().map_or(&[], Vec::as_slice)
    }
    fn set(&mut self, k: &str, v: V) {
        if let Some(map) = self.as_object_mut() {
            map.insert(k.into(), v);
        }
    }
}
fn component(kind: &str, opts: V) -> V {
    let mut obj = json!({"$docx":kind});
    obj["options"] = opts;
    obj
}
fn para(opts: V) -> V {
    component("Paragraph", opts)
}
fn run(opts: V) -> V {
    component("TextRun", opts)
}
fn anchor(children: Vec<V>) -> V {
    para(json!({"children":children,"spacing":{"before":0,"after":0,"line":1,"lineRule":"exact"}}))
}
fn shade(color: &V) -> V {
    if color.as_str().is_some_and(|s| !s.is_empty()) {
        json!({"type":"clear","fill":color})
    } else {
        V::Null
    }
}
fn yes(b: bool) -> Option<bool> {
    b.then_some(true)
}
fn trim_end(children: &mut Vec<V>) {
    while children.len() > 1 && children.last().is_some_and(|x| x.b("gap")) {
        children.pop();
    }
    if children.last().is_none_or(|x| x["$docx"] != "Paragraph") {
        children.push(anchor(vec![]));
    }
}
fn round(v: f64) -> f64 {
    jscompat::math_round(v)
}

#[derive(Clone, Copy, Default)]
struct Layout {
    width: f64,
    force: bool,
    suppress: bool,
}
struct Generator<'a> {
    page: V,
    layout: Layout,
    floats: Vec<V>,
    images: HashSet<&'a str>,
    rules: &'a [V],
    list_id: usize,
    control_id: usize,
    bookmark_id: usize,
    fields: bool,
}
impl<'a> Generator<'a> {
    fn new(input: &'a V, settings: &V) -> Self {
        let page = context(settings, &input["options"]);
        let layout = Layout {
            width: page.n("contentDxa"),
            ..Layout::default()
        };
        Self {
            page,
            layout,
            floats: Vec::new(),
            images: input.a("images").iter().filter_map(V::as_str).collect(),
            rules: input.a("rules"),
            list_id: 0,
            control_id: 1000,
            bookmark_id: 0,
            fields: false,
        }
    }
    fn scale(&self) -> f64 {
        self.page.n("measurementScale")
    }
    fn tw(&self, n: f64) -> f64 {
        round(n * 15. * self.scale())
    }
    fn hp(&self, n: f64) -> f64 {
        round(n * 1.5 * self.page.n("fontScale"))
    }
    fn eighths(&self, n: f64) -> f64 {
        round(n * 6. * self.scale()).max(4.)
    }
    fn height(&self) -> f64 {
        self.page.n("pageHeightDxa")
            - self.page["pageMargins"].n("top")
            - self.page["pageMargins"].n("bottom")
    }
    fn has_image(&self, node: &V) -> bool {
        self.images.contains(node.s("shotId"))
    }
}

// Bound both the parsed tree and the potential expansion into runs, table
// grids and paragraph properties. Reject host constructor markers in page data.
fn validate(v: &V, depth: usize, budget: &mut usize) -> Result<(), String> {
    let cost = match v {
        V::Array(a) => a.len(),
        V::Object(o) => {
            if o.contains_key("$docx") || o.contains_key("__proto__") {
                return Err("invalid_ir".into());
            }
            if v.a("colWidths").len() > 512 || v.a("cells").len() > 512 || v.n("colspan") > 512. {
                return Err("limits_exceeded".into());
            }
            let grids = if v.b("splitPerRow") {
                v.a("rows").len() * v.a("colWidths").len()
            } else {
                0
            };
            let extra = v.s("text").matches(['\n', '\t']).count();
            let runs = v.a("runs").len() + v.a("lines").len() + v.a("items").len();
            let blocks =
                v.a("cells").len() + v.a("rows").len() + v.a("children").len() + v.a("ir").len();
            let styles = ["color", "highlight", "underlineColor", "href", "anchor"]
                .iter()
                .map(|k| v.s(k).len())
                .sum::<usize>()
                / 32;
            o.len()
                + grids
                + extra.saturating_mul(12 + styles).min(150_001)
                + runs * 6
                + blocks * 12
        }
        V::Number(n) if n.as_f64().is_some_and(|x| x.abs() > 1e12) => {
            return Err("limits_exceeded".into());
        }
        _ => 0,
    };
    if depth > 48 || cost > *budget {
        return Err("limits_exceeded".into());
    }
    *budget -= cost;
    match v {
        V::Array(a) => {
            for x in a {
                validate(x, depth + 1, budget)?
            }
        }
        V::Object(o) => {
            for (k, x) in o {
                if matches!(
                    k.as_str(),
                    "text"
                        | "color"
                        | "underlineColor"
                        | "highlight"
                        | "shading"
                        | "gapShading"
                        | "ambientShading"
                        | "alias"
                        | "href"
                        | "name"
                        | "anchor"
                        | "bold"
                        | "italic"
                        | "shotId"
                        | "rtl"
                        | "fontFamily"
                ) && (x.is_object() || x.is_array())
                {
                    return Err("invalid_ir".into());
                }
                if matches!(
                    k.as_str(),
                    "color" | "shading" | "gapShading" | "ambientShading"
                ) && x.as_str().is_some_and(|s| s.len() > 64)
                {
                    return Err("limits_exceeded".into());
                }
                if x.is_string()
                    && !matches!(k.as_str(), "text" | "value" | "description")
                    && x.as_str().is_some_and(|s| s.len() > 4096)
                {
                    return Err("limits_exceeded".into());
                }
                validate(x, depth + 1, budget)?
            }
        }
        _ => (),
    }
    Ok(())
}

pub fn convert(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > 8 << 20
        || input
            .iter()
            .filter(|&&b| matches!(b, b',' | b'[' | b'{'))
            .count()
            > 300_000
    {
        return Err("limits_exceeded".into());
    }
    let v: V = serde_json::from_slice(input).map_err(|_| "invalid_ir")?;
    validate(&v, 0, &mut 150_000)?;
    if v.a("rules").len() > 64
        || v.a("rules").iter().any(|p| {
            p[0].as_str().is_none_or(|s| s.len() > 512)
                || p[1].as_str().is_none_or(|s| s.len() > 128)
        })
    {
        return Err("invalid_ir".into());
    }
    let ir = v.a("ir");
    let settings = ir
        .iter()
        .find(|n| n["type"] == "docsettings")
        .unwrap_or(&v["settings"]);
    let mut g = Generator::new(&v, settings);
    let result = match v.s("op") {
        "document" => g.document(ir, settings),
        "shots" => shots::collect(ir)?,
        "context" => g.page,
        "color" => json!(color(&v["color"])),
        "background" => g.background(&v["node"], &v["context"]),
        "bookmark" => json!(bookmark(v.s("id"))),
        "east" => json!(Script::count(ir).east(v.s("lang"))),
        "bidi" => json!(bidi(v.s("lang"))),
        "font" => g.font(&v, v.b("run")),
        "tabs" => json!(tabs(v.n("contentDxa"), v.a("runs"))),
        "runs" => V::Array(g.runs(&v["node"], true)),
        _ => return Err("invalid_ir".into()),
    };
    serde_json::to_vec(&result).map_err(|_| "invalid_ir".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_oversized_or_forged_input_before_rendering() {
        let large =
            json!({"op":"document","ir":[{"type":"para","runs":[{"text":"\t".repeat(20000)}]}]});
        let forged =
            json!({"op":"document","ir":[{"type":"para","runs":[{"text":{"$docx":"Document"}}]}]});
        assert_eq!(
            convert(large.to_string().as_bytes()),
            Err("limits_exceeded".into())
        );
        assert_eq!(
            convert(forged.to_string().as_bytes()),
            Err("invalid_ir".into())
        );
    }
    #[test]
    fn collects_nested_shots_once_in_reading_order() {
        let ir = json!({
            "op": "shots",
            "ir": [{"type": "card", "children": [{"type": "table", "rows": [{"cells": [{"runs": [{"inlineImage": true, "shotId": "a"}]}]}]},{"type": "image", "shotId": "b"}]}],
        });
        assert_eq!(
            convert(ir.to_string().as_bytes()),
            Ok(json!([
                [0, "children", 0, "rows", 0, "cells", 0, "runs", 0],
                [0, "children", 1]
            ])
            .to_string()
            .into_bytes())
        );
    }
}
