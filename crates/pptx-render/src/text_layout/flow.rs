//! Paragraph spacing, numbering, indentation and placement.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Counter(BTreeMap<u8, (String, f64, f64)>);
impl Counter {
    pub fn bullet(
        &mut self,
        p: &Value,
        ctx: &Context,
        vertical: bool,
    ) -> Result<Option<Bullet>, String> {
        let runs = array(&p["runs"]);
        if !runs
            .iter()
            .any(|r| !jscompat::trim(text(&r["text"])).is_empty())
        {
            return Ok(None);
        }
        let level = n(&p["level"]).clamp(0., 8.) as u8;
        let b = &p["bullet"];
        let kind = text(&b["type"]);
        self.0
            .retain(|&k, _| k < level || (k == level && kind == "number"));
        if !matches!(kind, "char" | "number" | "blip") {
            return Ok(None);
        }
        let Some(r) = runs.first() else {
            return Ok(None);
        };
        let mut style = base_style(r, ctx);
        if let Some(pt) = b["sizePt"].as_f64() {
            style.font_size_px = JsNum(ctx.pt(ctx.effective(pt)))
        } else if let Some(pct) = b["sizePct"].as_f64() {
            style.font_size_px.0 *= pct / 100.
        }
        let image = if !vertical && kind == "blip" && truth(b, "mediaRef") && ctx.has_media {
            ctx.host
                .ask("media", json!([b["mediaRef"]]))
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        } else {
            None
        };
        let mut glyph = b["char"].as_str().unwrap_or("•").to_owned();
        let mut attrs = json!({"isBullet":true,"color":b["color"].as_str().or_else(||r["color"].as_str()).unwrap_or("#000000"),"underline":false});
        if kind == "number" {
            let scheme = b["numType"].as_str().unwrap_or("arabicPeriod");
            let start = n(&b["startAt"]).max(1.);
            let count = self
                .0
                .get(&level)
                .filter(|(s, a, _)| s == scheme && *a == start)
                .map_or(start, |(_, _, v)| v + 1.);
            self.0.insert(level, (scheme.to_owned(), start, count));
            glyph = crate::auto_num::format(count, scheme)?;
            set(&mut attrs, "numType", json!(scheme));
            set(&mut attrs, "startAt", b["startAt"].clone());
        } else if let Some(url) = &image {
            glyph.clear();
            set(&mut attrs, "image", json!(url));
        } else if kind == "char" {
            let font = text(&b["font"]);
            let lower = font.to_ascii_lowercase();
            if lower == "symbol" {
                glyph = tables::symbol(&glyph);
                style.font_family = font.into();
            } else if lower.starts_with("wingdings") || lower.starts_with("webdings") {
                if let Some(cp) = glyph
                    .chars()
                    .next()
                    .map(|c| c as u32)
                    .filter(|v| (0x20..=0xff).contains(v))
                    && let Some(ch) = char::from_u32(0xf000 + cp)
                {
                    glyph = ch.into()
                }
                style.font_family = font.into();
            }
        }
        let h = style.font_size_px.0 * 0.75;
        let width = if vertical {
            0.
        } else if let Some(url) = image {
            h * crate::image_dpi::aspect(&url)
        } else {
            ctx.m.measure(&glyph, &style)
        };
        Ok(Some(Bullet {
            attrs,
            glyph,
            style,
            width,
        }))
    }
}
pub(super) struct Bullet {
    attrs: Value,
    glyph: String,
    style: RunStyle,
    width: f64,
}
impl Bullet {
    fn render(self, ctx: &Context, x: f64, y: f64, mirror: bool, vertical: bool) -> Value {
        let mut g = self.attrs;
        let st = &self.style;
        let m = ctx.m;
        let metrics = vertical.then(|| m.metrics(st));
        let family = m
            .display_family(st, Some(&self.glyph))
            .unwrap_or_else(|| st.font_family.clone());
        let width = if vertical {
            m.measure(&self.glyph, st)
        } else {
            self.width
        };
        let mt = if truth(&g, "image") {
            None
        } else {
            Some(metrics.unwrap_or_else(|| m.metrics(st)))
        };
        let ascent = mt.map_or(st.font_size_px.0 * 0.75, |v| v.ascent.0);
        for (key, value) in [
            ("text", json!(self.glyph)),
            ("fontFamily", json!(family)),
            ("fontSizePx", json!(st.font_size_px.0)),
            ("bold", json!(st.bold)),
            ("italic", json!(vertical && st.italic)),
            ("ascentPx", json!(ascent)),
            ("widthPx", json!(width)),
            ("x", json!(x)),
            ("baselineY", json!(if vertical { y + ascent } else { y })),
        ] {
            set(&mut g, key, value)
        }
        flag(&mut g, "rtl", mirror);
        if vertical {
            set(
                &mut g,
                "advance",
                json!(ascent + mt.map_or(0., |v| v.descent.0)),
            )
        }
        g
    }
}
pub(super) struct Flow {
    pub lines: Vec<Value>,
    pub height: f64,
    pub ink: f64,
}
impl Flow {
    pub fn span(&self) -> f64 {
        let mut top = None;
        let mut bottom = None;
        for line in &self.lines {
            if array(&line["runs"])
                .iter()
                .any(|r| !jscompat::trim(text(&r["text"])).is_empty())
            {
                let y = n(&line["top"]);
                top.get_or_insert(y);
                bottom = Some(y + n(&line["height"]));
            }
        }
        bottom.map_or(self.height, |b| b - top.unwrap_or_default())
    }
}
pub(super) fn horizontal(ctx: &Context, width: f64) -> Result<Flow, String> {
    let mut counter = Counter::default();
    let mut lines = vec![];
    let mut y = 0.;
    let mut ink = 0f64;
    let paras = array(&ctx.body["paragraphs"]);
    for (i, p) in paras.iter().enumerate() {
        let left = px(
            p["marL"].as_f64().unwrap_or(n(&p["level"]) * 457200.),
            ctx.scale,
        );
        let right = px(n(&p["marR"]), ctx.scale);
        let indent = px(n(&p["indent"]), ctx.scale);
        let mut bullet = counter.bullet(p, ctx, false)?;
        let available = (width - left - right).max(1.);
        let mirror = base_rtl(p);
        let align = p["align"]
            .as_str()
            .unwrap_or(if mirror { "right" } else { "" });
        let bx = (left + indent).max(0.);
        let overflow = bullet
            .as_ref()
            .map_or(0., |b| (bx + b.width - left).max(0.));
        let first = if bullet.is_some() {
            overflow
        } else {
            indent.max(-left)
        };
        let laid = line::wrap(p, ctx, available, first, left);
        let single = laid.first().map_or(0., |l| l.single);
        if i != 0 {
            y += ctx.gap(p, single, true)
        }
        let count = laid.len();
        for (j, mut l) in laid.into_iter().enumerate() {
            let baseline = y + l.lead + l.ascent;
            ink = ink.max(baseline + l.descent);
            let w: f64 = l.runs.iter().map(|r| n(&r["widthPx"])).sum();
            let initial = if j == 0 && bullet.is_none() {
                first
            } else {
                0.
            };
            let shift = if j == 0 { overflow } else { 0. };
            let spread = align == "justify"
                && ctx.wrap
                && j + 1 < count
                && l.soft.is_none()
                && line::justify(&mut l.runs, available - initial - shift - w, ctx.m);
            let off = align_by(align, available - (w + shift));
            let edge = width - left - initial - shift;
            let dx = if !mirror {
                left + initial + shift + off
            } else if spread || align == "left" {
                right
            } else if align == "center" {
                right + (edge - right - w) / 2.
            } else {
                edge - w
            };
            for r in &mut l.runs {
                r["x"] = json!(n(&r["x"]) + dx);
                r["baselineY"] = json!(baseline - n(&r["baselineShiftPx"]));
            }
            if let Some(b) = bullet.take() {
                let x = if mirror {
                    dx + if spread { edge } else { w } + (left + shift - bx - b.width)
                } else {
                    bx + off
                };
                l.runs.insert(0, b.render(ctx, x, baseline, mirror, false));
            }
            let mut line = json!({"top":y,"height":l.height,"paraStart":j==0});
            set(&mut line, "runs", Value::Array(l.runs));
            if !l.trailing.is_empty() {
                flag(&mut line, "trailingSpace", true);
                set(&mut line, "trailingText", json!(l.trailing))
            }
            set(&mut line, "softBreakAfter", json!(l.soft));
            nz(&mut line, "leadAbove", l.lead);
            nz(&mut line, "marLPx", left);
            nz(&mut line, "indentPx", indent);
            copy(&mut line, p, &["align", "level"]);
            flag(&mut line, "rtl", mirror);
            lines.push(line);
            y += l.height;
        }
        if i + 1 < paras.len() || !ctx.trim {
            y += ctx.gap(p, single, false)
        }
    }
    Ok(Flow {
        lines,
        height: y,
        ink,
    })
}

#[derive(Default)]
struct Column {
    runs: Vec<Value>,
    size: f64,
    used: f64,
    before: f64,
    after: f64,
    width: f64,
    start: bool,
    soft: Option<usize>,
    align: String,
    rtl: bool,
}
impl Column {
    fn finish(&mut self, out: &mut Vec<Column>, ctx: &Context, p: &Value, soft: Option<usize>) {
        let size = if self.runs.is_empty() {
            ctx.pt(ctx.effective(18.))
        } else {
            self.size
        };
        self.width = ctx.line_height(p, size);
        self.soft = soft;
        self.align = text(&p["align"]).into();
        self.rtl = base_rtl(p);
        out.push(std::mem::take(self));
    }
}
pub(super) fn vertical(
    ctx: &Context,
    w: f64,
    h: f64,
    vert: &str,
    anchor: &str,
) -> Result<Flow, String> {
    let ltr = vert == "wordArtVert";
    let mut all = vec![];
    let mut counter = Counter::default();
    for p in array(&ctx.body["paragraphs"]) {
        let mut cols = vec![];
        let mut col = Column::default();
        if let Some(b) = counter.bullet(p, ctx, true)? {
            let mut g = b.render(ctx, 0., 0., false, true);
            col.size = n(&g["fontSizePx"]);
            col.used = n(&g["advance"]);
            if let Some(o) = g.as_object_mut() {
                o.remove("advance");
            }
            col.runs.push(g);
        }
        for mut t in tokens(p, ctx) {
            t.substitute(ctx.m);
            if t.s == "\n" {
                col.finish(&mut cols, ctx, p, Some(t.src));
                continue;
            }
            let rotate = !ltr && !has_wide(&t.s) && !jscompat::trim(&t.s).is_empty();
            let mut add = |s: &str| {
                let mt = ctx.m.metrics(&t.st);
                let adv = if rotate {
                    t.width(ctx.m)
                } else {
                    mt.ascent.0 + mt.descent.0 + t.ls
                };
                if ctx.wrap && !col.runs.is_empty() && col.used + adv > h {
                    col.finish(&mut cols, ctx, p, None)
                }
                col.size = col.size.max(t.st.font_size_px.0);
                let mut g = t.glyph(ctx, s, 0., col.used + mt.ascent.0, mt.ascent.0);
                let width = if rotate { adv } else { ctx.m.measure(s, &t.st) };
                set(&mut g, "widthPx", json!(width));
                if rotate {
                    flag(&mut g, "rotate90", true);
                    flag(&mut g, "kerningOff", t.st.kerning == Some(false));
                } else {
                    nz(&mut g, "baselinePct", t.baseline)
                }
                col.used += adv;
                col.runs.push(g);
            };
            if rotate {
                add(&t.s)
            } else {
                for g in t.s.graphemes(true) {
                    add(g)
                }
            }
        }
        if !col.runs.is_empty() || cols.is_empty() {
            col.finish(&mut cols, ctx, p, None)
        }
        if let Some(first) = cols.first_mut() {
            first.start = true;
            let single = first.width;
            first.before = ctx.gap(p, single, true);
            if let Some(last) = cols.last_mut() {
                last.after = ctx.gap(p, single, false)
            }
        }
        all.extend(cols);
    }
    let total = all.iter().fold(0., |v, c| v + c.before + c.width + c.after);
    let off = align_by(anchor, w - total);
    let mut cursor = if ltr { off } else { w - off };
    let mut height = 0f64;
    let mut lines = vec![];
    for mut c in all {
        let x = if ltr {
            cursor + c.before
        } else {
            cursor - c.before - c.width
        };
        cursor = if ltr {
            x + c.width + c.after
        } else {
            x - c.after
        };
        let dy = align_by(&c.align, h - c.used);
        height = height.max(dy + c.used);
        for g in &mut c.runs {
            let d = if truth(g, "rotate90") {
                n(&g["fontSizePx"])
            } else {
                -n(&g["widthPx"])
            };
            g["x"] = json!(x + (c.width + d) / 2.);
            g["baselineY"] = json!(n(&g["baselineY"]) + dy);
        }
        let mut line = json!({"top":dy,"height":c.used,"paraStart":c.start});
        set(&mut line, "runs", Value::Array(c.runs));
        set(&mut line, "softBreakAfter", json!(c.soft));
        if !c.align.is_empty() {
            set(&mut line, "align", json!(c.align))
        }
        flag(&mut line, "rtl", c.rtl);
        lines.push(line)
    }
    Ok(Flow {
        lines,
        height,
        ink: 0.,
    })
}
