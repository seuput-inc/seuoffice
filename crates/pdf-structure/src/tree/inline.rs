//! Script-aware soft wraps, style coalescing and footnote references.
use super::*;

pub(super) fn line_text(line: &V) -> String {
    arr(&line["spans"]).iter().map(|p| s(&p["text"])).collect()
}
pub(super) fn text(lines: &[V]) -> String {
    lines.iter().map(line_text).collect::<Vec<_>>().join(" ")
}
pub(super) fn size(line: &V) -> f64 {
    arr(&line["spans"])
        .iter()
        .map(|p| n(&p["fontSize"]))
        .fold(1., f64::max)
}

fn particle(prev: &str, next: &str) -> bool {
    prev.ends_with(|c: char| ('가'..='힣').contains(&c))
        && matches!(
            trim(next).split(is_js_space).next().unwrap_or_default(),
            "은" | "는"
                | "을"
                | "를"
                | "의"
                | "에"
                | "에서"
                | "에게"
                | "에게서"
                | "께"
                | "께서"
                | "으로"
                | "로"
                | "으로서"
                | "으로써"
                | "과"
                | "와"
                | "부터"
                | "까지"
                | "처럼"
                | "이나"
                | "라도"
                | "마저"
                | "조차"
                | "밖에"
                | "뿐"
                | "이랑"
                | "랑"
        )
}
fn no_space(span: &V) -> bool {
    matches!(s(&span["script"]), "cjk" | "kana" | "thai")
}
fn seam_hyphen(prev: &V, next: &V) -> bool {
    static LEFT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::with_flags(r"\p{Script=Latin}[-\u00ad‐]$", "u").ok());
    static RIGHT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::with_flags(r"^(?=\p{Script=Latin})\p{Ll}", "u").ok());
    LEFT.as_ref()
        .is_some_and(|p| p.find(trim(&line_text(prev))).is_some())
        && RIGHT
            .as_ref()
            .is_some_and(|p| p.find(trim(&line_text(next))).is_some())
}
fn wrap(out: &mut Vec<V>, prev: &V, next: &V, seam: bool) {
    if next["hardBreakBefore"] == true && !seam {
        out.push(json!({"kind":"lineBreak"}));
        return;
    }
    let Some(last) = out.iter_mut().rev().find(|r| r["kind"] != "footnoteRef") else {
        return;
    };
    let Some(V::String(t)) = last.get_mut("text") else {
        return;
    };
    let hyphens = ['-', '\u{ad}', '‐'];
    let end = t.trim_end_matches(is_js_space);
    if prev["endsWithHyphen"] == true || (seam && seam_hyphen(prev, next)) {
        t.truncate(end.strip_suffix(hyphens).unwrap_or(end).len());
    } else if seam && end.ends_with(hyphens) {
        t.truncate(end.len());
    } else if let (Some(a), Some(b)) = (arr(&prev["spans"]).last(), arr(&next["spans"]).first())
        && !no_space(a)
        && !no_space(b)
        && !t.ends_with(is_js_space)
        && !particle(t, &line_text(next))
    {
        t.push(' ');
    }
}

fn href(value: &str, page: &impl Fn(usize) -> Option<usize>) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let Some(digits) = value
        .strip_prefix("#_pdfpage")
        .filter(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))
    else {
        return Some(value.to_owned());
    };
    let target = page(digits.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!("#page={target}"))
}

pub(super) fn lines<'a>(
    segments: impl IntoIterator<Item = &'a [V]>,
    page: impl Fn(usize) -> Option<usize>,
    mut note: impl FnMut(&str),
) -> Vec<V> {
    let mut out = Vec::<V>::new();
    let mut prev = None;
    for segment in segments {
        for (i, line) in segment.iter().enumerate() {
            if let Some(p) = prev {
                wrap(&mut out, p, line, i == 0);
            }
            prev = Some(line);
            for span in arr(&line["spans"]) {
                if span["invisible"] == true {
                    continue;
                }
                let text = s(&span["text"]);
                if let Some(id) = span["noteRef"].as_str() {
                    note(id);
                    out.push(json!({"kind":"footnoteRef","id":id}));
                    if trim(text).is_empty() {
                        continue;
                    }
                }
                if text.is_empty() {
                    continue;
                }
                let link = href(s(&span["href"]), &page);
                let bold = span["bold"] == true;
                let italic = span["italic"] == true;
                if let Some(last) = out.last_mut()
                    && last["kind"] == "text"
                    && (last["bold"] == true) == bold
                    && (last["italic"] == true) == italic
                    && last["href"].as_str() == link.as_deref()
                    && let Some(V::String(t)) = last.get_mut("text")
                {
                    t.push_str(text);
                    continue;
                }
                let mut r = json!({"kind":"text","text":text});
                if bold {
                    put(&mut r, "bold", true);
                }
                if italic {
                    put(&mut r, "italic", true);
                }
                if let Some(h) = link {
                    put(&mut r, "href", h);
                }
                out.push(r);
            }
        }
    }
    out.retain(|r| r["text"] != "");
    if let Some(V::String(t)) = out.first_mut().and_then(|r| r.get_mut("text")) {
        *t = t.trim_start_matches(is_js_space).to_owned();
    }
    if let Some(V::String(t)) = out.last_mut().and_then(|r| r.get_mut("text")) {
        t.truncate(t.trim_end_matches(is_js_space).len());
    }
    out.retain(|r| r["text"] != "");
    out
}

pub(super) fn standalone(args: &V) -> V {
    let mut rest = arr(&args["lines"]);
    let mut segments = Vec::new();
    let mut offset = 0;
    let seams: BTreeSet<_> = arr(&args["seams"])
        .iter()
        .filter_map(V::as_u64)
        .filter_map(|n| usize::try_from(n).ok())
        .collect();
    for seam in seams {
        if let Some((a, b)) = rest.split_at_checked(seam - offset) {
            segments.push(a);
            rest = b;
            offset = seam;
        }
    }
    segments.push(rest);
    let mut refs = Vec::new();
    let runs = lines(
        segments,
        |i| {
            args["pages"]
                .get(i.to_string())
                .and_then(V::as_u64)
                .and_then(|v| usize::try_from(v).ok())
        },
        |id| refs.push(id.to_owned()),
    );
    json!({"runs":runs,"refs":refs})
}
