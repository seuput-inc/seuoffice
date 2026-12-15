use super::*;

pub(super) fn context(settings: &V, options: &V) -> V {
    let size = &settings["pageSizePx"];
    let dim = |k, d| round(15. * if size.n(k) > 0. { size.n(k) } else { d }).max(1440.);
    let w = dim("width", 794.);
    let h = dim("height", 1123.);
    let viewport = settings.n("viewportWidthPx");
    let base = if viewport > 0. {
        (w / 15. / viewport).min(1.)
    } else {
        1.
    };
    let squeeze = settings.n("pageFitSqueeze");
    let squeeze = if squeeze > 0. && squeeze <= 1. {
        squeeze
    } else {
        1.
    };
    let scale = base * squeeze;
    let margin = |k| {
        let n = settings["marginsPx"].num(k, 75.6);
        round(if n < 0. { 75.6 } else { n } * 15. * scale)
    };
    let header = settings.b("composed").then_some(0);
    json!({
        "pageWidthDxa": w,
        "pageHeightDxa": h,
        "pageMargins": {"left": margin("left"), "right": margin("right"), "top": margin("top"), "bottom": margin("bottom"), "header": header, "footer": header},
        "contentDxa": (w-margin("left")-margin("right")).max(1440.),
        "measurementScale": scale,
        "fontScale": (base*1.04).min(1.)*squeeze,
        "marginDxa": 1134,
        "naturalTableWidth": options.b("naturalTableWidth"),
    })
}

pub(super) fn color(value: &V) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

// Word omits w:background on paper. Stretch a single opaque pixel behind
// the header so a solid page background also survives printing.
fn solid_png(hex: &str) -> Option<Vec<u8>> {
    use flate2::{Compression, Crc, write::ZlibEncoder};
    use std::io::Write;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    encoder.write_all(&rgb.to_be_bytes()).ok()?;
    let data = encoder.finish().ok()?;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        png.extend((body.len() as u32).to_be_bytes());
        let mut crc = Crc::new();
        for part in [kind, body] {
            png.extend(part);
            crc.update(part);
        }
        png.extend(crc.sum().to_be_bytes());
    };
    chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    Some(png)
}

pub(super) fn page_fields(r: &V) -> Option<Vec<V>> {
    let text = r.s("text");
    let latin = regress::Regex::with_flags(
        r"\b((?:page|pg\.?|p\.)\s*)(\d+)((?:\s*(?:of|/|de)\s*)(\d+))?",
        "i",
    )
    .ok()?;
    let cjk=regress::Regex::new(r"(\u7b2c\s*)(\d+)(\s*[\u9875\u9801])((?:\s*[,\uff0c/]?\s*\u5171\s*)(\d+)(\s*[\u9875\u9801]))?").ok()?;
    let (m, east) = latin
        .find(text)
        .map(|m| (m, false))
        .or_else(|| cjk.find(text).map(|m| (m, true)))?;
    let mut parts = Vec::new();
    let mut push = |s: &str, field: &str| {
        if s.is_empty() && field.is_empty() {
            return;
        }
        let mut piece = r.clone();
        piece.set("text", json!(s));
        piece.set("pageNumberField", json!(field));
        parts.push(piece);
    };
    let current = m.group(2)?;
    push(text.get(..current.start)?, "");
    push("", "current");
    let mut pos = current.end;
    if east {
        pos = m.group(3)?.end;
        push(text.get(current.end..pos)?, "");
    }
    if let Some(total) = m.group(if east { 5 } else { 4 }) {
        push(text.get(pos..total.start)?, "");
        push("", "total");
        if east {
            push(text.get(total.end..m.range.end)?, "");
        }
    }
    push(text.get(m.range.end..)?, "");
    Some(parts)
}

const NUMBERING: [(&str, &str, &str); 9] = [
    ("h2d-ol", "decimal", ""),
    ("h2d-ol-decimal-zero", "decimalZero", ""),
    ("h2d-ol-lower-letter", "lowerLetter", ""),
    ("h2d-ol-upper-letter", "upperLetter", ""),
    ("h2d-ol-lower-roman", "lowerRoman", ""),
    ("h2d-ol-upper-roman", "upperRoman", ""),
    ("h2d-ul", "bullet", "\u{2022}"),
    ("h2d-ul-circle", "bullet", "\u{25e6}"),
    ("h2d-ul-square", "bullet", "\u{25aa}"),
];
pub(super) fn reference(marker: &str, ordered: bool) -> &'static str {
    NUMBERING[match marker {
        "square" => 8,
        "circle" => 7,
        "disc" => 6,
        _ if !ordered => 6,
        "decimal-leading-zero" => 1,
        "lower-alpha" | "lower-latin" => 2,
        "upper-alpha" | "upper-latin" => 3,
        "lower-roman" => 4,
        "upper-roman" => 5,
        _ => 0,
    }]
    .0
}
fn numbering() -> Vec<V> {
    NUMBERING
        .into_iter()
        .map(|(name, format, bullet)| {
            let levels: Vec<_> = (0..9)
                .map(|level| {
                    let ordered = bullet.is_empty();
                    let text = if ordered {
                        format!("%{}.", level + 1)
                    } else {
                        bullet.to_owned()
                    };
                    json!({
                        "level": level,
                        "format": format,
                        "text": text,
                        "suffix": ordered.then_some("space"),
                        "start": ordered.then_some(1),
                        "style": {"paragraph": {"indent": {"left": 360*(level+1), "hanging": 240}}},
                    })
                })
                .collect();
            json!({"reference":name,"levels":levels})
        })
        .collect()
}

impl Generator<'_> {
    pub(super) fn background(&self, bg: &V, page: &V) -> V {
        let solid = color(&bg["color"]);
        if !self.has_image(bg) && solid.is_none() {
            return V::Null;
        }
        let mut shot = image(
            bg,
            page.n("pageWidthDxa") / 15.,
            page.n("pageHeightDxa") / 15.,
            json!({
                "horizontalPosition": {"relative": "page", "offset": 0},
                "verticalPosition": {"relative": "page", "offset": 0},
                "behindDocument": true,
                "wrap": {"type": 0},
                "margins": {"top": 0, "bottom": 0, "left": 0, "right": 0},
            }),
        );
        if !self.has_image(bg) {
            shot["options"]["png"] = json!(solid.and_then(solid_png));
        }
        shot
    }
    pub(super) fn document(&mut self, ir: &[V], settings: &V) -> V {
        let find = |kind: &str| ir.iter().find(|n| n["type"] == kind).unwrap_or(&V::Null);
        let bg = find("pagebg");
        let header = find("headerpart");
        let footer = find("footerpart");
        let background = self.background(bg, &self.page);
        let mut margins = self.page["pageMargins"].clone();
        let mut head = Vec::new();
        if !background.is_null() {
            head.push(anchor(vec![background]));
            if header.is_null() {
                margins["header"] = json!(0);
                if margins.n("top") == 0. {
                    margins["top"] = json!(-self.tw(14.));
                }
            }
        }
        self.fields = true;
        head.extend(self.render(header.a("children"), 0));
        let foot = self.render(footer.a("children"), 0);
        self.fields = false;
        let body: Vec<_> = ir
            .iter()
            .filter(|n| {
                !matches!(
                    n.s("type"),
                    "docsettings" | "pagebg" | "headerpart" | "footerpart"
                )
            })
            .cloned()
            .collect();
        let mut children = self.render(&body, 0);
        trim_end(&mut children);
        if let Some(i) = children.iter().rposition(|p| p["$docx"] == "Table") {
            let mut first = i;
            let mut sum = 0.;
            while first > 0 && children[first - 1].b("gap") {
                first -= 1;
                sum += children[first].n("gap");
            }
            if sum > 16. {
                children.splice(first..i, [self.gap(8., &V::Null)]);
            }
        }
        if !self.floats.is_empty() {
            children.insert(0, anchor(std::mem::take(&mut self.floats)));
        }
        let meta = &settings["meta"];
        let lang = settings.s("lang");
        let count = Script::count(&body);
        let mut style = json!({
            "font": "Arial",
            "size": round(21.*self.page.n("fontScale")),
            "language": {"value": "en-US"},
        });
        if count.is_cjk() {
            let east = count.east(lang);
            let face = match east {
                "ja-JP" => "Yu Gothic",
                "ko-KR" => "Malgun Gothic",
                _ => "Microsoft YaHei",
            };
            style["font"] = json!({"ascii":"Arial","hAnsi":"Arial","eastAsia":face});
            style["language"]["eastAsia"] = json!(east);
        } else if settings.b("rtl") {
            style["language"] = json!({"value":bidi(lang),"bidirectional":bidi(lang)});
        }
        let part = |kind: &str, nodes: Vec<V>| {
            (!nodes.is_empty())
                .then(|| json!({"default":component(kind,json!({"children":nodes}))}))
        };
        let mut section = json!({
            "properties": {"page": {"size": {"width": self.page["pageWidthDxa"], "height": self.page["pageHeightDxa"]}, "margin": margins}},
            "headers": part("Header", head),
            "footers": part("Footer", foot),
        });
        section["children"] = V::Array(children);
        let mut opts = json!({
            "title": meta["title"],
            "creator": meta.val("author").and_then(V::as_str).unwrap_or("html2docx"),
            "description": meta["description"],
            "keywords": meta["keywords"],
            "background": color(&bg["color"]).map(|c|json!({"color": c})),
            "numbering": {"config": numbering()},
            "styles": {"default": {"document": {"paragraph": {"widowControl": true}, "run": style}}},
        });
        opts["sections"] = V::Array(vec![section]);
        component("Document", opts)
    }
}
