//! Read-only drafts borrow lines from the IR. Only the segment lists change
//! when joining text across pages. Bound captions keep their draft indexes.
use super::*;
use headings::Style;

#[derive(Default)]
pub(super) struct PageMap<'a> {
    numbers: &'a [V],
    fingerprints: &'a [V],
    by_source: HashMap<usize, usize>,
}
impl PageMap<'_> {
    pub fn number(&self, i: usize) -> usize {
        self.numbers
            .get(i)
            .map_or(i.saturating_add(1), |v| n(v) as usize)
    }
    pub fn analyzed(&self, b: &V) -> Option<usize> {
        let p = usize::try_from(b["pageIndex"].as_u64()?).ok()?;
        self.by_source.get(&p.checked_add(1)?).copied()
    }
    fn fingerprint(&self, i: usize) -> &str {
        self.fingerprints.get(i).map(s).unwrap_or_default()
    }
}
struct Segment<'a> {
    page: usize,
    lines: &'a [V],
    rect: Rect,
}
pub(super) struct Draft<'a> {
    pub page: usize,
    ir: &'a V,
    rect: Rect,
    pub lines: &'a [V],
    segments: Vec<Segment<'a>>,
    pub text: String,
    pub style: Style,
    pub role: &'static str,
    pub level: usize,
    level_source: &'static str,
    cap: Option<(usize, &'static str)>,
    figure: Option<usize>,
}
impl<'a> Draft<'a> {
    fn new(page: usize, ir: &'a V, role: &'static str, lines: &'a [V]) -> Self {
        let rect = if role == "label" {
            Rect::bounds(lines)
        } else {
            Rect::of(ir)
        };
        let split = n(&ir["stitchedFromLine"]) as usize;
        let segments = if split > 0
            && split < lines.len()
            && let Some((a, b)) = lines.split_at_checked(split)
        {
            vec![
                Segment {
                    page,
                    lines: a,
                    rect: Rect::bounds(a),
                },
                Segment {
                    page: page + 1,
                    lines: b,
                    rect: Rect::bounds(b),
                },
            ]
        } else {
            vec![Segment { page, lines, rect }]
        };
        Self {
            page,
            ir,
            role,
            rect,
            lines,
            segments,
            text: inline::text(lines),
            style: Style::read(lines),
            level: 0,
            level_source: "",
            cap: None,
            figure: None,
        }
    }
    pub fn eligible(&self) -> bool {
        self.role == "paragraph"
            && self.segments.len() == 1
            && self.ir.get("tocEntry").is_none()
            && self.lines.len() <= headings::MAX_LINES
    }
    pub fn set_heading(&mut self, level: usize, source: &'static str) {
        self.role = "heading";
        self.level = level.clamp(1, 6);
        self.level_source = source;
    }
    fn joinable(&self) -> bool {
        self.role == "paragraph"
            && self.ir.get("cardId").is_none()
            && self.ir.get("tocEntry").is_none()
    }
}

fn classify(page: &V) -> &'static str {
    if page["ocrRecovered"] == true {
        "ocr"
    } else if page["scanned"] == true {
        "scanned"
    } else if page["degraded"] == true {
        "degraded"
    } else {
        "text"
    }
}
fn source(page: &V) -> &'static str {
    if page["ocrRecovered"] == true {
        "ocr"
    } else {
        "pdf"
    }
}

fn page_drafts<'a>(input: &'a V, index: usize, page: &'a V, out: &mut Vec<Draft<'a>>) {
    if matches!(classify(page), "scanned" | "degraded") {
        if let Some(render) = page.get("render") {
            out.push(Draft::new(index, render, "pageImage", &[]));
        }
        return;
    }
    let mut figures = HashMap::new();
    for (i, f) in arr(&input["figures"][index]).iter().enumerate() {
        for id in arr(&f["blocks"]) {
            figures.entry(n(id) as usize).or_insert((i, f));
        }
    }
    let mut placed = HashSet::new();
    for (id, b) in arr(&page["blocks"]).iter().enumerate() {
        if let Some(&(i, f)) = figures.get(&id) {
            if !placed.insert(i) {
                continue;
            }
            let mut picture = Draft::new(index, f, "image", &[]);
            picture.figure = Some(i);
            out.push(picture);
            for lines in arr(&f["labels"]) {
                let mut draft = Draft::new(index, f, "label", arr(lines));
                draft.figure = Some(i);
                out.push(draft);
            }
            continue;
        }
        let role = match s(&b["kind"]) {
            "image" if b["synthetic"] == true || b["float"]["wrap"] == "behind" => continue,
            "image" => "image",
            "text" if arr(&b["lines"]).is_empty() => continue,
            "text" if b.get("list").is_some() => "listItem",
            "text" => "paragraph",
            "table" => "table",
            _ => continue,
        };
        out.push(Draft::new(index, b, role, arr(&b["lines"])));
    }
}

fn bind(drafts: &mut [Draft<'_>], start: usize) -> Result<(), String> {
    let mut candidates = Vec::new();
    let mut hosts = Vec::new();
    for (i, d) in drafts.iter().enumerate().skip(start) {
        if matches!(d.role, "table" | "image") {
            hosts.push(i);
        }
        if d.eligible() && d.text.encode_utf16().count() <= 300 && caption(&d.text) {
            candidates.push(i);
        }
    }
    if hosts.len().saturating_mul(candidates.len()) > 8_000_000 {
        return Err("Too many PDF caption candidates".into());
    }
    for i in hosts {
        let Some(d) = drafts.get(i) else { continue };
        let obj = d.rect;
        let order = if d.role == "table" {
            ["above", "below"]
        } else {
            ["below", "above"]
        };
        for position in order {
            let best = candidates
                .iter()
                .filter_map(|&k| {
                    let c = drafts.get(k)?;
                    let cap = c.rect;
                    if c.role == "caption" || cap.x1.min(obj.x1) <= cap.x0.max(obj.x0) {
                        return None;
                    }
                    let gap = if position == "below" {
                        obj.y0 - cap.y1
                    } else {
                        cap.y0 - obj.y1
                    };
                    (-2.0..=(1.5 * c.style.size as f64).max(24.))
                        .contains(&gap)
                        .then_some((k, gap))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((k, _)) = best {
                if let Some(c) = drafts.get_mut(k) {
                    c.role = "caption";
                }
                if let Some(host) = drafts.get_mut(i) {
                    host.cap = Some((k, position));
                }
                break;
            }
        }
    }
    Ok(())
}

// Keep these thresholds synchronized with pdf2docx's stitching pass.
const STITCH_SIZE_TOL: f64 = 1.1;
const STITCH_LEFT_TOL_EMS: f64 = 0.6;
const STITCH_TAIL_FULL_RATIO: f64 = 0.9;
const STITCH_PREV_FILL_MIN: f64 = 0.72;
fn join(prev: &V, cur: &V, tail: &Draft<'_>, head: &Draft<'_>) -> bool {
    if cur["flowsFromPrev"] == true
        || [prev, cur]
            .iter()
            .any(|p| p["scanned"] == true || p["degraded"] == true || p["canvas"] == true)
    {
        return false;
    }
    if !tail.joinable()
        || !head.joinable()
        || head.segments.len() != 1
        || tail.ir["dir"] != head.ir["dir"]
    {
        return false;
    }
    let height = n(&prev["heightPt"]);
    if height <= 0. || Rect::bounds(arr(&prev["blocks"])).height() / height < STITCH_PREV_FILL_MIN {
        return false;
    }
    let Some(seg) = tail.segments.last() else {
        return false;
    };
    let (Some(last), Some(first)) = (seg.lines.last(), head.lines.first()) else {
        return false;
    };
    let size = inline::size(last);
    let ratio = size / inline::size(first);
    if !(1. / STITCH_SIZE_TOL..=STITCH_SIZE_TOL).contains(&ratio) {
        return false;
    }
    let widest = seg
        .lines
        .iter()
        .map(|l| Rect::of(l).width())
        .fold(0., f64::max);
    if Rect::of(last).width() < STITCH_TAIL_FULL_RATIO * widest {
        return false;
    }
    let multi = prev["multi"] == true || cur["multi"] == true;
    let x = |d: &Draft<'_>, b: Rect| b.x0 - if multi { n(&d.ir["columnX"]) } else { 0. };
    (x(tail, seg.rect) - x(head, head.rect)).abs() <= STITCH_LEFT_TOL_EMS * size
        && n(&head.ir["firstLineIndentPt"]) <= STITCH_LEFT_TOL_EMS * size
}

fn stitch(pages: &[V], ranges: &[std::ops::Range<usize>], drafts: &mut [Draft<'_>]) {
    let mut tail = None;
    for (i, range) in ranges.iter().enumerate() {
        let mut visible = range
            .clone()
            .filter(|&k| drafts.get(k).is_some_and(|d| d.role != "caption"));
        let Some(head) = visible.next() else {
            tail = None;
            continue;
        };
        let last = visible.next_back();
        let mut joined = false;
        if let Some(prev) = tail
            && let Some((left, right)) = drafts.split_at_mut_checked(head)
            && let (Some(t), Some(h), Some(a), Some(b)) = (
                left.get_mut(prev),
                right.first_mut(),
                pages.get(i.saturating_sub(1)),
                pages.get(i),
            )
            && join(a, b, t, h)
        {
            t.segments.append(&mut h.segments);
            h.role = "joined";
            joined = true;
        }
        tail = last.or(if joined { tail } else { Some(head) });
    }
}

fn stray(line: &V) -> bool {
    let size = inline::size(line);
    arr(&line["spans"]).windows(2).any(|pair| {
        let [prev, p] = pair else { return false };
        let digits = trim(s(&p["text"]));
        let before = trim(s(&prev["text"]));
        p.get("noteRef").is_none()
            && (1..=3).contains(&digits.len())
            && digits.bytes().all(|c| c.is_ascii_digit())
            && !before.is_empty()
            && !before.ends_with(|c: char| c.is_ascii_digit())
            && n(&p["fontSize"]) <= 0.8 * size
            && Rect::of(p).y0 >= n(&line["baseline"]) + 0.12 * size
    })
}

#[derive(Default)]
struct Emit<'a> {
    map: PageMap<'a>,
    counters: HashMap<usize, usize>,
    failed: BTreeSet<usize>,
    refs: HashMap<String, HashSet<usize>>,
    figures: HashMap<(usize, usize), String>,
}
impl Emit<'_> {
    fn base(&mut self, i: usize, page: &V, role: &str) -> V {
        let number = self.map.number(i);
        let count = self.counters.entry(number).or_default();
        *count += 1;
        json!({
            "id": format!("p{number}.{count}"), "page": number,
            "pageFingerprint": self.map.fingerprint(i), "source": source(page), "kind": role
        })
    }
    fn runs<'a>(&mut self, i: usize, parts: impl IntoIterator<Item = &'a [V]>) -> Vec<V> {
        let number = self.map.number(i);
        inline::lines(
            parts,
            |k| self.map.numbers.get(k).map(|p| n(p) as usize),
            |id| {
                self.refs.entry(id.to_owned()).or_default().insert(number);
            },
        )
    }
    fn text(&mut self, page: &V, d: &Draft<'_>) -> Option<V> {
        let mut out = self.base(
            d.page,
            page,
            if d.role == "label" {
                "paragraph"
            } else {
                d.role
            },
        );
        let mut runs = self.runs(d.page, d.segments.iter().map(|seg| seg.lines));
        if d.role == "paragraph"
            && let Some(label) = d.ir["tocEntry"]["pageNumber"]
                .as_str()
                .filter(|t| !t.is_empty())
        {
            runs.push(json!({"kind":"text","text":format!(" {label}")}));
        }
        if d.segments.iter().flat_map(|seg| seg.lines).any(stray) {
            self.failed.insert(self.map.number(d.page));
        }
        if runs.is_empty() && d.role != "caption" {
            return None;
        }
        let regions = d
            .segments
            .iter()
            .map(|seg| json!({"page":self.map.number(seg.page),"box":seg.rect}))
            .collect::<Vec<_>>();
        put(&mut out, "regions", regions);
        match d.role {
            "heading" => {
                put(&mut out, "level", d.level);
                put(&mut out, "levelSource", d.level_source);
            }
            "listItem" => {
                let list = &d.ir["list"];
                put(&mut out, "ordered", list["kind"] == "ordered");
                put(&mut out, "level", list["level"].clone());
                if !s(&list["marker"]).is_empty() {
                    put(&mut out, "marker", list["marker"].clone());
                }
            }
            "label" => {
                if let Some(id) = d.figure.and_then(|i| self.figures.get(&(d.page, i))) {
                    put(&mut out, "figure", id.clone());
                }
            }
            _ => {}
        }
        put(&mut out, "runs", runs);
        Some(out)
    }

    fn table(&mut self, i: usize, table: &V) -> Result<V, String> {
        let rows = arr(&table["rows"]);
        let mut cells = Vec::<V>::new();
        let mut open = HashMap::<usize, usize>::new();
        let mut columns = arr(&table["colWidthsPt"]).len();
        for (r, row) in rows.iter().enumerate() {
            let mut c = 0;
            for cell in arr(row) {
                let width = n(&cell["gridSpan"]).max(1.) as usize;
                if width > MAX_GRID - c {
                    return Err("PDF table exceeds grid limit".into());
                }
                if cell["vMerge"] == "continue"
                    && let Some(target) = open.get(&c).and_then(|&k| cells.get_mut(k))
                    && target["colSpan"] == width
                {
                    let height = n(&target["rowSpan"]) as usize + 1;
                    put(target, "rowSpan", height);
                    if let Some(region) = target.get_mut("region") {
                        let rect = Rect::of(region).union(Rect::of(cell));
                        put(region, "box", json!(rect));
                    }
                    c += width;
                    continue;
                }
                let mut paras = Vec::new();
                let mut boxes = Vec::new();
                for p in arr(&cell["blocks"]) {
                    let runs = self.runs(i, [arr(&p["lines"])]);
                    if !runs.is_empty() {
                        paras.push(runs);
                        boxes.push(&p["box"]);
                    }
                }
                if cell["vMerge"] == "restart" {
                    open.insert(c, cells.len());
                } else {
                    open.remove(&c);
                }
                cells.push(json!({
                    "row": r, "col": c, "rowSpan": 1, "colSpan": width,
                    "paragraphs": paras, "paragraphBoxes": boxes,
                    "region": {"page": self.map.number(i), "box": cell["box"]}
                }));
                c += width;
            }
            columns = columns.max(c);
        }
        if columns.saturating_mul(rows.len()) > MAX_GRID {
            return Err("PDF table exceeds grid limit".into());
        }
        Ok(json!({"rowCount":rows.len(),"colCount":columns,"cells":cells}))
    }
    fn media(&mut self, page: &V, d: &Draft<'_>, drafts: &[Draft<'_>]) -> Result<V, String> {
        let mut out = self.base(d.page, page, d.role);
        let rect = if d.role == "pageImage" {
            put(&mut out, "reason", classify(page));
            if !s(&page["degradedReason"]).is_empty() {
                put(&mut out, "detail", page["degradedReason"].clone());
            }
            Rect {
                x1: n(&page["widthPt"]),
                y1: n(&page["heightPt"]),
                ..Rect::default()
            }
        } else {
            d.rect
        };
        put(
            &mut out,
            "regions",
            json!([{"page":self.map.number(d.page),"box":rect}]),
        );
        if d.role == "table" {
            put(&mut out, "table", self.table(d.page, d.ir)?);
        } else {
            if let Some(i) = d.figure {
                self.figures.insert((d.page, i), s(&out["id"]).to_owned());
            }
            for key in ["data", "mime", "pixelWidth", "pixelHeight"] {
                put(&mut out, key, d.ir[key].clone());
            }
            put(&mut out, "widthPt", rect.width());
            put(&mut out, "heightPt", rect.height());
        }
        if let Some((k, position)) = d.cap
            && let Some(mut cap) = drafts.get(k).and_then(|c| self.text(page, c))
        {
            put(&mut cap, "position", position);
            put(&mut out, "caption", cap);
        }
        Ok(out)
    }
    fn notes(&mut self, i: usize, page: &V, notes: &mut Vec<V>) {
        let number = self.map.number(i);
        for note in arr(&page["footnotes"]) {
            let id = s(&note["id"]);
            let mut paras = Vec::new();
            for (k, p) in arr(&note["blocks"]).iter().enumerate() {
                let runs = self.runs(i, [arr(&p["lines"])]);
                if runs.is_empty() {
                    continue;
                }
                paras.push(json!({
                    "id": format!("fn{id}.{}", k+1), "page": number,
                    "pageFingerprint": self.map.fingerprint(i), "source": source(page),
                    "regions": [{"page": number, "box": p["box"]}], "kind": "paragraph", "runs": runs
                }));
            }
            let mut out = json!({"id":id,"page":number,"pageFingerprint":self.map.fingerprint(i),"blocks":paras});
            if !s(&note["marker"]).is_empty() {
                put(&mut out, "marker", note["marker"].clone());
            }
            notes.push(out);
        }
    }
}

fn markers(v: &mut V, notes: &HashMap<&str, &V>) {
    if v["kind"] == "footnoteRef"
        && let Some(note) = notes.get(s(&v["id"]))
        && let Some(marker) = note.get("marker")
    {
        put(v, "marker", marker.clone());
        return;
    }
    if let Some(list) = v.as_array_mut() {
        for child in list {
            markers(child, notes);
        }
    } else {
        for key in ["runs", "table", "cells", "paragraphs", "caption"] {
            if let Some(child) = v.get_mut(key) {
                markers(child, notes);
            }
        }
    }
}
pub(super) fn document(input: &V) -> Result<V, String> {
    let numbers = arr(&input["pageNumbers"]);
    let pages = arr(&input["pages"]);
    if pages.len() > 100_000 || arr(&input["fingerprints"]).iter().any(|v| s(v).len() > 128) {
        return Err("PDF document limit".into());
    }
    let map = PageMap {
        numbers,
        fingerprints: arr(&input["fingerprints"]),
        by_source: numbers
            .iter()
            .enumerate()
            .map(|(i, p)| (n(p) as usize, i))
            .collect(),
    };
    let mut drafts = Vec::new();
    let mut toc = Vec::new();
    let mut infos = Vec::new();
    let mut ranges = Vec::new();
    let mut block_budget = 250_000usize;
    for (i, page) in pages.iter().enumerate() {
        block_budget = block_budget
            .checked_sub(arr(&page["blocks"]).len())
            .ok_or("PDF block limit")?;
        for f in arr(&input["figures"][i]) {
            block_budget = block_budget
                .checked_sub(arr(&f["labels"]).len())
                .ok_or("PDF label limit")?;
        }
        for note in arr(&page["footnotes"]) {
            block_budget = block_budget
                .checked_sub(arr(&note["blocks"]).len())
                .ok_or("PDF footnote limit")?;
            if s(&note["id"]).len() > 128 || s(&note["marker"]).len() > 64 {
                return Err("PDF footnote metadata too long".into());
            }
        }

        let mut texts = 0;
        let mut entries = 0;
        for b in arr(&page["blocks"]).iter().filter(|b| b["kind"] == "text") {
            texts += 1;
            if let Some(e) = b.get("tocEntry") {
                entries += 1;
                toc.push(json!({
                    "title": trim(&inline::text(arr(&b["lines"]))), "level": e["level"],
                    "pageLabel": e["pageNumber"], "tocPage": map.number(i), "tocPageIndex": i
                }));
            }
        }
        let printed = entries >= 3 && entries * 2 >= texts;
        let status = match classify(page) {
            "text" if printed => "toc",
            other => other,
        };
        let mut info = json!({
            "page": map.number(i), "fingerprint": map.fingerprint(i), "status": status,
            "widthPt": page["widthPt"], "heightPt": page["heightPt"]
        });
        if page["degraded"] == true && !s(&page["degradedReason"]).is_empty() {
            put(&mut info, "reason", page["degradedReason"].clone());
        }
        let start = drafts.len();
        if !printed {
            page_drafts(input, i, page, &mut drafts);
            bind(&mut drafts, start)?;
        }
        ranges.push(start..drafts.len());
        infos.push((info, printed));
    }
    let bookmarks = arr(&input["bookmarks"]);
    headings::assign(&mut drafts, &map, bookmarks, &mut toc)?;
    stitch(pages, &ranges, &mut drafts);
    let outline = bookmarks
        .iter()
        .map(|b| {
            let mut entry = json!({"title":b["title"],"level":b["level"]});
            if let Some(i) = map.analyzed(b) {
                put(&mut entry, "page", map.number(i));
            }
            entry
        })
        .collect::<Vec<_>>();
    let mut emit = Emit {
        map,
        ..Emit::default()
    };
    let mut blocks = Vec::new();
    let mut notes = Vec::new();
    let mut page_infos = Vec::new();
    for (i, ((page, (info, printed)), range)) in pages.iter().zip(infos).zip(ranges).enumerate() {
        page_infos.push(info);
        if printed {
            continue;
        }
        blocks.push(emit.base(i, page, "pageBreak"));
        for d in drafts.get(range).unwrap_or_default() {
            match d.role {
                "joined" | "caption" => {}
                "pageImage" | "image" | "table" => blocks.push(emit.media(page, d, &drafts)?),
                _ => blocks.extend(emit.text(page, d)),
            }
        }
        emit.notes(i, page, &mut notes);
    }
    let by_id = notes
        .iter()
        .map(|note| (s(&note["id"]), note))
        .collect::<HashMap<_, _>>();
    for (id, on_pages) in &emit.refs {
        if !by_id.contains_key(id.as_str()) {
            emit.failed.extend(on_pages);
        }
    }
    for note in &notes {
        if !emit.refs.contains_key(s(&note["id"])) {
            emit.failed.insert(n(&note["page"]) as usize);
        }
    }
    for b in &mut blocks {
        markers(b, &by_id);
    }
    let warnings = arr(&input["warnings"])
        .iter()
        .map(|v| {
            let w = s(v);
            if let Some((num, tail)) = w.strip_prefix("page ").and_then(|t| t.split_once(':'))
                && num.bytes().all(|c| c.is_ascii_digit())
                && let Ok(page) = num.parse::<usize>()
            {
                return format!(
                    "page {}:{tail}",
                    page.checked_sub(1).map_or(0, |k| emit.map.number(k))
                );
            }
            w.to_owned()
        })
        .collect::<Vec<_>>();
    let mut doc = json!({
        "version": 1, "variant": "original", "info": input["info"],
        "sourcePageCount": input["sourcePageCount"]
    });
    put(&mut doc, "pages", V::Array(page_infos));
    put(&mut doc, "blocks", V::Array(blocks));
    put(&mut doc, "footnotes", V::Array(notes));
    put(&mut doc, "outline", V::Array(outline));
    put(&mut doc, "toc", V::Array(toc));
    put(&mut doc, "footnoteLinkFailedPages", json!(emit.failed));
    put(&mut doc, "warnings", warnings);
    Ok(doc)
}
