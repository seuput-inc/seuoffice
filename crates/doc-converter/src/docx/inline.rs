use super::*;
use docx_engine::parse::tables::hf_fields::{PAGE_MARK, SECTION_PAGES_MARK, TOTAL_PAGES_MARK};

pub(super) fn hidden(r: &V) -> bool {
    r["vanish"] == true && !yes(&r["noteRef"])
}

pub(super) fn text(t: &str, r: &V) -> V {
    json!({"kind": "text", "text": t, "chars": format::chars(r)})
}

fn picture(data: &V, w: &V, h: &V) -> Option<V> {
    let (kind, bytes) = s(data)
        .strip_prefix("data:image/")?
        .split_once(";base64,")?;
    let ext = match kind.to_ascii_lowercase().as_str() {
        "png" => "png",
        "jpeg" | "jpg" => "jpg",
        "gif" => "gif",
        "bmp" => "bmp",
        _ => return None,
    };
    let w = w.as_f64().unwrap_or(96.);
    let h = h.as_f64().unwrap_or(96.);
    Some(json!({
        "kind": "picture",
        "picture": {
            "bytes": bytes, "ext": ext,
            "width": round(w * 75.), "height": round(h * 75.),
            "widthPx": round(w).max(1), "heightPx": round(h).max(1),
        },
    }))
}

impl Context {
    pub(super) fn picture_block(
        &mut self,
        b: &V,
        at: &str,
        out: &mut Vec<V>,
    ) -> Result<(), String> {
        let Some(pic) = picture(&b["imageDataUrl"], &b["imageWidthPx"], &b["imageHeightPx"])
            .filter(|_| !yes(&b["brokenImage"]))
        else {
            self.note("picture", at);
            return Ok(());
        };
        self.charge(s(&pic["picture"]["bytes"]).len())?;
        if any(
            b,
            &[
                "imageWrap",
                "imageCrop",
                "imageRotDeg",
                "imageFlipH",
                "imageFlipV",
            ],
        ) {
            self.note("floating_picture", at)
        }
        let mut shape = self.shape(&b["anchorLine"]["format"], at, V::Null);
        shape["align"] = json!(format::align(&b["imageAlign"]));
        shape["before"] = json!(para(n(&b["imageParagraphSpaceBefore"])));
        shape["after"] = json!(para(n(&b["imageParagraphSpaceAfter"])));
        out.push(paragraph(shape, vec![pic]));
        Ok(())
    }

    pub(super) fn inlines(
        &mut self,
        d: &V,
        runs: &[V],
        at: &str,
        place: Place,
    ) -> Result<Vec<V>, String> {
        let mut out = Vec::new();
        for r in runs {
            if any(r, &["del", "ins", "rPrChange"]) {
                self.note("revision", at)
            }
            if yes(&r["del"]) {
                continue;
            }
            if hidden(r) {
                self.note("hidden_text", at);
                continue;
            }
            if yes(&r["noteRef"]) {
                if let Some(note) =
                    self.note_ref(d, &r["noteRef"], s(&r["text"]).trim(), at, place)?
                {
                    out.push(note)
                }
                continue;
            }
            if yes(&r["math"]) {
                self.note("equation", at);
                continue;
            }
            let image = &r["image"];
            if yes(image) {
                if yes(&image["rule"]) {
                    self.note("shape", at);
                    continue;
                }
                if let Some(pic) = picture(&image["dataUrl"], &image["widthPx"], &image["heightPx"])
                {
                    self.charge(s(&pic["picture"]["bytes"]).len())?;
                    if any(image, &["wrap", "rotDeg", "flipH", "flipV", "layers"]) {
                        self.note("floating_picture", at)
                    }
                    out.push(pic)
                } else {
                    self.note("picture", at)
                }
                continue;
            }
            if yes(&r["link"]) {
                self.note("hyperlink", at)
            }
            if any(
                r,
                &[
                    "refField",
                    "instrField",
                    "fldBeginXml",
                    "sdtCheckboxXml",
                    "zoteroFieldId",
                ],
            ) {
                self.note("field", at)
            }
            if any(r, &["ruby", "dstrike", "positionHalfPoints"])
                || r["caps"] == "small"
                || ["textEffect", "textOutline", "glow", "em", "bdr"]
                    .iter()
                    .any(|k| !r[*k].is_null())
            {
                self.note("text_effect", at)
            }
            let raw = s(&r["text"]);
            let uppercase;
            let raw = if r["caps"] == "all" {
                uppercase = raw.to_uppercase();
                &uppercase
            } else {
                raw
            };
            let chars = format::chars(r);
            let cost = 384 + s(&chars["eastAsiaFace"]).len() + s(&chars["latinFace"]).len();
            self.charge(raw.len())?;
            if place == Place::Header {
                let clean = raw.replace('\u{c}', "");
                let mut rest = clean.as_str();
                while let Some(i) = rest.find([PAGE_MARK, TOTAL_PAGES_MARK, SECTION_PAGES_MARK]) {
                    if i > 0 {
                        self.charge(cost)?;
                        out.push(json!({"kind": "text", "text": &rest[..i], "chars": chars}))
                    }
                    let field = if rest[i..].starts_with(PAGE_MARK) {
                        "page"
                    } else {
                        "pageCount"
                    };
                    self.charge(cost)?;
                    out.push(json!({"kind": "field", "field": field, "chars": chars}));
                    rest = &rest[i + PAGE_MARK.len_utf8()..];
                }
                if !rest.is_empty() {
                    self.charge(cost)?;
                    out.push(json!({"kind": "text", "text": rest, "chars": chars}))
                }
            } else {
                for (i, part) in raw.split('\u{c}').enumerate() {
                    if i > 0 && place == Place::Body {
                        self.charge(512)?;
                        out.push(json!({"kind": "pageBreak"}))
                    }
                    if !part.is_empty() {
                        self.charge(cost)?;
                        out.push(json!({"kind": "text", "text": part, "chars": chars}))
                    }
                }
            }
        }
        Ok(out)
    }

    fn note_ref(
        &mut self,
        d: &V,
        r: &V,
        mark: &str,
        at: &str,
        place: Place,
    ) -> Result<Option<V>, String> {
        let kind = s(&r["kind"]);
        let key = format!("{}{}", kind, s(&r["id"]));
        let notes = if kind == "footnote" {
            &d["footnotes"]
        } else {
            &d["endnotes"]
        };
        let Some(note) = self
            .notes
            .get(&key)
            .and_then(|&i| seq(notes).get(i))
            .filter(|_| place == Place::Body)
        else {
            self.note("note", &format!("{at}/{key}"));
            return Ok(None);
        };
        let reference = !yes(&note["noRefMark"]);
        let rich = &note["richParas"];
        let mut texts: Vec<String> = Vec::new();
        if rich.is_array() {
            for (i, runs) in seq(rich).iter().enumerate() {
                if seq(runs).iter().skip(usize::from(reference)).any(|run| {
                    any(run, &["bold", "italic", "underline", "strike"])
                        || yes(&run["color"]) && run["color"] != "auto"
                }) {
                    self.note("note_format", &key)
                }
                let mut text = String::new();
                for run in seq(runs).iter().skip(usize::from(reference && i == 0)) {
                    if !yes(&run["del"]) {
                        self.charge(s(&run["text"]).len())?;
                        text.push_str(s(&run["text"]))
                    }
                }
                self.charge(32)?;
                texts.push(text)
            }
        } else {
            let text = s(&note["text"]);
            self.charge(text.len())?;
            for t in text.split('\n') {
                self.charge(32)?;
                texts.push(t.to_owned())
            }
        }
        if let Some(first) = texts.first_mut() {
            let mut t = first.as_str();
            if reference && !rich.is_array() {
                t = t
                    .trim_start()
                    .trim_start_matches(|c: char| !c.is_whitespace())
            } else if !reference
                && !mark.is_empty()
                && let Some(rest) = t.strip_prefix(mark)
                && rest.starts_with(char::is_whitespace)
            {
                t = rest
            }
            *first = t.trim_start().to_owned();
        }
        Ok(Some(json!({"kind": "note", "note": kind, "paras": texts})))
    }
}
