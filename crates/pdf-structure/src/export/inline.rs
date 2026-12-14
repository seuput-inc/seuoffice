//! CommonMark emphasis, inline math and escapes.
use super::markdown::Writer;
use super::*;
use std::sync::LazyLock;

fn currency(t: &str) -> bool {
    let mut words = t.split(space).filter(|w| !w.is_empty());
    let amount = |w: &str| {
        w.starts_with(|c: char| c.is_ascii_digit())
            && w.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b','))
    };
    if !words.next().is_some_and(amount) || !words.next_back().is_some_and(amount) {
        return false;
    }
    static LETTERS: LazyLock<Option<regress::Regex>> =
        LazyLock::new(|| regress::Regex::with_flags(r"^[\p{L}\p{N}]+$", "u").ok());
    words.all(|w| LETTERS.as_ref().is_some_and(|r| r.find(w).is_some()))
}
fn math_start(t: &str) -> Option<(&str, &str)> {
    let (latex, after) = t.strip_prefix('$')?.split_once('$')?;
    if latex.is_empty()
        || latex.starts_with(space)
        || latex.ends_with(space)
        || latex.ends_with('\\')
        || latex.contains('\n')
        || after.starts_with(|c: char| c == '$' || c.is_ascii_digit())
        || currency(latex)
    {
        return None;
    }
    Some((t.get(..t.len() - after.len())?, latex))
}
pub(super) fn match_math(text: &str) -> V {
    math_start(text).map_or(V::Null, |(raw, latex)| json!({"raw":raw,"latex":latex}))
}
pub(super) fn contains_math(text: &str) -> bool {
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if c == '$'
            && !escaped
            && let Some(rest) = text.get(i..)
            && (rest.starts_with("$$") || math_start(rest).is_some())
        {
            return true;
        }
        escaped = c == '\\' && !escaped;
    }
    false
}

pub(super) fn code(text: &str, display: bool) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat((longest + 1).max(if display { 3 } else { 1 }));
    if display {
        return format!("{fence}latex\n{text}\n{fence}");
    }
    let pad = if text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && !trim(text).is_empty())
    {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}
fn formula(text: &str, host: &mut Writer) -> String {
    let mut t = String::new();
    let mut pending = false;
    for ch in trim(text).chars() {
        if ch == '\n' {
            t.truncate(t.trim_end_matches(space).len());
            pending = true;
        } else if !pending || !space(ch) {
            if pending {
                t.push(' ');
                pending = false;
            }
            t.push(ch)
        }
    }
    if t.is_empty() || t.contains('$') {
        host.formula_warning();
        return code(&t, false);
    }
    if t.ends_with('\\') {
        t.push_str("{}")
    }
    if currency(&t) {
        t.insert_str(0, "{}")
    }
    format!("${t}$")
}
fn target(href: &str) -> Option<String> {
    let h = trim(href);
    let (protocol, _) = h.split_once(':')?;
    if !matches!(
        protocol.to_ascii_lowercase().as_str(),
        "http" | "https" | "ftp" | "mailto" | "tel"
    ) {
        return None;
    }
    Some(
        h.replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('<', "%3C")
            .replace('>', "%3E"),
    )
}

#[derive(Clone, Default, PartialEq)]
struct Marks {
    bold: bool,
    italic: bool,
    href: Option<std::rc::Rc<str>>,
}
impl Marks {
    fn shared(&self, other: &Self) -> Self {
        Self {
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            href: self.href.clone().filter(|_| self.href == other.href),
        }
    }
    fn closes(&self, next: &Self) -> bool {
        self.bold && !next.bold || self.italic && !next.italic
    }
    fn carries(&self, mark: char) -> bool {
        match mark {
            'a' => self.href.is_some(),
            'b' => self.bold,
            _ => self.italic,
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Text,
    Break,
    Math,
    Footnote,
    Marker,
}
struct Segment {
    kind: Kind,
    text: String,
    marks: Marks,
}
impl Segment {
    fn solid(&self) -> bool {
        self.kind == Kind::Text && !trim(&self.text).is_empty()
    }
    fn plain(kind: Kind, text: String) -> Self {
        Self {
            kind,
            text,
            marks: Marks::default(),
        }
    }
}
fn merge(segs: &mut Vec<Segment>, seg: Segment) {
    if seg.kind == Kind::Text
        && let Some(last) = segs.last_mut()
        && last.kind == Kind::Text
        && last.marks == seg.marks
    {
        last.text.push_str(&seg.text)
    } else {
        segs.push(seg)
    }
}
#[derive(PartialEq, Clone, Copy)]
pub(super) enum Mode {
    Block,
    Caption,
    Heading,
    Table,
}

struct Escape {
    brackets: bool,
    dollars: bool,
    table: bool,
}
impl Escape {
    fn new(runs: &[V], mode: Mode) -> Self {
        let plain: String = runs
            .iter()
            .map(|r| match s(r, "kind") {
                "text" => s(r, "text"),
                "lineBreak" => "\n",
                _ => "",
            })
            .collect();
        let label = plain.trim_start_matches(space).strip_prefix('[');
        let brackets = plain.contains("](")
            || plain.contains("[^")
            || label.is_some_and(|p| {
                p.starts_with(" ]")
                    || p.starts_with("x]")
                    || p.starts_with("X]")
                    || p.split_once(']')
                        .is_some_and(|(k, end)| !k.is_empty() && end.starts_with(':'))
            });
        Self {
            brackets,
            dollars: runs.iter().any(|r| r["kind"] == "math") || contains_math(&plain),
            table: mode == Mode::Table,
        }
    }
    fn text(&self, text: &str) -> String {
        let mut out = String::new();
        for (i, c) in text.char_indices() {
            if matches!(c, '\\' | '`' | '*' | '_' | '~')
                || self.brackets && matches!(c, '[' | ']')
                || self.dollars && c == '$'
                || self.table && c == '|'
            {
                out.push('\\')
            }
            match c {
                '<' => out.push_str("&lt;"),
                '\u{a0}' => out.push_str("&nbsp;"),
                '&' if text.get(i + 1..).is_some_and(|tail| {
                    let tail = tail.strip_prefix('#').unwrap_or(tail);
                    let rest = tail.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
                    rest.len() < tail.len() && rest.starts_with(';')
                }) =>
                {
                    out.push_str("&amp;")
                }
                _ => out.push(c),
            }
        }
        out
    }
}

fn segments(runs: &[V], mode: Mode, esc: &Escape, host: &mut Writer) -> Vec<Segment> {
    let mut segs: Vec<Segment> = Vec::new();
    let mut texts = runs
        .iter()
        .filter(|r| r["kind"] == "text" && !trim(s(r, "text")).is_empty())
        .peekable();
    let remove_bold =
        mode == Mode::Heading && texts.peek().is_some() && texts.all(|r| r["bold"] == true);
    for run in runs {
        match s(run, "kind") {
            "text" => {
                let src = s(run, "text");
                if src.is_empty() {
                    continue;
                }
                static LINES: LazyLock<Option<jscompat::JsRegex>> =
                    LazyLock::new(|| jscompat::JsRegex::new(r"[ \t]*[\r\n]+[ \t]*", "").ok());
                let text = if src.contains(['\r', '\n'])
                    && let Some(re) = LINES.as_ref()
                {
                    re.replace_all(src, |_| " ".into())
                } else {
                    src.to_string()
                };
                let marks = Marks {
                    bold: !remove_bold && run["bold"] == true,
                    italic: run["italic"] == true,
                    href: target(s(run, "href")).map(Into::into),
                };
                merge(
                    &mut segs,
                    Segment {
                        kind: Kind::Text,
                        text,
                        marks,
                    },
                );
            }
            "lineBreak" => {
                if mode == Mode::Heading {
                    segs.push(Segment::plain(Kind::Text, " ".into()))
                } else {
                    segs.push(Segment::plain(Kind::Break, String::new()))
                }
            }
            "math" => {
                if let Some(prev) = segs.last_mut()
                    && prev.kind == Kind::Math
                {
                    prev.text.push(' ');
                    prev.text.push_str(s(run, "latex"))
                } else {
                    segs.push(Segment::plain(Kind::Math, s(run, "latex").into()))
                }
            }
            _ => {
                if let Some(n) = host.reference(s(run, "id")) {
                    segs.push(Segment::plain(Kind::Footnote, format!("[^{n}]")))
                } else if !s(run, "marker").is_empty() {
                    segs.push(Segment::plain(Kind::Marker, esc.text(s(run, "marker"))))
                }
            }
        }
    }
    // Intersect marks from the closest solid text on each side.
    let mut prev = Marks::default();
    for seg in &mut segs {
        if seg.kind == Kind::Math {
            seg.text = formula(&seg.text, host);
            if esc.table {
                seg.text = seg.text.replace('|', "\\|")
            }
        }
        if seg.solid() {
            prev = seg.marks.clone()
        } else {
            seg.marks = prev.clone()
        }
    }
    let mut next = Marks::default();
    for seg in segs.iter_mut().rev() {
        if seg.solid() {
            next = seg.marks.clone()
        } else {
            seg.marks = seg.marks.shared(&next);
            if seg.kind == Kind::Footnote {
                seg.marks.href = None
            }
        }
        if mode == Mode::Caption {
            seg.marks.italic = true
        }
    }
    let mut after_break = true;
    segs.retain_mut(|seg| {
        let is_break = seg.kind == Kind::Break;
        if is_break && after_break {
            return false;
        }
        if after_break && seg.kind == Kind::Text {
            seg.text = seg.text.trim_start_matches(space).into()
        }
        after_break = is_break;
        true
    });
    if segs.last().is_some_and(|seg| seg.kind == Kind::Break) {
        segs.pop();
    }
    let mut before_break = true;
    for seg in segs.iter_mut().rev() {
        if before_break && seg.kind == Kind::Text {
            seg.text.truncate(seg.text.trim_end_matches(space).len())
        }
        before_break = seg.kind == Kind::Break;
    }
    segs.retain(|seg| seg.kind != Kind::Text || !seg.text.is_empty());
    peel(segs)
}

fn punctuation(c: char) -> bool {
    static PUNCT: LazyLock<Option<regress::Regex>> =
        LazyLock::new(|| regress::Regex::with_flags(r"[\p{P}\p{S}]", "u").ok());
    PUNCT
        .as_ref()
        .is_some_and(|r| r.find(c.encode_utf8(&mut [0; 4])).is_some())
}

fn peel(segs: Vec<Segment>) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for mut seg in segs {
        if let Some(prev) = out.last_mut()
            && prev.kind == Kind::Text
            && seg.kind == Kind::Text
            && !prev.text.ends_with(space)
            && !seg.text.starts_with(space)
        {
            let marks = prev.marks.shared(&seg.marks);
            let word = |c: char| c.len_utf16() > 1 || !punctuation(c);
            if prev.marks.closes(&seg.marks)
                && marks == seg.marks
                && seg.text.starts_with(word)
                && prev.text.ends_with(punctuation)
            {
                let text = prev
                    .text
                    .split_off(prev.text.trim_end_matches(punctuation).len());
                if prev.text.is_empty() {
                    out.pop();
                }
                out.push(Segment {
                    kind: Kind::Text,
                    text,
                    marks,
                });
            } else if seg.marks.closes(&prev.marks)
                && marks == prev.marks
                && prev.text.ends_with(word)
                && seg.text.starts_with(punctuation)
            {
                let rest = seg
                    .text
                    .split_off(seg.text.len() - seg.text.trim_start_matches(punctuation).len());
                out.push(Segment {
                    kind: Kind::Text,
                    text: seg.text,
                    marks,
                });
                if rest.is_empty() {
                    continue;
                }
                seg.text = rest;
            }
        }
        out.push(seg)
    }
    let mut merged = Vec::new();
    for seg in out {
        merge(&mut merged, seg)
    }
    merged
}

fn opener(mark: char) -> &'static str {
    match mark {
        'a' => "[",
        'b' => "**",
        _ => "*",
    }
}
fn close(out: &mut String, mark: char, href: Option<&str>) {
    if mark == 'a' {
        out.push_str("](");
        out.push_str(href.unwrap_or_default());
        out.push(')')
    } else {
        out.push_str(opener(mark))
    }
}

pub(super) fn render(runs: &[V], mode: Mode, host: &mut Writer) -> Result<String, String> {
    if runs.len() > 200_000 {
        return Err(TOO_LARGE.into());
    }
    let esc = Escape::new(runs, mode);
    let segs = segments(runs, mode, &esc, host);
    let mut out = String::new();
    let mut pending = "";
    let mut last = None;
    let mut note_start = false;
    let mut stack: Vec<(char, Option<&str>)> = Vec::new();
    let mut durations = HashMap::new();
    for (k, seg) in segs.iter().enumerate() {
        let target = &seg.marks;
        let keep = stack
            .iter()
            .take_while(|(m, h)| target.carries(*m) && (*m != 'a' || *h == target.href.as_deref()))
            .count();
        let mut between = String::new();
        for (mark, href) in stack.drain(keep..).rev() {
            close(&mut between, mark, href)
        }
        // Longest span opens first. Cache its end across close/reopen boundaries.
        let mut opening = Vec::new();
        for mark in ['a', 'b', 'i'] {
            if !target.carries(mark) || stack.iter().any(|(m, _)| *m == mark) {
                continue;
            }
            let end = durations.entry(mark).or_insert(0);
            if *end <= k {
                *end = k + segs
                    .get(k..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|s| {
                        s.marks.carries(mark) && (mark != 'a' || s.marks.href == target.href)
                    })
                    .count()
            }
            opening.push((mark, *end))
        }
        opening.sort_by_key(|(_, end)| std::cmp::Reverse(*end));
        between.push_str(&esc.text(pending));
        pending = "";
        let mut core = match seg.kind {
            Kind::Text => {
                let t = seg.text.trim_start_matches(space);
                between.push_str(
                    &esc.text(seg.text.get(..seg.text.len() - t.len()).unwrap_or_default()),
                );
                let inner = t.trim_end_matches(space);
                pending = t.get(inner.len()..).unwrap_or_default();
                esc.text(inner)
            }
            Kind::Break => if esc.table { "<br>" } else { "  \n" }.into(),
            _ => seg.text.clone(),
        };
        if between.is_empty() && opening.is_empty() && seg.kind == Kind::Text {
            if last == Some(Kind::Footnote)
                && (core.starts_with(['(', '[']) || note_start && core.starts_with(':'))
            {
                core.insert(0, '\\')
            }
            if last == Some(Kind::Math)
                && let Some(c) = core.bytes().next()
                && c.is_ascii_digit()
            {
                core.replace_range(..1, &format!("&#{c};"))
            }
        }
        let bracket = opening
            .first()
            .map_or(seg.kind == Kind::Footnote, |(mark, _)| *mark == 'a');
        if between.is_empty()
            && bracket
            && last == Some(Kind::Text)
            && out.ends_with(['!', ']'])
            && out
                .bytes()
                .rev()
                .skip(1)
                .take_while(|b| *b == b'\\')
                .count()
                .is_multiple_of(2)
        {
            out.insert(out.len() - 1, '\\')
        }
        out.push_str(&between);
        for (mark, _) in opening {
            out.push_str(opener(mark));
            stack.push((mark, target.href.as_deref()))
        }
        if seg.kind == Kind::Footnote {
            note_start = out.is_empty() || out.ends_with('\n')
        }
        out.push_str(&core);
        if out.len() > MAX_OUTPUT {
            return Err(TOO_LARGE.into());
        }
        last = Some(seg.kind)
    }
    for (mark, href) in stack.into_iter().rev() {
        close(&mut out, mark, href)
    }
    Ok(out)
}
