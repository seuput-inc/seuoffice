//! Lower a Word model from docx-engine to an editable Hangul document.
//! Media and altChunk resolution use the host's existing parseDocx binding.
//! Only the host can create the rhwp document and obtain its dynamic IDs.
mod format;
mod inline;
mod table;
mod writer;

use serde_json::{Value as V, json};
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: &str = "limits_exceeded";
const MAX_INPUT: usize = 64 << 20;
const MAX_OUTPUT: usize = 96 << 20;

// Null also represents an omitted optional property of the Word model.
fn seq(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}

fn n(v: &V) -> f64 {
    v.as_f64().unwrap_or_default()
}

fn or<'a>(a: &'a V, b: &'a V) -> &'a V {
    if a.is_null() { b } else { a }
}

fn yes(v: &V) -> bool {
    match v {
        V::Bool(b) => *b,
        V::Null => false,
        V::Number(_) => n(v) != 0.,
        V::String(t) => !t.is_empty(),
        _ => true,
    }
}

fn any(v: &V, keys: &[&str]) -> bool {
    keys.iter().any(|k| yes(&v[*k]))
}

fn round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

fn hwp(t: f64) -> i64 {
    round(t * 5.)
}

fn para(t: f64) -> i64 {
    round(t * 10.)
}

fn paragraph(shape: V, inlines: Vec<V>) -> V {
    let mut p = json!({"kind": "para", "style": {"kind": "body"}});
    p["shape"] = shape;
    p["inlines"] = V::Array(inlines);
    p
}

#[derive(Default)]
struct Context {
    width: f64,
    notes: BTreeMap<String, usize>,
    numberings: BTreeMap<String, V>,
    losses: BTreeSet<(&'static str, String)>,
    // Limit repeated references and expansions before building the result.
    budget: usize,
}

impl Context {
    fn note(&mut self, feature: &'static str, at: &str) {
        self.losses.insert((feature, at.to_owned()));
    }

    fn charge(&mut self, size: usize) -> Result<(), String> {
        self.budget = self.budget.checked_sub(size).ok_or(LIMIT)?;
        Ok(())
    }

    fn document(&mut self, d: &V) -> Result<V, String> {
        // First definition wins when a malformed document repeats a note ID.
        for kind in ["footnote", "endnote"] {
            for (i, note) in seq(&d[format!("{kind}s")]).iter().enumerate() {
                self.notes
                    .entry(format!("{kind}{}", s(&note["id"])))
                    .or_insert(i);
            }
        }
        for (i, section) in seq(&d["sections"]).iter().enumerate() {
            let at = format!("s{i}");
            if i > 0 {
                self.note("section", &at)
            }
            if n(&section["columns"]) > 1. {
                self.note("columns", &at)
            }
            if yes(&section["lineNumbers"]) {
                self.note("line_numbers", &at)
            }
            if yes(&section["pageBorder"]) {
                self.note("page_border", &at)
            }
            if yes(&section["textDirection"]) && section["textDirection"] != "lrTb" {
                self.note("text_direction", &at)
            }
        }
        for comment in seq(&d["comments"]) {
            self.note("comment", &format!("c{}", s(&comment["id"])))
        }
        for i in 0..seq(&d["inks"]).len() {
            self.note("ink", &format!("i{i}"))
        }
        if any(d, &["watermarkText", "watermarkPicture"]) {
            self.note("watermark", "w")
        }
        if yes(&d["protection"]["enforced"]) {
            self.note("protection", "p")
        }
        let settings = &d["sections"][0];
        if !settings.is_object() {
            return Err("invalid_section".into());
        }
        self.width =
            (n(&settings["pageWidth"]) - n(&settings["marginLeft"]) - n(&settings["marginRight"]))
                .max(1.);
        let mut result = json!({"page": page(settings)});
        result["header"] = self.header_footer(d, "header")?;
        result["footer"] = self.header_footer(d, "footer")?;
        let mut body = Vec::new();
        let mut styles = Vec::new();
        for (i, b) in seq(&d["blocks"]).iter().enumerate() {
            let at = format!("b{i}");
            if any(
                b,
                &[
                    "blockRevision",
                    "moveRevision",
                    "paraMarkDel",
                    "paraMarkIns",
                    "paraMarkRPrChange",
                    "pPrChangeInfo",
                    "numberingChange",
                ],
            ) {
                self.note("revision", &at)
            }
            for j in 0..seq(&b["textboxes"]).len() {
                self.note("textbox", &format!("{at}/t{j}"))
            }
            if b["blockRevision"]["kind"] == "del" || b["moveRevision"] == "from" {
                continue;
            }
            let f = &b["format"];
            let contextual = or(
                &f["effective"]["contextualSpacing"],
                &f["contextualSpacing"],
            ) == true;
            let start = body.len();
            match s(&b["type"]) {
                "paragraph" | "heading" | "listItem" => self.paragraphs(d, b, &at, &mut body)?,
                "image" => self.picture_block(b, &at, &mut body)?,
                "table" => {
                    if yes(&b["table"]) {
                        body.push(self.table(d, &b["table"], &at, self.width, 0)?)
                    }
                }
                "passthrough" => self.passthrough(d, b, &at, &mut body)?,
                _ => return Err("unknown_block".into()),
            }
            styles.resize(body.len(), (&b["styleId"], contextual));
            self.charge((body.len() - start) * 512)?;
        }
        for (i, (_, contextual)) in styles.iter().enumerate() {
            if !contextual || body[i]["kind"] != "para" {
                continue;
            }
            if i > 0 && body[i - 1]["kind"] == "para" && styles[i - 1].0 == styles[i].0 {
                body[i]["shape"]["before"] = json!(0)
            }
            if i + 1 < body.len() && body[i + 1]["kind"] == "para" && styles[i + 1].0 == styles[i].0
            {
                body[i]["shape"]["after"] = json!(0)
            }
        }
        result["body"] = V::Array(body);
        result["numberings"] =
            V::Object(std::mem::take(&mut self.numberings).into_iter().collect());
        result["losses"] = json!(self.losses);
        Ok(result)
    }

    fn paragraphs(&mut self, d: &V, b: &V, at: &str, out: &mut Vec<V>) -> Result<(), String> {
        let f = &b["format"];
        let runs = seq(&b["runs"]);
        if yes(&f["effective"]["hidden"]) && !runs.is_empty() && runs.iter().all(inline::hidden) {
            self.note("hidden_text", at);
            return Ok(());
        }
        let list = self.list(d, or(&b["list"], &f["effective"]["list"]), at);
        let mut shape = self.shape(f, at, list);
        if !seq(&b["strayRuns"]).is_empty() {
            out.push(paragraph(
                shape.clone(),
                self.inlines(d, seq(&b["strayRuns"]), at, Place::Body)?,
            ))
        }
        let mut current = Vec::new();
        let mut flush = |shape: &V, current: &mut Vec<V>| {
            let mut p = paragraph(shape.clone(), std::mem::take(current));
            if b["type"] == "heading" && yes(&b["level"]) && !yes(&b["outlineOnly"]) {
                p["style"] = json!({"kind": "outline", "level": n(&b["level"]).clamp(1.,10.)});
            }
            out.push(p);
        };
        for inline in self.inlines(d, runs, at, Place::Body)? {
            if inline["kind"] == "pageBreak" {
                self.charge(512 + seq(&shape["tabStops"]).len() * 64)?;
                flush(&shape, &mut current);
                shape["pageBreakBefore"] = V::Bool(true);
            } else {
                current.push(inline)
            }
        }
        flush(&shape, &mut current);
        Ok(())
    }

    fn passthrough(&mut self, d: &V, b: &V, at: &str, out: &mut Vec<V>) -> Result<(), String> {
        if any(b, &["hidden", "invisibleMarker"]) {
            return Ok(());
        }
        let field = &b["fieldDisplay"];
        let label = s(&b["label"]);
        let mut shape = self.shape(&V::Null, "", V::Null);
        let mut runs = Vec::new();
        if field["kind"] == "pageBreak" || label == "Page break" {
            shape["pageBreakBefore"] = V::Bool(true);
        } else if field["kind"] == "tocLine" {
            self.note("toc", "toc");
            if yes(&field["deleted"]) {
                return Ok(());
            }
            let mut text = String::new();
            if yes(&field["num"]) {
                text.push_str(s(&field["num"]));
                text.push(' ')
            }
            text.push_str(s(&field["left"]));
            text.push('\t');
            text.push_str(s(&field["right"]));
            let leader = format::leader(s(&field["leader"])).unwrap_or("dot");
            shape["marginLeft"] = json!(para(((n(&field["level"]) - 1.) * 220.).max(0.)));
            shape["tabStops"] = json!([{"position":para(field["rightTabTwips"].as_f64().unwrap_or(self.width)),"align":"right","leader":leader}]);
            runs.push(inline::text(&text, &V::Null));
        } else if field["kind"] == "text" {
            self.note("field", at);
            if seq(&field["runs"]).is_empty() {
                if yes(&field["left"]) {
                    runs.push(inline::text(s(&field["left"]), &V::Null))
                }
            } else {
                for run in seq(&field["runs"]) {
                    if yes(&run["text"]) {
                        runs.push(inline::text(s(&run["text"]), run))
                    }
                }
            }
        } else {
            let dropped = if yes(&b["formulaDisplay"]) || label == "Equation" {
                Some("equation")
            } else if yes(&b["chartDisplay"]) {
                Some("chart")
            } else if any(b, &["diagramDisplay", "decorative"]) {
                Some("shape")
            } else if !seq(&b["textboxes"]).is_empty() {
                if !seq(&b["strayRuns"]).is_empty() {
                    out.push(paragraph(
                        shape,
                        self.inlines(d, seq(&b["strayRuns"]), at, Place::Body)?,
                    ))
                }
                return Ok(());
            } else if yes(&b["oleProgId"]) || label == "Embedded object" {
                Some("object")
            } else if yes(&b["brokenImage"]) {
                Some("picture")
            } else if label == "Hidden paragraph" {
                Some("hidden_text")
            } else if label == "Drawing object" {
                Some("shape")
            } else {
                None
            };
            if let Some(reason) = dropped {
                self.note(reason, at);
                return Ok(());
            }
            let text = s(&b["previewText"]).replace('\u{c}', "");
            if text.trim().is_empty() {
                self.note("object", at);
                return Ok(());
            }
            self.note("plain_paragraph", at);
            runs.push(inline::text(&text, &V::Null));
        }
        out.push(paragraph(shape, runs));
        Ok(())
    }

    fn header_footer(&mut self, d: &V, kind: &str) -> Result<V, String> {
        let item = |suffix: &str| &d[format!("{kind}{suffix}")];
        if yes(&d["titlePg"]) && yes(item("First"))
            || yes(&d["evenAndOddHeaders"]) && yes(item("Even"))
        {
            self.note("header_variant", kind)
        }
        if !seq(item("Images")).is_empty() {
            self.note("header_content", kind)
        }
        let mut story = Vec::new();
        let mut empty = true;
        for (i, p) in seq(item("Paras")).iter().enumerate() {
            let at = format!("{kind}/p{i}");
            if yes(&p["lineOnly"]) {
                self.note("header_content", &at);
                continue;
            }
            let cells = seq(&p["cells"]);
            if !cells.is_empty() || yes(&p["box"]) {
                self.note("header_content", &at)
            }
            let mut runs = Vec::new();
            if cells.is_empty() {
                runs = self.inlines(d, seq(&p["runs"]), &at, Place::Header)?
            } else {
                for (c, cell) in cells.iter().enumerate() {
                    if c > 0 {
                        runs.push(inline::text("\t", &V::Null))
                    }
                    for (j, pieces) in seq(&cell["paras"]).iter().enumerate() {
                        if j > 0 {
                            runs.push(inline::text(" ", &V::Null))
                        }
                        runs.extend(self.inlines(d, seq(pieces), &at, Place::Header)?);
                    }
                }
            }
            empty &= runs
                .iter()
                .all(|r| r["kind"] == "text" && s(&r["text"]).trim().is_empty());
            story.push(paragraph(self.shape(p, &at, V::Null), runs));
        }
        Ok(if empty { V::Null } else { V::Array(story) })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Body,
    Cell,
    Header,
}

fn page(t: &V) -> V {
    let width = n(&t["pageWidth"]);
    let height = n(&t["pageHeight"]);
    let top = n(&t["marginTop"]);
    let bottom = n(&t["marginBottom"]);
    let header = t["headerDist"].as_f64().unwrap_or(720.).min(top);
    let footer = t["footerDist"].as_f64().unwrap_or(720.).min(bottom);
    let gutter = if yes(&t["gutterAtTop"]) {
        0.
    } else {
        n(&t["gutter"])
    };
    json!({
        "width": hwp(width.min(height)),
        "height": hwp(width.max(height)),
        "landscape": width>height,
        "marginTop": hwp(header),
        "marginHeader": hwp(top-header),
        "marginBottom": hwp(footer),
        "marginFooter": hwp(bottom-footer),
        "marginLeft": hwp(n(&t["marginLeft"])-gutter),
        "marginRight": hwp(n(&t["marginRight"])),
        "marginGutter": hwp(gutter),
    })
}

pub fn convert(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > MAX_INPUT {
        return Err(LIMIT.into());
    }
    // A short array element can occupy many times its token length as a JSON
    // value. Count separators outside strings before materializing the tree.
    let mut quoted = false;
    let mut escaped = false;
    let mut tokens = 0;
    for &byte in input {
        if escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted && matches!(byte, b'[' | b'{' | b',') {
            tokens += 1;
            if tokens > 2_000_000 {
                return Err(LIMIT.into());
            }
        }
    }
    let mut d: V = serde_json::from_slice(input).map_err(|_| "invalid_model")?;
    let answer = if d["prepare"].is_object() {
        let mut plan = d["prepare"].take();
        writer::prepare(&mut plan)?;
        plan
    } else if d["unit"].is_string() {
        format::unit(&d)?
    } else {
        let mut cx = Context {
            budget: MAX_OUTPUT,
            ..Default::default()
        };
        let mut plan = cx.document(&d)?;
        // A host that is writing immediately needs only the final bindings.
        // Edited intermediate plans can be prepared separately above.
        if d["write"] == true {
            writer::prepare(&mut plan)?;
        }
        plan
    };
    let bytes = serde_json::to_vec(&answer).map_err(|_| "invalid_plan")?;
    if bytes.len() > MAX_OUTPUT {
        return Err(LIMIT.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_model_and_extreme_grid_are_refused() {
        assert_eq!(convert(b"{"), Err("invalid_model".to_owned()));
        let model = json!({
            "sections": [{}],
            "blocks": [{"type": "table", "table": {
                "rows": [[{"colSpan": 4_294_967_295_u64}, {"paras": ["x"]}]]
            }}]
        });
        assert_eq!(convert(model.to_string().as_bytes()), Err(LIMIT.into()));
    }

    #[test]
    fn arbitrary_css_cannot_enter_a_table() {
        let plan = json!({"prepare": {"body": [{
            "kind":"table",
            "rowHeights":[null],
            "colWidths":[1200],
            "cells":[{"row":0,"colSpan":1,"borders":{"top":{
                "style":"solid;display:none", "color":"#000000"
            }}}]
        }]}});
        assert_eq!(
            convert(plan.to_string().as_bytes()),
            Err("invalid_plan".into())
        );
    }

    #[test]
    fn repeated_notes_are_charged_for_each_use() {
        let doc = json!({
            "footnotes": [{"id": "1", "text": "1 A repeated note"}],
            "blocks": [{"type": "paragraph", "runs": [
                {"noteRef":{"id":"1", "kind":"footnote"}},
                {"noteRef":{"id":"1", "kind":"footnote"}}
            ]}],
            "sections": [{}],
        });
        let mut cx = Context {
            budget: 64,
            ..Default::default()
        };
        cx.notes.insert("footnote1".into(), 0);
        let runs = seq(&doc["blocks"][0]["runs"]);
        assert_eq!(cx.inlines(&doc, runs, "b0", Place::Body), Err(LIMIT.into()));
    }
}
