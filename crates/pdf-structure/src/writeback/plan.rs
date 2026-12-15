//! Build page requests from the source and translated units, then convert
//! successful placements to PDFium commands. Font lookup and OCR stay in the host.
use super::{
    analyze::{Cell, Job, Owner},
    place::{Block, Space},
    *,
};
use std::collections::{BTreeMap, BTreeSet};

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn plain(runs: &Value) -> String {
    let mut text = String::new();
    for r in array(runs) {
        text.push_str(match string(&r["kind"]) {
            "text" => string(&r["text"]),
            "footnoteRef" => string(&r["marker"]),
            "math" => string(&r["latex"]),
            _ => "\n",
        })
    }
    let mut out = String::new();
    let mut space = false;
    let mut newlines = 0;
    for c in text.chars() {
        if c == '\n' {
            newlines += 1;
            space = false
        } else if jscompat::is_js_space(c) {
            space = true
        } else {
            if !out.is_empty() {
                if newlines > 0 {
                    out.extend(std::iter::repeat_n('\n', newlines))
                } else if space {
                    out.push(' ')
                }
            }
            out.push(c);
            newlines = 0;
            space = false;
        }
    }
    out
}

fn bold(runs: &Value) -> bool {
    let mut any = false;
    for r in array(runs) {
        if r["kind"] == "text" && !jscompat::trim(string(&r["text"])).is_empty() {
            if r["bold"] != true {
                return false;
            }
            any = true;
        }
    }
    any
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Unit {
    key: String,
    block_id: String,
    page: usize,
    original: String,
    translation: Option<String>,
    bold: bool,
    marker: Option<String>,
    role: String,
    figure: Option<Region>,
    pages: Vec<usize>,
}

#[derive(Default, Serialize)]
struct Request {
    page: usize,
    owners: Vec<Owner>,
    jobs: Vec<Job>,
    cells: BTreeMap<String, Vec<Cell>>,
    scan: bool,
    kept: Option<Value>,
    active: bool,
}

fn table_cells(b: &Value, budget: &mut usize) -> Result<Vec<Cell>, String> {
    let mut cells = Vec::new();
    for c in array(&b["table"]["cells"]) {
        let paragraphs = array(&c["paragraphs"]);
        let boxes: Vec<Rect> = if c["paragraphBoxes"].is_array() {
            decode(&c["paragraphBoxes"])?
        } else {
            vec![]
        };
        let region: Option<Rect> = decode(&c["region"]["box"])?;
        let cut = |i: usize| Some((boxes.get(i.checked_sub(1)?)?.y0 + boxes.get(i)?.y1) / 2.);
        for (i, p) in paragraphs.iter().enumerate() {
            let key = format!(
                "{}#{}.{}.{}",
                string(&b["id"]),
                decode::<usize>(&c["row"])?,
                decode::<usize>(&c["col"])?,
                i
            );
            let text = plain(p);
            *budget = budget
                .checked_sub(key.len() + text.len() + 128)
                .ok_or("too many table entries")?;
            let area = region
                .filter(|_| boxes.len() == paragraphs.len())
                .map(|r| Rect {
                    y1: cut(i).unwrap_or(r.y1),
                    y0: cut(i + 1).unwrap_or(r.y0),
                    ..r
                });
            cells.push(Cell { key, area, text });
        }
    }
    Ok(cells)
}

fn index(args: &Value) -> Result<Value, String> {
    let count: usize = decode(&args["count"])?;
    let suffix = format!("@{}", string(&args["lang"]));
    let mut translated = HashMap::new();
    for u in array(&args["translated"]) {
        let key = string(&u["key"]);
        let (head, tail) = key.split_at(key.find('#').unwrap_or(key.len()));
        if let Some(id) = head.strip_suffix(&suffix) {
            translated.insert(format!("{id}{tail}"), &u["runs"]);
        }
    }
    let mut pages: BTreeSet<usize> = decode(&args["selected"])?;
    let mut pictures = HashMap::new();
    let mut blocks = Vec::new();
    for b in array(&args["blocks"]) {
        let id = string(&b["id"]);
        match string(&b["kind"]) {
            "image" => {
                if let Some(r) = array(&b["regions"]).first() {
                    pictures.insert(id, r);
                }
            }
            "table" => blocks.push((b, "cell")),
            "heading" => blocks.push((b, "heading")),
            "paragraph" | "listItem" => blocks.push((b, "text")),
            _ => {}
        }
        if b["caption"].is_object() {
            blocks.push((&b["caption"], "caption"));
        }
    }
    for f in array(&args["footnotes"]) {
        for b in array(&f["blocks"]) {
            blocks.push((b, "footnote"));
        }
    }
    // Keep repeated regions and cell text bounded before materializing jobs.
    let mut budget = 64usize << 20;
    let mut requests = BTreeMap::<usize, Request>::new();
    let mut by_id = HashMap::new();
    let mut regions = HashMap::<&str, BTreeMap<usize, Vec<usize>>>::new();
    for (b, role) in blocks {
        let id = string(&b["id"]);
        if id.len() > 4096 || by_id.insert(id, (b, role)).is_some() {
            return Err("invalid writeback block identifier".into());
        }
        budget = budget
            .checked_sub(array(&b["regions"]).len().saturating_mul(id.len() + 96))
            .ok_or("too many block regions")?;
        for r in array(&b["regions"]) {
            let region: Region = decode(r)?;
            let req = requests.entry(region.page).or_default();
            regions
                .entry(id)
                .or_default()
                .entry(region.page)
                .or_default()
                .push(req.owners.len());
            req.owners.push(Owner {
                id: id.to_owned(),
                rect: region.rect,
            });
        }
        if role == "cell"
            && let Some(map) = regions.get(id)
        {
            for page in map.keys() {
                requests
                    .entry(*page)
                    .or_default()
                    .cells
                    .insert(id.into(), table_cells(b, &mut budget)?);
            }
        }
    }
    let mut units = Vec::new();
    let mut seen_units = HashSet::new();
    for u in array(&args["units"]) {
        let key = string(&u["key"]);
        if !seen_units.insert(key) {
            return Err("duplicate translation key".into());
        }
        let cell = key.contains('#');
        let id = if cell { string(&u["blockId"]) } else { key };
        let (b, role) = by_id.get(id).copied().ok_or("unknown source block")?;
        let figure = if b["kind"] == "paragraph" {
            pictures
                .get(string(&b["figure"]))
                .map(|v| decode(v))
                .transpose()?
        } else {
            None
        };
        let role = if figure.is_some() { "label" } else { role };
        let original = plain(&u["runs"]);
        let runs = translated.get(key);
        let translation = runs
            .map(|r| plain(r))
            .filter(|s| !s.is_empty() && (!cell || s != &original));
        let page = decode(&u["page"])?;
        let expansion = array(&b["regions"])
            .len()
            .max(1)
            .saturating_mul(key.len() + original.len() + 128);
        budget = budget
            .checked_sub(expansion)
            .ok_or("too many translation regions")?;
        let mut on_pages = Vec::new();
        let mut add = |p: usize, indices: Vec<usize>| {
            let req = requests.entry(p).or_default();
            if translation.is_some() {
                pages.insert(p);
                req.active = true;
            }
            on_pages.push(p);
            req.jobs.push(Job {
                key: key.to_owned(),
                original: original.clone(),
                role: role.into(),
                owners: indices,
                translated: translation.is_some(),
            });
        };
        if let Some(locations) = regions.get(id) {
            for (&p, indices) in locations {
                add(p, indices.clone())
            }
            // Preserve source region order when the tree uses a custom page order.
            let mut seen = HashSet::new();
            on_pages = array(&b["regions"])
                .iter()
                .filter_map(|r| r["page"].as_u64().map(|p| p as usize))
                .filter(|p| seen.insert(*p))
                .collect();
        } else {
            add(page, vec![])
        }
        units.push(Unit {
            key: key.into(),
            block_id: decode(&u["blockId"])?,
            page,
            original,
            translation,
            bold: runs.is_some_and(|r| bold(r)),
            marker: if b["kind"] == "listItem" {
                decode(&b["marker"])?
            } else {
                None
            },
            role: role.into(),
            figure,
            pages: on_pages,
        });
    }
    let info: HashMap<usize, _> = array(&args["pages"])
        .iter()
        .filter_map(|p| Some((p["page"].as_u64()? as usize, p)))
        .collect();
    let mut reads = Vec::new();
    for page in pages.into_iter().filter(|&p| p > 0 && p <= count) {
        let mut req = requests.remove(&page).unwrap_or_default();
        req.page = page;
        if let Some(p) = info.get(&page) {
            req.scan = matches!(string(&p["status"]), "ocr" | "ai");
            req.kept = match string(&p["status"]) {
                "toc" => Some(json!({"reason":"toc-page"})),
                "scanned" => Some(json!({"reason":"scanned-no-text"})),
                "degraded" => Some(match string(&p["reason"]) {
                    "vertical-text" => json!({"reason":"vertical-text"}),
                    "" => json!({"reason":"not-editable"}),
                    detail => json!({"reason":"not-editable","detail":detail}),
                }),
                _ => None,
            };
        }
        reads.push(req)
    }
    Ok(json!({"units":units,"requests":reads}))
}

#[derive(Deserialize)]
struct Reading {
    page: usize,
    kept: Option<Value>,
    parts: Vec<(String, Vec<Outcome>)>,
}
#[derive(Deserialize, Serialize)]
struct Writable {
    unit: Unit,
    text: String,
    parts: Vec<Part>,
}

fn report(u: &Unit, reason: Option<&str>) -> Value {
    let mut entry = json!({"unitKey":u.key,"blockId":u.block_id,"page":u.page});
    if let Some(reason) = reason
        && let Some(map) = entry.as_object_mut()
    {
        map.insert("reason".into(), json!(reason));
    }
    entry
}
fn unsupported(c: char) -> bool {
    matches!(c as u32,0x0590..=0x0dff|0x0f00..=0x109f|0x1780..=0x17ff|0xfb1d..=0xfdff|0xfe70..=0xfeff)
}

fn prepare(args: &Value) -> Result<Value, String> {
    let readings: Vec<Reading> = decode(&args["readings"])?;
    let units: Vec<Unit> = decode(&args["units"])?;
    let mut kept = BTreeMap::new();
    let mut parts_by_page = HashMap::new();
    for r in readings {
        if let Some(mut value) = r.kept
            && let Some(map) = value.as_object_mut()
        {
            map.insert("page".into(), json!(r.page));
            kept.insert(r.page, value);
        }
        parts_by_page.insert(r.page, r.parts.into_iter().collect::<HashMap<_, _>>());
    }
    let mut skipped = Vec::new();
    let mut writable = Vec::new();
    let total = units.len();
    for u in units {
        let Some(translation) = &u.translation else {
            skipped.push(report(&u, Some("not-translated")));
            continue;
        };
        if u.pages.iter().any(|p| kept.contains_key(p)) {
            skipped.push(report(&u, Some("page-kept")));
            continue;
        }
        if translation.chars().any(unsupported) {
            skipped.push(report(&u, Some("script-unsupported")));
            continue;
        }
        let mut parts = Vec::new();
        let mut failure = None;
        for outcome in u
            .pages
            .iter()
            .filter_map(|p| parts_by_page.get_mut(p)?.remove(&u.key))
            .flatten()
        {
            match outcome {
                Outcome::Skip(reason) => {
                    failure = Some(reason);
                    break;
                }
                Outcome::Write(part) => parts.push(*part),
            }
        }
        let source = norm(
            &parts
                .iter()
                .map(|p| p.source_text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        if failure.is_some()
            || parts.is_empty()
            || (u.role != "cell"
                && parts.iter().any(|p| !p.scan)
                && similarity(&source, &norm(&u.original)) < 0.5)
        {
            skipped.push(report(
                &u,
                Some(failure.as_deref().unwrap_or("text-not-found")),
            ));
            continue;
        }
        let text = if let Some(marker) = &u.marker
            && !marker.is_empty()
            && source.starts_with(&norm(marker))
        {
            format!("{marker} {translation}")
        } else {
            translation.clone()
        };
        writable.push(Writable {
            unit: u,
            text,
            parts,
        });
    }
    Ok(
        json!({"total":total,"originalPages":kept.into_values().collect::<Vec<_>>(),"untranslated":skipped,"writable":writable}),
    )
}

fn block(w: &Writable, face: usize, widths: &HashMap<usize, f64>) -> Result<Block, String> {
    let first = w.parts.first().ok_or("missing part")?;
    let u = &w.unit;
    let size = median(w.parts.iter().flat_map(|p| p.sizes.iter().copied()));
    let size = if size == 0. { 10. } else { size };
    let gaps: Vec<_> = w
        .parts
        .iter()
        .flat_map(|p| {
            p.lines
                .iter()
                .zip(p.lines.iter().skip(1))
                .map(|(a, b)| a - b)
        })
        .collect();
    let line_height = if gaps.is_empty() || size <= 0. {
        1.2
    } else {
        (median(gaps.into_iter()) / size).clamp(1., 2.5)
    };
    let single = w.parts.len() == 1;
    let width = widths.get(&first.page).copied().unwrap_or(612.);
    let centered = u.figure.is_some()
        || ((matches!(u.role.as_str(), "heading" | "caption")
            || (single && first.lines.len() <= 1))
            && (first.rect.center()[0] - width / 2.).abs() < width * 0.02
            && first.rect.x1 - first.rect.x0 < width * 0.8);
    let group = if u.role == "cell" {
        format!("cell:{}", u.block_id)
    } else if let Some(f) = &u.figure {
        format!("label:{}:{},{}", f.page, f.rect.x0, f.rect.y1)
    } else {
        format!("{}:{}", u.role, jscompat::math_round(size * 2.) / 2.)
    };
    Ok(Block {
        text: w.text.clone(),
        boxes: w.parts.iter().map(|p| p.rect).collect(),
        pages: w.parts.iter().map(|p| p.page).collect(),
        size,
        line_height,
        align: if centered { "center" } else { "left" }.into(),
        font: face,
        group,
        expandable: single && !first.scan && u.role != "cell",
        container: u
            .figure
            .as_ref()
            .filter(|f| f.page == first.page)
            .map(|f| f.rect),
        alternatives: first
            .area
            .filter(|_| single)
            .map(|r| vec![vec![r]])
            .unwrap_or_default(),
    })
}
#[derive(Serialize, Default)]
struct Ops {
    remove: Vec<usize>,
    paints: Vec<Value>,
    lines: Vec<Value>,
    #[serde(skip)]
    removed: HashSet<usize>,
}
fn finish(args: &Value) -> Result<Value, String> {
    let ready = &args["ready"];
    let writable: Vec<Writable> = decode(&ready["writable"])?;
    let mut skipped: Vec<Value> = decode(&ready["untranslated"])?;
    let fonts: Vec<Option<layout::Font>> = decode(&args["fonts"])?;
    let indices: Vec<Option<usize>> = decode(&args["faces"])?;
    if writable.len() != indices.len() || fonts.len() > 512 {
        return Err("invalid writeback faces".into());
    }
    let widths: HashMap<_, _> = decode::<Vec<(usize, f64)>>(&args["widths"])?
        .into_iter()
        .collect();
    let spaces: Vec<(usize, Space)> = decode(&args["spaces"])?;
    let mut plans = Vec::new();
    let mut units = Vec::new();
    for (w, index) in writable.into_iter().zip(indices) {
        if let Some(face) = index
            && fonts.get(face).is_some_and(Option::is_some)
        {
            plans.push(block(&w, face, &widths)?);
            units.push(w);
        } else {
            skipped.push(report(&w.unit, Some("font-missing")))
        }
    }
    let fits = place::place(&plans, &spaces, decode(&args["floor"])?, &fonts)?;
    let mut translated = 0;
    let mut overflowed = Vec::new();
    let mut ops = BTreeMap::<usize, Ops>::new();
    for ((w, b), fit) in units.into_iter().zip(plans).zip(fits) {
        let Some(at) = fit else {
            overflowed.push(report(&w.unit, None));
            continue;
        };
        for p in &w.parts {
            let page = ops.entry(p.page).or_default();
            for &idx in &p.remove {
                if page.removed.insert(idx) {
                    page.remove.push(idx)
                }
            }
            page.paints.extend(p.paints.iter().cloned());
        }
        for line in at.layout.lines {
            if line.text.is_empty() {
                continue;
            }
            let p = w.parts.get(line.part).ok_or("unknown translated line")?;
            ops.entry(p.page).or_default().lines.push(
                json!({"text":line.text,"x":line.x,"y":line.y,"size":at.layout.size,
                "color":p.color,"bold":w.unit.bold,"face":b.font}),
            );
        }
        translated += 1;
    }
    skipped.sort_by_key(|r| r["page"].as_u64());
    Ok(
        json!({"ops":ops.into_iter().collect::<Vec<_>>(),"report":{"lang":args["lang"],"total":ready["total"],"translated":translated,
        "overflowed":overflowed,"originalPages":ready["originalPages"],"untranslated":skipped}}),
    )
}
pub(super) fn dispatch(op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "index" => index(args),
        "prepare" => prepare(args),
        "finish" => finish(args),
        _ => Err("unknown writeback operation".into()),
    }
}
