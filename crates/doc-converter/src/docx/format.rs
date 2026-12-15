use super::*;
use docx_engine::symbol_fonts::{decode_symbol_text, is_symbol_font};

pub(super) fn align(a: &V) -> &'static str {
    match s(a) {
        "center" => "center",
        "right" | "end" => "right",
        "justify" | "both" => "justify",
        "distribute" => "distribute",
        _ => "left",
    }
}

pub(super) fn leader(v: &str) -> Option<&'static str> {
    Some(match v {
        "none" => "none",
        "dot" => "dot",
        "hyphen" => "dash",
        "underscore" => "solid",
        _ => return None,
    })
}

fn line(raw: f64) -> i64 {
    round(raw / 240. * 160.)
}

fn spacing(t: f64, size: f64) -> i64 {
    if size <= 0. {
        0
    } else {
        round(t / 20. / (size / 2.) * 100.).clamp(-50, 50)
    }
}

fn ratio(v: &V) -> i64 {
    round(v.as_f64().unwrap_or(100.)).clamp(50, 200)
}

pub(super) fn fill(c: &V) -> Option<String> {
    let c = s(c);
    (c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", c.to_ascii_lowercase()))
}

pub(super) fn color(c: &V) -> String {
    fill(c).unwrap_or_else(|| "#000000".to_owned())
}

fn highlight(c: &V) -> Option<&'static str> {
    Some(match s(c) {
        "yellow" => "#ffff00",
        "green" => "#00ff00",
        "cyan" => "#00ffff",
        "magenta" => "#ff00ff",
        "blue" => "#0000ff",
        "red" => "#ff0000",
        "darkBlue" => "#000080",
        "darkCyan" => "#008080",
        "darkGreen" => "#008000",
        "darkMagenta" => "#800080",
        "darkRed" => "#800000",
        "darkYellow" => "#808000",
        "darkGray" => "#808080",
        "lightGray" => "#c0c0c0",
        "black" => "#000000",
        "white" => "#ffffff",
        _ => return None,
    })
}

pub(super) fn unit(d: &V) -> Result<V, String> {
    let a = &d["a"];
    let b = &d["b"];
    Ok(match s(&d["unit"]) {
        "twips" => json!(hwp(n(a))),
        "para" => json!(para(n(a))),
        "half" => json!(round(n(a) * 50.)),
        "px" => json!(round(n(a) * 75.)),
        "line" => json!(line(n(a))),
        "spacing" => json!(spacing(n(a), n(b))),
        "ratio" => json!(ratio(a)),
        "rgb" => json!(fill(a).unwrap_or_else(|| s(b).to_owned())),
        "fill" => json!(fill(a)),
        "highlight" => json!(highlight(a)),
        _ => return Err("invalid_unit".into()),
    })
}

fn face(ea: &str) -> &str {
    match ea.to_ascii_lowercase().as_str() {
        "" | "calibri" | "calibri light" | "cambria" | "aptos" | "arial" | "times new roman"
        | "verdana" | "tahoma" | "georgia" | "segoe ui" | "helvetica" | "courier new"
        | "consolas" | "garamond" | "trebuchet ms" | "century gothic" | "book antiqua"
        | "liberation sans" | "liberation serif" | "liberation mono" => "함초롬바탕",
        _ => ea,
    }
}

pub(super) fn chars(run: &V) -> V {
    let e = &run["effective"];
    let prop = |key: &str| or(&e[key], &run[key]);
    let size = prop("sizeHalfPoints").as_f64().unwrap_or(20.);
    let fonts = &e["fonts"];
    let ea = face(run["eastAsiaFont"].as_str().unwrap_or_else(|| {
        if yes(&fonts["eaSlotEmpty"]) {
            ""
        } else {
            s(&fonts["eastAsia"])
        }
    }));
    let latin = s(or(&fonts["ascii"], &run["fontAscii"]));
    let script = s(or(&run["vertAlign"], &e["vertAlign"]));
    json!({
        "eastAsiaFace": ea,
        "latinFace": if latin.is_empty(){ea} else {latin},
        "size": round(size*50.),
        "bold": yes(prop("bold")),
        "italic": yes(prop("italic")),
        "underline": yes(prop("underline")),
        "strike": yes(prop("strike"))||run["dstrike"] == true,
        "script": if script.is_empty(){"normal"} else {script},
        "color": color(prop("color")),
        "shade": highlight(&run["highlight"]).map(str::to_owned).or_else(||fill(or(&run["shading"], &e["shading"]))),
        "spacing": spacing(n(prop("charSpacingTwips")),size),
        "ratio": ratio(&run["charScalePct"]),
    })
}

impl Context {
    pub(super) fn shape(&mut self, f: &V, at: &str, list: V) -> V {
        let e = &f["effective"];
        let prop = |key: &str| or(&e[key], &f[key]);
        let ind = &e["indent"];
        let left = n(or(&ind["left"], &f["indentLeft"]));
        let right = n(or(&ind["right"], &f["indentRight"]));
        let first = n(or(&ind["firstLine"], &f["indentFirstLine"]));
        let sp = &e["spacing"];
        let before = if yes(or(&sp["beforeAuto"], &f["spaceBeforeAuto"])) {
            280.
        } else {
            n(or(&sp["before"], &f["spaceBefore"]))
        };
        let after = if yes(or(&sp["afterAuto"], &f["spaceAfterAuto"])) {
            280.
        } else {
            n(or(&sp["after"], &f["spaceAfter"]))
        };
        if e["borders"]
            .as_object()
            .is_some_and(|b| b.values().any(yes))
            || yes(or(&e["shading"], &f["shadingFill"]))
        {
            self.note("para_border", at)
        }
        if yes(&f["dropCap"]) {
            self.note("text_effect", at)
        }
        let mut tabs = Vec::new();
        for stop in seq(prop("tabStops")) {
            if yes(&stop["rel"]) {
                continue;
            }
            let align = match s(&stop["val"]) {
                "clear" => continue,
                "left" | "start" => "left",
                "right" | "end" => "right",
                "center" => "center",
                "decimal" => "decimal",
                _ => {
                    self.note("tab_stop", at);
                    continue;
                }
            };
            let lead = leader(stop["leader"].as_str().unwrap_or("none")).unwrap_or_else(|| {
                self.note("tab_stop", at);
                "dot"
            });
            tabs.push(json!({"position": para(n(&stop["pos"])), "align": align, "leader": lead}));
        }
        tabs.sort_by_key(|t| t["position"].as_i64());
        let l = &sp["line"];
        let rule = s(or(&l["rule"], &f["lineRule"]));
        let line = if matches!(rule, "exact" | "atLeast") {
            json!({
                "kind": if rule == "exact"{"fixed"} else {"atLeast"},
                "value": para(or(&l["raw"], &f["lineRawTwips"]).as_f64().unwrap_or(240.)),
            })
        } else {
            let raw = l["raw"]
                .as_f64()
                .unwrap_or_else(|| round(f["lineSpacing"].as_f64().unwrap_or(1.) * 240.) as f64);
            json!({"kind": "percent", "percent": line(raw)})
        };
        json!({
            "align": align(prop("align")),
            "marginLeft": para(left+first.min(0.)),
            "marginRight": para(right),
            "indent": para(first),
            "before": para(before),
            "after": para(after),
            "line": line,
            "pageBreakBefore": yes(prop("pageBreakBefore")),
            "keepWithNext": yes(prop("keepNext")),
            "keepLines": yes(prop("keepLines")),
            "widowOrphan": prop("widowControl").as_bool().unwrap_or(true),
            "tabStops": tabs,
            "list": list,
        })
    }

    pub(super) fn list(&mut self, d: &V, r: &V, at: &str) -> V {
        if !r.is_object() {
            return V::Null;
        }
        let def = &d["numbering"][s(&r["numId"])];
        let levels = &def["levels"];
        let index = n(&r["ilvl"]) as usize;
        let level = &levels[index.to_string()];
        if level.is_null() || level["numFmt"] == "none" {
            return V::Null;
        }
        if index > 6 {
            self.note("numbering", at)
        }
        if level["numFmt"] == "bullet" {
            if !level["picBulletId"].is_null() {
                self.note("numbering", at)
            }
            let raw = s(&level["lvlText"]);
            let face = level["font"].as_str();
            let decoded = if is_symbol_font(face) {
                decode_symbol_text(face.unwrap_or_default(), raw, false)
            } else {
                Some(raw.to_owned())
            };
            let glyph = decoded
                .as_deref()
                .and_then(|g| g.chars().next())
                .filter(|g| !('\u{e000}'..='\u{f8ff}').contains(g))
                .unwrap_or('●');
            return json!({"kind": "bullet", "char": glyph, "level": index.min(6)});
        }
        let mut key = s(&def["abstractNumId"]).to_owned();
        if def["startOverrides"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
        {
            key.push('#');
            key.push_str(s(&def["numId"]))
        }
        if !self.numberings.contains_key(&key) {
            let mut texts = Vec::new();
            let mut formats = Vec::new();
            let start = or(&def["startOverrides"]["0"], &levels["0"]["start"])
                .as_f64()
                .unwrap_or(1.);
            for i in 0..7 {
                let current = &levels[i.to_string()];
                let fmt = s(&current["numFmt"]);
                if current.is_null() || matches!(fmt, "bullet" | "none") {
                    texts.push(format!("^{}. ", i + 1));
                    formats.push(0);
                    continue;
                }
                let shape = match fmt {
                    "decimal" => 0,
                    "decimalEnclosedCircle" => 1,
                    "upperRoman" => 2,
                    "lowerRoman" => 3,
                    "upperLetter" => 4,
                    "lowerLetter" => 5,
                    "ganada" => 8,
                    "chosung" => 10,
                    "koreanDigital" | "koreanCounting" | "koreanDigital2" => 12,
                    "ideographDigital" | "chineseCounting" | "japaneseCounting"
                    | "taiwaneseCounting" => 13,
                    "ideographTraditional" => 15,
                    "ideographZodiac" => 16,
                    _ => {
                        self.note("numbering", &format!("n{key}"));
                        0
                    }
                };
                if yes(&current["isLgl"]) || (i > 0 && n(&current["start"]) != 1.) {
                    self.note("numbering", &format!("n{key}"))
                }
                let mut chars = s(&current["lvlText"]).chars().peekable();
                let mut text = String::new();
                while let Some(c) = chars.next() {
                    text.push(
                        if c == '%' && chars.peek().is_some_and(char::is_ascii_digit) {
                            '^'
                        } else {
                            c
                        },
                    )
                }
                if current["suff"] != "nothing" {
                    text.push(' ')
                }
                texts.push(text);
                formats.push(shape);
            }
            self.numberings.insert(
                key.clone(),
                json!({"levelFormats": texts, "numberFormats": formats, "start": start}),
            );
        }
        json!({"kind": "number", "numbering": key, "level": index.min(6)})
    }
}
