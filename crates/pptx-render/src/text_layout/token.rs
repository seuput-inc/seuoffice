//! Logical run splitting and style resolution. Keep source indices for editor round trips.
use super::*;
use std::rc::Rc;
use unicode_bidi::{BidiInfo, Level};

fn rtl(c: char) -> bool {
    matches!(c as u32,0x590..=0x8ff|0xfb1d..=0xfdff|0xfe70..=0xfeff)
}
fn hangul(c: char) -> bool {
    matches!(c as u32,0xac00..=0xd7a3|0x1100..=0x11ff|0x3130..=0x318f|0xa960..=0xa97f|0xd7b0..=0xd7ff)
}
pub(super) fn has_wide(s: &str) -> bool {
    s.chars().any(|c| wide(c as u32))
}
pub(super) fn base_rtl(p: &Value) -> bool {
    if let Some(v) = p["rtl"].as_bool() {
        return v;
    }
    for c in array(&p["runs"])
        .iter()
        .flat_map(|r| text(&r["text"]).chars())
    {
        if rtl(c) {
            return true;
        }
        if c.is_ascii_alphabetic() || matches!(c as u32,0xc0..=0x58f|0x900..=0xd7ff|0xf900..=0xfdcf)
        {
            return false;
        }
    }
    false
}
fn upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    let first = upper.next().unwrap_or(c);
    if upper.next().is_none() { first } else { c }
}
pub(super) fn style(r: &Value, s: &str, size: f64, ctx: &Context) -> RunStyle {
    let size = size * if n(&r["baseline"]) != 0. { 2. / 3. } else { 1. };
    let eff = ctx.effective(size);
    let kern = r["kern"].as_f64().unwrap_or(12.);
    RunStyle {
        font_family: r["fontFamily"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Arial")
            .into(),
        font_size_px: JsNum(ctx.pt(eff)),
        bold: truth(r, "bold"),
        italic: truth(r, "italic"),
        kerning: (!r.is_null()).then_some(kern > 0. && eff >= kern),
        subst_script: r["fontScriptHint"].as_str().map(String::from),
        latin_only: (!s.is_empty() && !has_wide(s)).then_some(true),
        redact: r["redact"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from),
    }
}
pub(super) fn base_style(r: &Value, ctx: &Context) -> RunStyle {
    style(
        r,
        text(&r["text"]),
        r["fontSize"].as_f64().unwrap_or(18.),
        ctx,
    )
}
fn shadow_color(hex: &str, fill: &str) -> String {
    let alpha = |s: &str| {
        if s.len() == 9 {
            s.get(7..)
                .and_then(|x| u8::from_str_radix(x, 16).ok())
                .map_or(1., |v| f64::from(v) / 255.)
        } else {
            1.
        }
    };
    let f = alpha(fill);
    if f >= 1. {
        return hex.into();
    }
    let a = math_round(alpha(hex) * f * 255.) as u8;
    format!("{}{:02X}", hex.get(..7).unwrap_or(hex), a)
}
fn decoration(r: &Value, ctx: &Context) -> Value {
    let len = |v: &Value| px(n(v), ctx.scale) * ctx.fs;
    let mut o =
        json!({"color":r["color"].as_str().unwrap_or("#000000"),"underline":truth(r,"underline")});
    copy(&mut o, r, &["highlight"]);
    for (key, target) in [("fontFamily", "srcFontFamily"), ("hyperlink", "link")] {
        if truth(r, key) {
            set(&mut o, target, r[key].clone())
        }
    }
    for key in ["strike", "reflection"] {
        flag(&mut o, key, truth(r, key))
    }
    let line = &r["outline"];
    if line.is_object() {
        set(
            &mut o,
            "outline",
            json!({"color":line["color"],"widthPx":len(&line["widthEmu"])}),
        )
    }
    let glow = &r["glow"];
    if glow.is_object() {
        set(
            &mut o,
            "glow",
            json!({"color":glow["color"],"blurPx":len(&glow["radius"])}),
        )
    }
    let grad = &r["gradient"];
    if grad.is_object() {
        let stops: Vec<_> = array(&grad["stops"])
            .iter()
            .map(|s| json!({"pos":s["pos"],"color":s["color"]}))
            .collect();
        let mut g =
            json!({"stops":stops,"angleDeg":grad["angle"].as_f64().unwrap_or(5400000.)/60000.});
        flag(&mut g, "scaled", truth(grad, "scaled"));
        set(&mut o, "gradient", g);
    }
    let shadow = &r["shadow"];
    if shadow.is_object() {
        let a = n(&shadow["dirDeg"]) * PI / 180.;
        let d = len(&shadow["dist"]);
        set(
            &mut o,
            "shadow",
            json!({"color":shadow_color(text(&shadow["color"]),text(&r["color"])),"blurPx":len(&shadow["blurRad"]),"offsetX":d*libm::cos(a),"offsetY":d*libm::sin(a)}),
        );
    }
    o
}
#[derive(Clone)]
pub(super) struct Token {
    pub s: String,
    pub st: RunStyle,
    pub src: usize,
    pub ls: f64,
    pub baseline: f64,
    pub attr: Rc<Value>,
    pub order: usize,
    pub level: u8,
    pub space: bool,
    pub mid: bool,
    pub tab: Option<f64>,
    pub rules: [&'static str; 3],
}
impl Token {
    pub fn measure(&self, m: &dyn FontMetricsProvider, s: &str) -> f64 {
        m.measure(s, &self.st) + self.ls * s.chars().count() as f64
    }
    pub fn width(&self, m: &dyn FontMetricsProvider) -> f64 {
        self.tab.unwrap_or_else(|| self.measure(m, &self.s))
    }
    pub fn with(&self, s: String) -> Self {
        Self { s, ..self.clone() }
    }
    pub fn substitute(&mut self, m: &dyn FontMetricsProvider) {
        let st = &mut self.st;
        let family = &st.font_family;
        let lower = family.to_ascii_lowercase();
        let sub = m.substituted(st);
        let tail = |words: &[&str]| {
            words.iter().any(|w| {
                lower
                    .strip_suffix(w)
                    .is_some_and(|p| p.ends_with(char::is_whitespace))
            })
        };
        if st.bold
            && tail(&[
                "thin",
                "hairline",
                "light",
                "-light",
                "extralight",
                "extra-light",
                "ultralight",
                "ultra-light",
                "semilight",
                "semi-light",
            ])
        {
            st.bold = false
        } else if sub
            && (tail(&[
                "black",
                "heavy",
                "extrabold",
                "extra-bold",
                "extra bold",
                "ultrabold",
                "ultra-bold",
                "ultra bold",
            ]) || (family.starts_with("HG")
                && (family.ends_with("EB") || family.ends_with("UB"))))
        {
            st.bold = true
        }
        if sub {
            st.kerning = Some(false)
        }
    }
    pub fn glyph(&self, ctx: &Context, s: &str, x: f64, y: f64, ascent: f64) -> Value {
        let st = &self.st;
        let family = ctx
            .m
            .display_family(st, Some(s))
            .unwrap_or_else(|| st.font_family.clone());
        let mut g = self.attr.as_ref().clone();
        for (k, v) in [
            ("text", json!(s)),
            ("x", json!(x)),
            ("baselineY", json!(y)),
            ("fontFamily", json!(family)),
            ("fontSizePx", json!(st.font_size_px.0)),
            ("bold", json!(st.bold)),
            ("italic", json!(st.italic)),
            ("srcRunIdx", json!(self.src)),
            ("ascentPx", json!(ascent)),
        ] {
            set(&mut g, k, v)
        }
        g
    }
}

fn words(
    base: &Token,
    ctx: &Context,
    s: &str,
    latin: Option<&RunStyle>,
    mid: bool,
    out: &mut Vec<Token>,
) {
    if s.is_empty() {
        return;
    }
    if s.chars()
        .any(|c| matches!(c as u32,0x0e00..=0x0eff|0x1000..=0x109f|0x1780..=0x17ff))
        && ctx.has_words
    {
        let reply = ctx.host.ask("segmentWords", json!([s]));
        for part in array(&reply) {
            out.push(base.with(text(part).into()))
        }
        return;
    }
    let mut t = base.with(s.into());
    if let Some(st)=latin&&s.chars().all(|c|matches!(c as u32,0x20..=0x24f|0x1e00..=0x1eff|0x2000..=0x206f|0x20a0..=0x20cf|0x2100..=0x214f)){t.st=st.clone();}
    t.mid = mid;
    out.push(t)
}

pub(super) fn tokens(p: &Value, ctx: &Context) -> Vec<Token> {
    let runs = array(&p["runs"]);
    let east = runs.iter().any(|r| has_wide(text(&r["text"])));
    let korean = runs.iter().any(|r| text(&r["text"]).chars().any(hangul));
    let latin_break = truth(p, "latinLnBrk");
    let mut out = vec![];
    for (src, r) in runs.iter().enumerate() {
        let raw = text(&r["text"]);
        let lang = r["eaLang"].as_str().unwrap_or(ctx.default_ea);
        let rules = tables::rules(if east && (lang != "ko" || korean) {
            lang
        } else {
            ""
        });
        let attr = Rc::new(decoration(r, ctx));
        let small = r["cap"] == "small" && r["fontSize"].is_number();
        let mut start = 0;
        let mut lower = false;
        let mut segment = |s: &str, reduced: bool| {
            if s.is_empty() {
                return;
            }
            let size = r["fontSize"].as_f64().unwrap_or(18.) * if reduced { 0.8 } else { 1. };
            let st = style(r, s, size, ctx);
            let latin = if truth(r, "latinFamily")
                || (st.subst_script.is_some()
                    && (has_wide(s) || s.chars().any(|c| matches!(c as u32, 0xff61..=0xff9f))))
            {
                Some(RunStyle {
                    font_family: r["latinFamily"].as_str().unwrap_or(&st.font_family).into(),
                    subst_script: None,
                    latin_only: Some(true),
                    ..st.clone()
                })
            } else {
                None
            };
            let display = if st.font_family.eq_ignore_ascii_case("symbol") {
                tables::symbol(s)
            } else if matches!(text(&r["cap"]), "small" | "all") {
                s.chars().map(upper).collect()
            } else {
                s.into()
            };
            let base = Token {
                s: String::new(),
                st,
                src,
                attr: attr.clone(),
                ls: ctx.pt(n(&r["letterSpacing"])) * ctx.fs,
                baseline: n(&r["baseline"]),
                order: 0,
                level: 0,
                space: false,
                mid: false,
                tab: None,
                rules,
            };
            let flush = |buf: &mut String, out: &mut Vec<Token>| {
                words(
                    &base,
                    ctx,
                    buf,
                    latin.as_ref(),
                    latin_break && lang != "ko",
                    out,
                );
                buf.clear();
            };
            let mut buf = String::new();
            for g in display.graphemes(true) {
                let Some(c) = g.chars().next() else { continue };
                let space = matches!(g, " " | "　" | "\t");
                let br = matches!(g, "\n" | "\u{b}");
                if space || br || (wide(c as u32) && (!hangul(c) || latin_break || lang != "ko")) {
                    flush(&mut buf, &mut out);
                    let mut t = base.with(if br { "\n" } else { g }.into());
                    t.space = space;
                    out.push(t)
                } else if g == "\u{a0}" {
                    buf.push(' ')
                } else {
                    let dash =
                        matches!(c as u32, 0x2d | 0x2010 | 0x2012..=0x2014) && !buf.is_empty();
                    buf.push_str(g);
                    if dash {
                        flush(&mut buf, &mut out)
                    }
                }
            }
            flush(&mut buf, &mut out)
        };
        if small {
            for (i, c) in raw.char_indices() {
                let is_lower = upper(c) != c;
                if lower != is_lower {
                    if let Some(s) = raw.get(start..i) {
                        segment(s, lower)
                    }
                    start = i;
                    lower = is_lower;
                }
            }
        }
        if let Some(s) = raw.get(start..) {
            segment(s, lower)
        }
    }
    out
}

pub(super) fn bidi(tokens: Vec<Token>, rtl_base: Option<bool>) -> Vec<Token> {
    if rtl_base != Some(true) && !tokens.iter().any(|t| t.s.chars().any(rtl)) {
        return tokens;
    }
    let joined: String = tokens.iter().map(|t| t.s.as_str()).collect();
    let info = BidiInfo::new(
        &joined,
        rtl_base.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() }),
    );
    let mut out = vec![];
    let mut offset = 0;
    for token in tokens {
        let mut current = None;
        let mut part = String::new();
        for (i, c) in token.s.char_indices() {
            let level = info.levels.get(offset + i).map_or(0, Level::number);
            if let Some(last) = current
                && level != last
            {
                let mut t = token.with(std::mem::take(&mut part));
                t.level = last;
                out.push(t)
            }
            current = Some(level);
            part.push(c);
        }
        offset += token.s.len();
        if let Some(level) = current {
            out.push(Token {
                s: part,
                level,
                ..token
            })
        }
    }
    out
}
pub(super) fn visual(tokens: &mut [Token]) {
    let Some(min) = tokens.iter().map(|t| t.level).filter(|v| v % 2 == 1).min() else {
        return;
    };
    let max = tokens.iter().map(|t| t.level).max().unwrap_or_default();
    for level in (min..=max).rev() {
        for run in tokens.split_mut(|t| t.level < level) {
            run.reverse();
        }
    }
}
