//! Translate the host's parsed DOCX model. The host resolves images and
//! altChunks before calling this route.
use super::*;

fn entries(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn num(v: &V) -> f64 {
    v.as_f64().unwrap_or(0.)
}
fn points(v: &V) -> f64 {
    math_round(num(v) / 2.) / 10.
}
fn image(src: &V, w: &V, h: &V) -> V {
    let mut node = json!({"type":"image","attrs":{"src":src}});
    for (k, v) in [("width", w), ("height", h)] {
        if num(v) != 0. {
            node["attrs"][k] = json!(round(num(v)))
        }
    }
    node
}

fn full_width(c: char) -> bool {
    matches!(c as u32,0x1100..=0x11ff|0x2e80..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff|0xff00..=0xff60)
}

// CSS spacing on alternating Latin and Korean glyphs can turn one compact
// run into many independently styled nodes. Charge for copies before emission.
fn check_nodes(v: &V, hwp: bool, remaining: &mut usize) -> Result<(), String> {
    match v {
        V::Object(obj) => {
            if let Some(text) = v["text"].as_str() {
                let per_piece = 512
                    + s(&v["link"]["href"]).len()
                    + s(&v["font"]).len()
                    + s(&v["eastAsiaFont"]).len()
                    + s(&v["color"]).len();
                let vary = hwp && num(&v["charSpacingTwips"]) != 0.;
                let mut prev = None;
                for c in text.chars() {
                    let half = vary && !full_width(c);
                    if prev != Some(half) || c == '\n' {
                        *remaining = remaining.checked_sub(per_piece).ok_or(LIMIT)?;
                        prev = Some(half)
                    }
                }
            }
            for x in obj.values() {
                check_nodes(x, hwp, remaining)?
            }
        }
        V::Array(items) => {
            for x in items {
                check_nodes(x, hwp, remaining)?
            }
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn read(bytes: &[u8], hwp: bool) -> Result<Vec<u8>, String> {
    if bytes
        .iter()
        .filter(|b| matches!(b, b'{' | b'[' | b','))
        .take(2_000_001)
        .count()
        > 2_000_000
    {
        return Err(LIMIT.into());
    }
    let v: V = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    let mut budget = 96 * MIB;
    check_nodes(&v, hwp, &mut budget)?;
    let mut content = vec![];
    let mut skipped = 0;
    for b in entries(&v["blocks"]) {
        let node = match s(&b["type"]) {
            "table" if b["table"].is_object() => table(&b["table"], hwp),
            "image" if !s(&b["imageDataUrl"]).is_empty() => paragraph(
                &json!({"align":b["imageAlign"]}),
                vec![image(
                    &b["imageDataUrl"],
                    &b["imageWidthPx"],
                    &b["imageHeightPx"],
                )],
            ),
            "heading" | "paragraph" | "listItem" => {
                let mut node = paragraph(&b["format"], inline(entries(&b["runs"]), hwp));
                if b["type"] == "heading" {
                    node["type"] = json!("heading");
                    node["attrs"]["level"] = json!(val(&b["level"]).clamp(1, 6))
                }
                node
            }
            _ => {
                skipped += 1;
                continue;
            }
        };
        content.push(node)
    }
    if content.is_empty() {
        content.push(json!({"type":"paragraph"}))
    }
    let mut out = json!({"doc":{"type":"doc","content":content},"skipped":skipped});
    if let Some(sheet) = v.get("sheet") {
        for (k, key) in [
            ("width", "pageWidth"),
            ("height", "pageHeight"),
            ("marginTop", "marginTop"),
            ("marginRight", "marginRight"),
            ("marginBottom", "marginBottom"),
            ("marginLeft", "marginLeft"),
        ] {
            out["page"][format!("{k}Pt")] = json!(points(&sheet[key]))
        }
    }
    serde_json::to_vec(&out).map_err(|_| BAD.into())
}
fn paragraph(f: &V, content: Vec<V>) -> V {
    let mut node = json!({"type":"paragraph"});
    match s(&f["align"]) {
        "right" | "center" | "justify" => node["attrs"]["textAlign"] = f["align"].clone(),
        "distribute" => node["attrs"]["textAlign"] = json!("justify"),
        _ => (),
    }
    let mut css = vec![];
    for (key, style) in [
        ("lineRawTwips", "line-height"),
        ("spaceBefore", "margin-top"),
        ("spaceAfter", "margin-bottom"),
        ("indentLeft", "padding-left"),
        ("indentRight", "padding-right"),
        ("indentFirstLine", "text-indent"),
    ] {
        if key == "lineRawTwips" && !matches!(s(&f["lineRule"]), "exact" | "atLeast") {
            continue;
        }
        if num(&f[key]) != 0. {
            css.push(format!("{style}:{}pt", points(&f[key])))
        }
    }
    if !css.is_empty() {
        node["attrs"]["style"] = json!(css.join(";"))
    }
    if !content.is_empty() {
        node["content"] = V::Array(content)
    }
    node
}

fn marks(r: &V, double: bool) -> V {
    let mut out = vec![];
    for k in [
        "bold",
        "italic",
        "underline",
        "strike",
        "superscript",
        "subscript",
    ] {
        if match k {
            "superscript" | "subscript" => r["vertAlign"] == k,
            "strike" => r[k] == true || r["dstrike"] == true,
            _ => r[k] == true,
        } {
            out.push(json!({"type":k}))
        }
    }
    if let Some(href) = r["link"]["href"].as_str().filter(|s| !s.is_empty()) {
        out.push(json!({"type":"link","attrs":{"href":href}}))
    }
    let mut style = json!({});
    if let Some(color) = r["color"].as_str().filter(|s| !matches!(*s, "" | "auto")) {
        style["color"] = json!(format!("#{color}"))
    }
    if let Some(font) = r["eastAsiaFont"]
        .as_str()
        .or_else(|| r["font"].as_str())
        .filter(|s| !s.is_empty())
    {
        style["fontFamily"] = json!(font)
    }
    if num(&r["sizeHalfPoints"]) != 0. {
        style["fontSize"] = json!(format!("{}pt", num(&r["sizeHalfPoints"]) / 2.))
    }
    let spacing = num(&r["charSpacingTwips"]);
    if spacing != 0. {
        style["letterSpacing"] = json!(format!(
            "{}pt",
            math_round(spacing * if double { 10. } else { 5. }) / 100.
        ))
    }
    if style != json!({}) {
        out.push(json!({"type":"textStyle","attrs":style}))
    }
    if let Some(c) = r["shading"]
        .as_str()
        .or_else(|| r["highlight"].as_str())
        .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        out.push(json!({"type":"highlight","attrs":{"color":format!("#{c}")}}))
    }
    if out.is_empty() {
        V::Null
    } else {
        V::Array(out)
    }
}

fn inline(runs: &[V], hwp: bool) -> Vec<V> {
    let mut out = vec![];
    let mut text = String::new();
    let mut style = V::Null;
    let flush = |out: &mut Vec<V>, text: &mut String, style: &V| {
        if text.is_empty() {
            return;
        }
        let mut node = json!({"type":"text","text":std::mem::take(text)});
        if !style.is_null() {
            node["marks"] = style.clone()
        }
        out.push(node)
    };
    for r in runs {
        if r["vanish"] == true {
            continue;
        }
        let img = &r["image"];
        if !s(&img["dataUrl"]).is_empty() {
            flush(&mut out, &mut text, &style);
            out.push(image(&img["dataUrl"], &img["widthPx"], &img["heightPx"]))
        }
        let mut prev = None;
        for ch in s(&r["text"]).chars() {
            if ch == '\n' {
                flush(&mut out, &mut text, &style);
                out.push(json!({"type":"hardBreak"}));
                continue;
            }
            let double = hwp && num(&r["charSpacingTwips"]) != 0. && full_width(ch);
            if prev != Some(double) {
                let m = marks(r, double);
                if style != m {
                    flush(&mut out, &mut text, &style);
                    style = m
                }
                prev = Some(double)
            }
            text.push(ch)
        }
    }
    flush(&mut out, &mut text, &style);
    out
}

fn cell_css(c: &V) -> String {
    let mut css = vec![];
    if c["borders"].is_object() {
        for k in ["top", "right", "bottom", "left"] {
            let l = &c["borders"][k];
            let st = match s(&l["style"]) {
                "" | "nil" | "none" => {
                    css.push(format!("border-{k}:none"));
                    continue;
                }
                "dashed" => "dashed",
                "dotted" => "dotted",
                "double" | "thinThickSmallGap" | "thickThinSmallGap" => "double",
                _ => "solid",
            };
            let px = (math_round(l["szEighths"].as_f64().unwrap_or(4.) / 8. * (96. / 72.) * 10.)
                / 10.)
                .max(1.);
            let color = match s(&l["color"]) {
                "" | "auto" => "000",
                s => s,
            };
            css.push(format!("border-{k}:{px}px {st} #{color}"))
        }
    }
    match s(&c["vAlign"]) {
        "center" => css.push("vertical-align:middle".into()),
        "bottom" => css.push("vertical-align:bottom".into()),
        _ => (),
    }
    css.join(";")
}
fn cell_content(c: &V, hwp: bool) -> Vec<V> {
    let mut content = if let Some(ps) = c["richParas"].as_array() {
        ps.iter()
            .map(|p| paragraph(p, inline(entries(&p["runs"]), hwp)))
            .collect::<Vec<_>>()
    } else {
        entries(&c["paras"])
            .iter()
            .map(|t| paragraph(&V::Null, inline(&[json!({"text":t})], hwp)))
            .collect()
    };
    let len = content.len();
    let mut nested = entries(&c["nestedTables"])
        .iter()
        .enumerate()
        .map(|(i, t)| {
            (
                c["nestedTableAnchors"][i]
                    .as_u64()
                    .map_or(len, |v| (v as usize).min(len)),
                table(t, hwp),
            )
        })
        .collect::<Vec<_>>();
    nested.sort_by_key(|(i, _)| *i);
    for (i, t) in nested.into_iter().rev() {
        content.insert(i, t)
    }
    if content.is_empty() {
        content.push(json!({"type":"paragraph"}))
    }
    content
}
fn table(t: &V, hwp: bool) -> V {
    let widths = entries(&t["colWidthsTwips"])
        .iter()
        .map(|v| round(num(v) / 15.).max(1))
        .collect::<Vec<_>>();
    let mut rows = vec![];
    let mut spans = HashMap::<usize, usize>::new();
    for row in entries(&t["rows"]).iter().rev() {
        let mut cells = vec![];
        let mut col = 0usize;
        let mut next = HashMap::new();
        for c in entries(row) {
            let at = col;
            let colspan = val(&c["colSpan"]).max(1) as usize;
            col = col.saturating_add(colspan);
            if c["vMerge"] == "continue" {
                next.insert(at, 1 + spans.get(&at).copied().unwrap_or_default());
                continue;
            }
            let rowspan = if c["vMerge"] == "restart" {
                1 + spans.get(&at).copied().unwrap_or_default()
            } else {
                1
            };
            let mut cell = json!({"type":"tableCell","attrs":{"colspan":colspan,"rowspan":rowspan,"colwidth":widths.get(at..col)},"content":cell_content(c,hwp)});
            let fill = s(&c["fill"]);
            if fill.len() == 6 && fill.bytes().all(|b| b.is_ascii_hexdigit()) {
                cell["attrs"]["backgroundColor"] = json!(format!("#{fill}"))
            }
            let css = cell_css(c);
            if !css.is_empty() {
                cell["attrs"]["style"] = json!(css)
            }
            cells.push(cell)
        }
        spans = next;
        if cells.is_empty() {
            cells.push(json!({"type":"tableCell","attrs":{"colspan":1,"rowspan":1},"content":[{"type":"paragraph"}]}))
        }
        rows.push(json!({"type":"tableRow","content":cells}))
    }
    rows.reverse();
    let mut out = json!({"type":"table","content":rows});
    match s(&t["align"]) {
        "right" => out["attrs"]["style"] = json!("margin-left:auto;margin-right:0"),
        "center" => out["attrs"]["style"] = json!("margin-left:auto;margin-right:auto"),
        _ => (),
    }
    out
}
