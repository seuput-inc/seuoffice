//! Wrap logical tokens before applying visual order to each line.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Line {
    pub runs: Vec<Value>,
    pub height: f64,
    pub lead: f64,
    pub ascent: f64,
    pub descent: f64,
    pub single: f64,
    pub trailing: String,
    pub soft: Option<usize>,
}
fn build(mut tokens: Vec<Token>, p: &Value, ctx: &Context, soft: Option<usize>) -> Line {
    let index = tokens.iter().rposition(|t| !t.space).map_or(0, |i| i + 1);
    let trailing = tokens.drain(index..).map(|t| t.s).collect();
    let mut line = Line {
        trailing,
        soft,
        ..Line::default()
    };
    let m = ctx.m;
    let mut size = 0f64;
    if tokens.is_empty() {
        let r = &p["runs"][0];
        let st = base_style(r, ctx);
        let mt = m.metrics(&st);
        size = st.font_size_px.0;
        line.ascent = mt.ascent.0;
        line.descent = mt.descent.0;
        if !r.is_null() {
            let mut g = json!({"text":"","x":0,"baselineY":0,"fontFamily":st.font_family,"fontSizePx":size,"color":r["color"].as_str().unwrap_or("#000000"),"bold":st.bold,"italic":st.italic,"underline":truth(r,"underline"),"widthPx":0,"srcRunIdx":0,"ascentPx":line.ascent});
            if truth(r, "fontFamily") {
                set(&mut g, "srcFontFamily", r["fontFamily"].clone())
            }
            line.runs.push(g)
        }
    } else {
        visual(&mut tokens);
        let mut x = 0.;
        for t in tokens {
            let mt = m.metrics(&t.st);
            line.ascent = line.ascent.max(mt.ascent.0);
            line.descent = line.descent.max(mt.descent.0);
            size = size.max(t.st.font_size_px.0);
            let width = t.width(m);
            let mut g = t.glyph(ctx, &t.s, x, 0., mt.ascent.0);
            set(&mut g, "widthPx", json!(width));
            set(&mut g, "logicalOrder", json!(t.order));
            if let Some(redact) = t.st.redact {
                set(&mut g, "redact", json!(redact))
            }
            nz(&mut g, "letterSpacingPx", t.ls);
            nz(&mut g, "baselinePct", t.baseline);
            nz(
                &mut g,
                "baselineShiftPx",
                t.st.font_size_px.0 * 1.5 * (t.baseline / 100.),
            );
            flag(&mut g, "rtl", t.level % 2 == 1);
            flag(&mut g, "kerningOff", t.st.kerning == Some(false));
            line.runs.push(g);
            x += width;
        }
    }
    line.single = 1.2 * size;
    line.height = ctx.line_height(p, size);
    line.lead = if p["lineExact"].is_number() || p["lineHeight"].as_f64().is_some_and(|v| v != 100.)
    {
        0.88 / 1.2 * line.height
    } else {
        line.height - line.descent
    } - line.ascent;
    line
}
fn split(t: &Token, m: &dyn FontMetricsProvider, room: f64, once: bool) -> Vec<Token> {
    let mut cache = HashMap::new();
    let mut width = 0.;
    let mut start = 0;
    let mut pieces = vec![];
    let mut gs = t.s.grapheme_indices(true).peekable();
    while let Some((i, g)) = gs.next() {
        if once && gs.peek().is_none() {
            start = i;
            break;
        }
        let w = *cache.entry(g).or_insert_with(|| t.measure(m, g));
        if width + w > room {
            if once {
                start = i;
                break;
            }
            if i > start {
                if let Some(s) = t.s.get(start..i) {
                    pieces.push(t.with(s.into()))
                }
                start = i;
                width = 0.;
            }
        }
        width += w;
    }
    if once
        && start > 0
        && let Some(s) = t.s.get(..start)
    {
        pieces.push(t.with(s.into()))
    }
    if let Some(s) = t.s.get(start..) {
        pieces.push(t.with(s.into()))
    }
    pieces
}
pub(super) fn wrap(p: &Value, ctx: &Context, avail: f64, first: f64, origin: f64) -> Vec<Line> {
    let m = ctx.m;
    let mut all = bidi(tokens(p, ctx), p["rtl"].as_bool());
    for (i, t) in all.iter_mut().enumerate() {
        t.order = i;
        t.substitute(m)
    }
    let mut lines = vec![];
    let mut current = vec![];
    let mut used = 0.;
    let mut ended = false;
    let tab = px(p["defTabSz"].as_f64().unwrap_or(914400.), ctx.scale).max(1.);
    let room = |lines: &[Line]| {
        if lines.is_empty() {
            avail - first
        } else {
            avail
        }
    };
    for mut t in all {
        ended = t.s == "\n";
        if ended {
            lines.push(build(std::mem::take(&mut current), p, ctx, Some(t.src)));
            used = 0.;
            continue;
        }
        if t.s == "\t" {
            let cursor = origin + if lines.is_empty() { first } else { 0. } + used;
            let stop = array(&p["tabStops"])
                .iter()
                .map(|s| px(n(&s["pos"]), ctx.scale))
                .find(|v| *v > cursor + 0.5);
            t.tab =
                Some((stop.unwrap_or_else(|| ((cursor / tab).floor() + 1.) * tab) - cursor).max(0.))
        }
        let mut w = t.width(m);
        if ctx.wrap && t.mid && !current.is_empty() && used + w > room(&lines) {
            let mut parts = split(&t, m, room(&lines) - used, true);
            if let (Some(tail), Some(head)) = (parts.pop(), parts.pop()) {
                current.push(head);
                lines.push(build(std::mem::take(&mut current), p, ctx, None));
                used = 0.;
                t = tail;
                w = t.width(m);
            }
        }
        let [hang, _, _] = t.rules;
        let over = if p["hangingPunct"] != false
            && !t.space
            && let Some(c) = t.s.chars().last().filter(|c| hang.contains(*c))
        {
            t.measure(m, &c.to_string())
        } else {
            0.
        };
        if ctx.wrap && !current.is_empty() && used + w - over > room(&lines) && !t.space {
            let mut carry = Vec::new();
            while current.len() > 1 && p["eaLnBrk"] != false {
                let head = carry.last().unwrap_or(&t);
                let Some(last) = current.last() else { break };
                let [_, no_start, _] = head.rules;
                let [_, _, no_end] = last.rules;
                let forbidden = |s: &str, rules: &str| s.chars().count() == 1 && rules.contains(s);
                if last.space || (!forbidden(&head.s, no_start) && !forbidden(&last.s, no_end)) {
                    break;
                }
                if let Some(v) = current.pop() {
                    carry.push(v)
                }
            }
            lines.push(build(current, p, ctx, None));
            carry.reverse();
            used = carry.iter().map(|v| v.width(m)).sum();
            current = carry;
        }
        if ctx.wrap
            && current.is_empty()
            && w - over > room(&lines)
            && !t.space
            && t.s.encode_utf16().nth(1).is_some()
        {
            let mut parts = split(&t, m, room(&lines), false);
            if let Some(tail) = parts.pop() {
                for part in parts {
                    lines.push(build(vec![part], p, ctx, None))
                }
                used += tail.width(m);
                current.push(tail);
            }
        } else {
            current.push(t);
            used += w;
        }
    }
    if !current.is_empty() || ended || lines.is_empty() {
        lines.push(build(current, p, ctx, None))
    }
    lines
}
pub(super) fn justify(runs: &mut Vec<Value>, extra: f64, m: &dyn FontMetricsProvider) -> bool {
    if extra <= 0. {
        return false;
    }
    let spaces: usize = runs
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let s = text(&r["text"]);
            let s = if i + 1 == runs.len() {
                s.trim_end_matches(' ')
            } else {
                s
            };
            s.matches(' ').count()
        })
        .sum();
    if spaces == 0 || runs.iter().any(|r| truth(r, "rtl")) {
        let count: usize = runs.iter().map(|r| text(&r["text"]).chars().count()).sum();
        if count <= 1 {
            return false;
        }
        let per = extra / (count - 1) as f64;
        let mut used = 0.;
        for r in runs {
            let chars = text(&r["text"]).chars().count() as f64;
            r["x"] = json!(n(&r["x"]) + used * per);
            r["widthPx"] = json!(n(&r["widthPx"]) + chars * per);
            set(r, "justifyExtraPx", json!(per));
            used += chars;
        }
        return true;
    }
    let mut result = vec![];
    let mut left = spaces;
    let mut shift = 0.;
    let per = extra / spaces as f64;
    for mut r in std::mem::take(runs) {
        let mut s = text(&r["text"]);
        let mut x = n(&r["x"]) + shift;
        if left == 0 || !s.contains(' ') {
            r["x"] = json!(x);
            result.push(r);
            continue;
        }
        let style = RunStyle {
            font_family: text(&r["fontFamily"]).into(),
            font_size_px: JsNum(n(&r["fontSizePx"])),
            bold: truth(&r, "bold"),
            italic: truth(&r, "italic"),
            kerning: None,
            subst_script: None,
            latin_only: None,
            redact: None,
        };
        let mut parts = vec![];
        let mut sum = 0.;
        while !s.is_empty() {
            let tail = s.trim_start_matches(|c| c != ' ').trim_start_matches(' ');
            let Some(f) = s.get(..s.len() - tail.len()) else {
                break;
            };
            let w = m.measure(f, &style) + n(&r["letterSpacingPx"]) * f.chars().count() as f64;
            parts.push((f, w));
            sum += w;
            s = tail;
        }
        let norm = if sum > 0. { n(&r["widthPx"]) / sum } else { 1. };
        for (f, w) in parts {
            let used = left.min(f.len() - f.trim_end_matches(' ').len());
            left -= used;
            let add = used as f64 * per;
            let width = w * norm + add;
            let mut frag = r.clone();
            frag["text"] = json!(f);
            frag["x"] = json!(x);
            frag["widthPx"] = json!(width);
            result.push(frag);
            x += width;
            shift += add;
        }
    }
    *runs = result;
    true
}
