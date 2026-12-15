//! The per-page text used by the model and command-line reader.
use jscompat::{js_regex, trim};
use serde_json::{Value as V, json};
use std::collections::{BTreeMap, HashMap, HashSet};

fn items(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn image_note(b: &V) -> String {
    let page = &b["page"];
    if b["reason"] == "scanned" {
        format!("[page {page} is an image (scanned); no text layer]")
    } else {
        format!("[page {page} is an image; its text layer could not be read reliably]")
    }
}

#[derive(Default)]
struct Page<'a> {
    blocks: Vec<&'a V>,
    notes: Vec<&'a V>,
    toc: Vec<&'a V>,
}

// Number only notes without a printed marker, in first-reference order.
// A definition wins over a marker seen at the reference.
fn markers<'a>(doc: &'a V, whole: bool) -> HashMap<&'a str, String> {
    let mut order = Vec::new();
    let mut result = HashMap::new();
    let mut seen = HashSet::new();
    if whole {
        let mut visit = |runs: &'a V| {
            for r in items(runs).iter().filter(|r| r["kind"] == "footnoteRef") {
                let id = s(&r["id"]);
                if seen.insert(id) {
                    order.push(id);
                }
                let m = trim(s(&r["marker"]));
                if !m.is_empty() {
                    result.entry(id).or_insert_with(|| m.to_owned());
                }
            }
        };
        for b in items(&doc["blocks"]) {
            if b["kind"] == "table" {
                for cell in items(&b["table"]["cells"]) {
                    for p in items(&cell["paragraphs"]) {
                        visit(p);
                    }
                }
            } else {
                visit(&b["runs"]);
            }
            visit(&b["caption"]["runs"]);
        }
    }
    let own: HashMap<_, _> = items(&doc["footnotes"])
        .iter()
        .map(|n| {
            let id = s(&n["id"]);
            if seen.insert(id) {
                order.push(id);
            }
            (id, trim(s(&n["marker"])))
        })
        .collect();
    let mut next = 0;
    for id in order {
        if let Some(m) = own.get(id).filter(|m| !m.is_empty()) {
            result.insert(id, (*m).to_owned());
        } else if whole {
            result.entry(id).or_insert_with(|| {
                next += 1;
                next.to_string()
            });
        }
    }
    result
}

#[derive(Clone, Copy)]
enum Mode {
    Body,
    Heading,
    Cell,
}

struct Writer<'a> {
    markers: HashMap<&'a str, String>,
    callbacks: std::slice::Iter<'a, V>,
    requests: Vec<String>,
    collect: bool,
    remaining: usize,
}
impl Writer<'_> {
    fn charge(&mut self, n: usize) -> Result<(), String> {
        self.remaining = self
            .remaining
            .checked_sub(n)
            .ok_or("structured text too large")?;
        Ok(())
    }
    fn marker(&mut self, id: &str) -> Result<String, String> {
        if self.collect {
            self.requests.push(id.to_owned());
        }
        let m = self
            .callbacks
            .next()
            .map(s)
            .or_else(|| self.markers.get(id).map(String::as_str))
            .unwrap_or(id);
        self.remaining = self
            .remaining
            .checked_sub(m.len())
            .ok_or("footnote output too large")?;
        Ok(m.to_owned())
    }
    fn inline(&mut self, runs: &V, mode: Mode) -> Result<String, String> {
        let mut out = String::new();
        for r in items(runs) {
            match s(&r["kind"]) {
                "text" => out.push_str(
                    &js_regex!(r"[ \t]*[\r\n]+[ \t]*").replace_all(s(&r["text"]), |_| " ".into()),
                ),
                "lineBreak" => out.push_str(match mode {
                    Mode::Body => "\n",
                    Mode::Heading => " ",
                    Mode::Cell => "<br>",
                }),
                "math" => {
                    out.push('$');
                    out.push_str(trim(
                        &js_regex!(r"\s*[\r\n]+\s*").replace_all(s(&r["latex"]), |_| " ".into()),
                    ));
                    out.push('$');
                }
                "footnoteRef" => out.push_str(&format!("[^{}]", self.marker(s(&r["id"]))?)),
                _ => {}
            }
        }
        let mut empty = true;
        let lines = out
            .split('\n')
            .map(trim)
            .filter(|l| {
                let keep = !l.is_empty() || !empty;
                empty = l.is_empty();
                keep
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok(if matches!(mode, Mode::Cell) {
            trim(&lines).replace('|', r"\|")
        } else {
            trim(&lines).to_owned()
        })
    }
    fn table(&mut self, t: &V) -> Result<String, String> {
        let rows = t["rowCount"].as_u64().unwrap_or_default();
        let cols = t["colCount"].as_u64().unwrap_or_default();
        if rows == 0 || cols == 0 {
            return Ok(String::new());
        }
        let size = rows
            .checked_mul(cols)
            .filter(|n| *n <= 1_000_000)
            .ok_or("table too large")? as usize;
        self.charge(size * 6)?;
        let mut grid = vec![String::new(); size];
        for c in items(&t["cells"]) {
            let (Some(r), Some(k)) = (c["row"].as_u64(), c["col"].as_u64()) else {
                continue;
            };
            if r >= rows || k >= cols {
                continue;
            }
            let mut paragraphs = Vec::new();
            for p in items(&c["paragraphs"]) {
                let text = self.inline(p, Mode::Cell)?;
                if !text.is_empty() {
                    paragraphs.push(text);
                }
            }
            if let Some(cell) = grid.get_mut((r * cols + k) as usize) {
                *cell = paragraphs.join("<br>");
            }
        }
        let mut body = String::new();
        for (i, row) in grid.chunks(cols as usize).enumerate() {
            if i != 0 {
                body.push('\n');
            }
            body.push_str(&format!("| {} |", row.join(" | ")));
            if i == 0 {
                body.push_str(&format!("\n| {} |", vec!["---"; row.len()].join(" | ")));
            }
        }
        Ok(body)
    }
    fn render(&mut self, p: &Page<'_>) -> Result<String, String> {
        let mut parts: Vec<String> = Vec::new();
        let mut list: Vec<(bool, u64)> = Vec::new();
        for b in &p.blocks {
            let kind = s(&b["kind"]);
            let body = match kind {
                "paragraph" => self.inline(&b["runs"], Mode::Body)?,
                "heading" => {
                    let text = self.inline(&b["runs"], Mode::Heading)?;
                    if text.is_empty() {
                        continue;
                    }
                    let level = b["level"].as_u64().unwrap_or(1).min(6);
                    format!("{} {text}", "#".repeat(level as usize))
                }
                "math" => {
                    let latex = trim(s(&b["latex"]));
                    if latex.is_empty() {
                        continue;
                    }
                    format!("$$\n{latex}\n$$")
                }
                "pageImage" => image_note(b),
                "image" => "[figure]".into(),
                "table" => self.table(&b["table"])?,
                "listItem" => {
                    let text = self.inline(&b["runs"], Mode::Body)?;
                    if text.is_empty() {
                        continue;
                    }
                    let level = (b["level"].as_f64().unwrap_or_default() as usize).min(list.len());
                    let ordered = b["ordered"] == true;
                    let printed = trim(s(&b["marker"]));
                    let number = printed.strip_prefix('(').unwrap_or(printed);
                    let number = number.strip_suffix(')').unwrap_or(number);
                    let number = number.strip_suffix(['.', ')']).unwrap_or(number);
                    let num = if number.len() <= 9 && number.bytes().all(|c| c.is_ascii_digit()) {
                        number.parse::<u64>().ok()
                    } else {
                        None
                    };
                    let count = num.unwrap_or_else(|| {
                        list.get(level)
                            .filter(|(o, _)| *o == ordered)
                            .map_or(1, |(_, n)| n + 1)
                    });
                    let marker = if !ordered {
                        "-".to_owned()
                    } else if num.is_none() && !printed.is_empty() {
                        printed.to_owned()
                    } else {
                        format!("{count}.")
                    };
                    self.charge((level * 2 + 2).saturating_mul(text.split('\n').count()))?;
                    let indent = "  ".repeat(level);
                    let line = format!(
                        "{indent}{marker} {}",
                        text.replace('\n', &format!("\n{indent}  "))
                    );
                    if !list.is_empty()
                        && let Some(last) = parts.last_mut()
                    {
                        last.push('\n');
                        last.push_str(&line);
                    } else {
                        parts.push(line);
                    }
                    list.truncate(level);
                    list.push((ordered, count));
                    continue;
                }
                _ => continue,
            };
            let captions = [&b["caption"], &b["captionTranslation"]];
            let caps = if kind == "image" {
                2
            } else if kind == "table" {
                1
            } else {
                0
            };
            for above in [true, false] {
                if !above && !body.is_empty() {
                    list.clear();
                    parts.push(body.clone());
                }
                for c in captions
                    .iter()
                    .take(caps)
                    .filter(|c| c.is_object() && (c["position"] == "above") == above)
                {
                    let text = self.inline(&c["runs"], Mode::Body)?;
                    if !text.is_empty() {
                        list.clear();
                        parts.push(text);
                    }
                }
            }
        }
        if !p.toc.is_empty() {
            let mut toc = "Table of contents:".to_owned();
            for e in &p.toc {
                let level = (e["level"].as_f64().unwrap_or_default() as usize).saturating_sub(1);
                self.charge(level.saturating_mul(2))?;
                toc.push_str(&format!(
                    "\n{}- {}",
                    "  ".repeat(level),
                    trim(s(&e["title"]))
                ));
                let label = trim(s(&e["pageLabel"]));
                if !label.is_empty() {
                    toc.push_str(" … ");
                    toc.push_str(label);
                }
            }
            parts.push(toc);
        }
        if !p.notes.is_empty() {
            let mut notes = "Footnotes:".to_owned();
            for n in &p.notes {
                let mut text = String::new();
                for b in items(&n["blocks"]) {
                    let t = self.inline(&b["runs"], Mode::Body)?.replace('\n', " ");
                    if !t.is_empty() {
                        text.push(' ');
                        text.push_str(&t);
                    }
                }
                notes.push_str(&format!("\n[^{}]{text}", self.marker(s(&n["id"]))?));
            }
            parts.push(notes);
        }
        Ok(parts.join("\n\n"))
    }
}

pub fn dispatch(op: &str, a: &V) -> Result<V, String> {
    if op == "image" {
        return Ok(image_note(a).into());
    }
    let mut writer = Writer {
        markers: markers(a, op == "tree"),
        callbacks: items(&a["answers"]).iter(),
        requests: Vec::new(),
        collect: op == "requests",
        remaining: crate::MAX_JSON,
    };
    if matches!(op, "page" | "requests") {
        let page = Page {
            blocks: items(&a["blocks"]).iter().collect(),
            notes: items(&a["footnotes"]).iter().collect(),
            toc: items(&a["toc"]).iter().collect(),
        };
        let text = writer.render(&page)?;
        return Ok(if writer.collect {
            json!(writer.requests)
        } else {
            text.into()
        });
    }
    if op != "tree" {
        return Err("unknown structured text operation".into());
    }
    let mut pages = BTreeMap::<u64, Page>::new();
    let page = |v: &V| v["page"].as_u64().unwrap_or_default();
    for p in items(&a["pages"]) {
        pages.entry(page(p)).or_default();
    }
    for b in items(&a["blocks"]) {
        pages.entry(page(b)).or_default().blocks.push(b);
    }
    let mut seen = HashSet::new();
    for n in items(&a["footnotes"]) {
        if seen.insert(s(&n["id"])) {
            pages.entry(page(n)).or_default().notes.push(n);
        }
    }
    for e in items(&a["toc"]) {
        if let Some(p) = e["tocPage"].as_u64().and_then(|n| pages.get_mut(&n)) {
            p.toc.push(e);
        }
    }
    let mut out = Vec::new();
    for (page, p) in pages {
        out.push(json!({"page":page,"text":writer.render(&p)?}));
    }
    Ok(V::Array(out))
}
