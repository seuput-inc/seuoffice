//! Document-order Markdown output, with notes drained by first reference.
use super::inline::{Mode, code, render};
use super::*;

fn escape_lines(text: &str) -> String {
    text.split('\n')
        .enumerate()
        .map(|(i, line)| {
            let leading = line.trim_start_matches(space);
            let bare = trim(line);
            let table = i > 0
                && line.contains('|')
                && !bare.trim_matches('|').is_empty()
                && bare
                    .strip_prefix('|')
                    .unwrap_or(bare)
                    .strip_suffix('|')
                    .unwrap_or_else(|| bare.strip_prefix('|').unwrap_or(bare))
                    .split('|')
                    .all(|cell| {
                        let x = trim(cell);
                        let y = x.strip_prefix(':').unwrap_or(x);
                        let z = y.strip_suffix(':').unwrap_or(y);
                        !z.is_empty() && z.bytes().all(|b| b == b'-')
                    });
            let tail = line.trim_start_matches(' ');
            let indent = line.len() - tail.len();
            let mut result = line.to_string();
            if table {
                result.insert(line.len() - leading.len(), '\\')
            } else if indent <= 3 && !bare.is_empty() {
                let sep = |x: &str| x.is_empty() || x.starts_with(space);
                let digits = tail.trim_start_matches(|c: char| c.is_ascii_digit());
                let n = tail.len() - digits.len();
                let heading = tail.trim_start_matches('#');
                if (1..=9).contains(&n) && digits.strip_prefix(['.', ')']).is_some_and(sep) {
                    result.insert(indent + n, '\\')
                } else if tail.starts_with('>')
                    || (1..=6).contains(&(tail.len() - heading.len())) && sep(heading)
                    || tail.strip_prefix(['-', '+', '*']).is_some_and(sep)
                    || (i > 0 || bare.len() >= 3) && bare.bytes().all(|b| b == b'-')
                    || i > 0 && bare.bytes().all(|b| b == b'=')
                {
                    result.insert(indent, '\\')
                }
            }
            result
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Default)]
pub(super) struct Writer<'a> {
    page: usize,
    notes: HashMap<&'a str, &'a V>,
    numbers: HashMap<String, usize>,
    order: Vec<String>,
    warnings: Vec<V>,
    out: String,
    list: Vec<(usize, usize, bool)>,
    assets: Vec<V>,
    records: Vec<V>,
    paths: HashMap<String, String>,
}

impl Writer<'_> {
    pub(super) fn formula_warning(&mut self) {
        let page = self.page;
        self.warnings.push(json!({"kind":"formulaAsCode","page":page,"message":format!("a formula on page {page} was written as code")}));
    }
    pub(super) fn reference(&mut self, id: &str) -> Option<usize> {
        if !self.notes.contains_key(id) {
            let page = self.page;
            self.warnings.push(json!({"kind":"footnoteMissing","page":page,"footnoteId":id,"message":format!("a footnote marker on page {page} has no note")}));
            return None;
        }
        Some(*self.numbers.entry(id.into()).or_insert_with(|| {
            self.order.push(id.into());
            self.order.len()
        }))
    }
    fn push(&mut self, text: String) {
        if !text.is_empty() {
            self.list.clear();
            if !self.out.is_empty() {
                self.out.push_str("\n\n")
            }
            self.out.push_str(&text);
        }
    }
    fn list_item(&mut self, b: &V, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let ordered = b["ordered"] == true;
        let level = number(b, "level").min(self.list.len());
        if level > 128 {
            return Err(TOO_LARGE.into());
        }
        if level == 0 && self.list.first().is_some_and(|v| v.2 != ordered) {
            self.list.clear()
        }
        let printed = trim(s(b, "marker"));
        let start = printed.strip_prefix('(').unwrap_or(printed);
        let start = start.strip_suffix(')').unwrap_or(start);
        let start = start.strip_suffix(['.', ')']).unwrap_or(start);
        let count = if let Some((_, prev, kind)) = self.list.get(level)
            && ordered == *kind
        {
            prev + 1
        } else if start.len() <= 9 && start.bytes().all(|b| b.is_ascii_digit()) {
            start.parse().unwrap_or(1)
        } else {
            1
        };
        if !self.out.is_empty() {
            self.out
                .push_str(if self.list.is_empty() { "\n\n" } else { "\n" })
        }
        self.list.truncate(level);
        let indent = self.list.last().map_or(0, |v| v.0);
        let marker = if ordered {
            format!("{count}.")
        } else {
            "-".into()
        };
        let col = indent + marker.len() + 1;
        self.list.push((col, count, ordered));
        self.out
            .push_str(&format!("{}{marker} ", " ".repeat(indent)));
        for (k, line) in escape_lines(text).split('\n').enumerate() {
            if k > 0 {
                self.out.push('\n');
                self.out.push_str(&" ".repeat(col))
            }
            self.out.push_str(line);
            if self.out.len() > MAX_OUTPUT {
                return Err(TOO_LARGE.into());
            }
        }
        Ok(())
    }

    fn table(&mut self, table: &V) -> Result<(), String> {
        let (rows, cols) = grid(table)?;
        if rows == 0 || cols == 0 {
            return Ok(());
        }
        let mut cells = vec![String::new(); rows * cols];
        for c in items(&table["cells"]) {
            let Some((r, col)) = cell_pos(c, rows, cols) else {
                continue;
            };
            let mut runs = Vec::new();
            for (k, p) in items(&c["paragraphs"]).iter().enumerate() {
                if k > 0 {
                    runs.push(json!({"kind":"lineBreak"}))
                }
                runs.extend_from_slice(items(p));
            }
            if let Some(value) = cells.get_mut(r * cols + col) {
                *value = render(&runs, Mode::Table, self)?
            }
        }
        let mut text = String::new();
        for (k, row) in cells.chunks(cols).enumerate() {
            if k > 0 {
                text.push('\n')
            }
            text.push_str(&format!("| {} |", row.join(" | ")));
            if k == 0 {
                text.push_str(&format!("\n|{}", " --- |".repeat(cols)))
            }
        }
        self.push(text);
        Ok(())
    }
    fn image(&mut self, b: &V) -> Result<(), String> {
        let page = self.page;
        if b["kind"] == "image" && (b["placeholder"] == true || b["empty"] == true) {
            self.warnings.push(json!({"kind":"figureWithoutImage","page":page,"message":format!("a figure on page {page} has no image data")}));
            return Ok(());
        }
        let digest = hash(b)?;
        let path = self.paths.entry(digest.into()).or_insert_with(|| {
            let name = format!("{digest}.{}", extension(b));
            let path = format!("assets/{name}");
            self.assets.push(
                json!({"name":name,"path":path,"sha256":digest,"mime":b["mime"],"data":b["data"]}),
            );
            self.records.push(json!({"name":name,"sha256":digest}));
            path
        });
        let text = format!("![]({path})");
        self.push(text);
        if b["kind"] == "pageImage" {
            self.warnings.push(json!({"kind":"pageAsImage","page":page,"reason":b["reason"],"message":format!("page {page} was inserted as an image")}));
        }
        Ok(())
    }
    fn block(&mut self, b: &V) -> Result<(), String> {
        self.page = number(b, "page");
        let runs = items(&b["runs"]);
        match s(b, "kind") {
            "heading" => {
                let mut text = render(runs, Mode::Heading, self)?;
                if text.is_empty() {
                    return Ok(());
                }
                let prefix = text.trim_end_matches('#');
                if prefix.len() != text.len() && (prefix.is_empty() || prefix.ends_with(space)) {
                    text.insert(prefix.len(), '\\')
                }
                self.push(format!("{} {text}", "#".repeat(number(b, "level").min(6))));
            }
            "paragraph" if s(b, "figure").is_empty() => {
                let text = render(runs, Mode::Block, self)?;
                self.push(escape_lines(&text))
            }
            "listItem" => {
                let text = render(runs, Mode::Block, self)?;
                self.list_item(b, &text)?
            }
            "table" => self.table(&b["table"])?,
            "image" | "pageImage" => self.image(b)?,
            "math" => {
                let source = s(b, "latex")
                    .split(['\r', '\n'])
                    .map(|l| l.trim_end_matches(space))
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let latex = trim(&source);
                if latex.contains('$') {
                    self.formula_warning();
                    self.push(code(latex, true))
                } else if !latex.is_empty() {
                    self.push(format!("$$\n{latex}\n$$"))
                }
            }
            _ => {}
        }
        for k in ["caption", "captionTranslation"] {
            if let Some(c) = b.get(k) {
                let text = render(items(&c["runs"]), Mode::Caption, self)?;
                self.push(escape_lines(&text));
            }
        }
        Ok(())
    }
    fn drain(&mut self, next: &mut usize) -> Result<(), String> {
        while let Some(note) = self
            .order
            .get(*next)
            .and_then(|id| self.notes.get(id.as_str()))
            .copied()
        {
            *next += 1;
            self.page = number(note, "page");
            let mut body = format!("[^{next}]:");
            let mut first = true;
            for p in items(&note["blocks"]) {
                let text = render(items(&p["runs"]), Mode::Block, self)?;
                if !text.is_empty() {
                    body.push_str(if first { " " } else { "\n\n    " });
                    body.push_str(&escape_lines(&text).replace('\n', "\n    "));
                    first = false;
                }
            }
            self.push(body);
            if self.out.len() > MAX_OUTPUT {
                return Err(TOO_LARGE.into());
            }
        }
        Ok(())
    }
}

pub(super) fn write(tree: &V) -> Result<V, String> {
    let mut w = Writer::default();
    let notes = items(&tree["footnotes"]);
    for f in notes {
        w.notes.entry(s(f, "id")).or_insert(f);
    }
    for b in items(&tree["blocks"]) {
        w.block(b)?;
        if w.out.len() > MAX_OUTPUT || w.warnings.len() > 100_000 {
            return Err(TOO_LARGE.into());
        }
    }
    let mut next = 0;
    w.drain(&mut next)?;
    for note in notes {
        let id = s(note, "id");
        if w.numbers.contains_key(id) {
            continue;
        }
        let page = number(note, "page");
        w.warnings.push(json!({"kind":"footnoteUnreferenced","page":page,"footnoteId":id,"message":format!("a footnote on page {page} has no marker in the text")}));
        w.reference(id);
        w.drain(&mut next)?;
    }
    for page in items(&tree["footnoteLinkFailedPages"]) {
        w.warnings.push(json!({"kind":"footnoteLinkFailed","page":page,"message":format!("footnotes on page {page} could not be linked to their markers")}));
    }
    let mut pages = items(&tree["pages"])
        .iter()
        .filter(|p| p["status"] != "toc")
        .peekable();
    if pages.peek().is_some() && pages.all(|p| matches!(s(p, "status"), "scanned" | "degraded")) {
        w.warnings.push(json!({"kind":"allPagesAsImages","message":"every page was inserted as an image; reading the pages with AI can recover the text"}));
    }
    if !w.out.is_empty() {
        w.out.push('\n')
    }
    Ok(
        json!({"markdown":w.out,"warnings":w.warnings,"assets":w.assets,"manifestEntries":w.records}),
    )
}
