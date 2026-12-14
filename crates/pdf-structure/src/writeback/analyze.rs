//! Per-page ownership and OCR matching. Every source object belongs to the
//! smallest enclosing region, including regions with no translation.
use super::*;

const HYPHEN_MARKER: u32 = 2;
const MAX_UPRIGHT_ANGLE: f64 = 0.15;
#[derive(Deserialize)]
struct Glyph(u32, f64, f64, f64, f64);
impl Glyph {
    fn ink(&self) -> bool {
        self.0 > 0x20 || self.0 == HYPHEN_MARKER
    }
}
#[derive(Deserialize)]
struct RawObject {
    index: usize,
    bounds: Rect,
    glyphs: Vec<Glyph>,
    color: Color,
    invisible: bool,
}
impl RawObject {
    fn summarize(self) -> Option<Object> {
        let chars: Vec<_> = self.glyphs.iter().filter(|g| g.ink()).collect();
        let first = chars.first()?;
        let last = chars.last()?;
        let dx = (last.1 - first.1).abs();
        let dy = (last.2 - first.2).abs();
        let size = median(chars.iter().map(|g| g.3));
        let size = if size == 0. { 1. } else { size };
        let turned = chars
            .iter()
            .filter(|g| {
                let turn = std::f64::consts::TAU;
                (g.4 - turn * jscompat::math_round(g.4 / turn)).abs() > MAX_UPRIGHT_ANGLE
            })
            .count();
        let text = self
            .glyphs
            .iter()
            .map(|g| {
                if g.0 == HYPHEN_MARKER {
                    '-'
                } else {
                    char::from_u32(g.0).unwrap_or(char::REPLACEMENT_CHARACTER)
                }
            })
            .collect();
        Some(Object {
            index: self.index,
            bounds: self.bounds,
            text,
            size,
            baselines: chars.iter().map(|g| g.2).collect(),
            color: self.color,
            invisible: self.invisible,
            vertical: turned * 2 > chars.len() || (dy > dx && dy > size * 0.5),
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Object {
    index: usize,
    bounds: Rect,
    text: String,
    size: f64,
    baselines: Vec<f64>,
    color: Color,
    invisible: bool,
    vertical: bool,
}
#[derive(Deserialize)]
struct FormChar {
    at: [f64; 2],
    size: f64,
}
#[derive(Deserialize, Serialize)]
pub(super) struct Owner {
    pub id: String,
    #[serde(rename = "box")]
    pub rect: Rect,
}
#[derive(Deserialize, Serialize)]
pub(super) struct Cell {
    pub key: String,
    pub text: String,
    pub area: Option<Rect>,
}
#[derive(Serialize)]
struct Placement<'a> {
    objects: Vec<&'a Object>,
    #[serde(rename = "box")]
    rect: Rect,
    #[serde(skip_serializing_if = "Option::is_none")]
    area: Option<Rect>,
}

fn adopt(o: &Object, owners: &[Owner]) -> Option<usize> {
    let t = norm(&o.text);
    if t.is_empty()
        || !t
            .chars()
            .all(|c| matches!(c, '-' | '\u{ad}' | '\u{2010}'..='\u{2013}'))
    {
        return None;
    }
    let [_, y] = o.bounds.center();
    owners
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let gap = o.bounds.x0 - w.rect.x1;
            (y >= w.rect.y0 - 1. && y <= w.rect.y1 + 1. && gap >= -1. && gap <= o.size)
                .then_some((i, gap))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn reading_order(objects: &mut [&Object]) {
    jscompat::sort_by_number(objects, |a, b| {
        let dy = b.baselines.first().copied().unwrap_or_default()
            - a.baselines.first().copied().unwrap_or_default();
        if dy.abs() > a.size.min(b.size) * 0.3 {
            dy
        } else {
            a.bounds.x0 - b.bounds.x0
        }
    })
}

type Cells<'a> = HashMap<String, Option<Placement<'a>>>;
const CELL_REACH: f64 = 1.5;

fn by_area<'a>(objects: &[&'a Object], cells: &[Cell]) -> Cells<'a> {
    let mut got: HashMap<usize, Vec<&Object>> = HashMap::new();
    let mut shared = Vec::new();
    for &o in objects {
        if norm(&o.text).is_empty() {
            continue;
        }
        let mut best = None;
        let mut max = -1.;
        let mut reached = Vec::new();
        for (i, c) in cells.iter().enumerate() {
            let Some(area) = c.area else { continue };
            if o.bounds.clip(area.expand(-CELL_REACH)).area() > 0. {
                reached.push(i)
            }
            let overlap = o.bounds.clip(area).area();
            if overlap > max {
                best = Some(i);
                max = overlap
            }
        }
        if let Some(i) = best
            && reached.iter().all(|&k| k == i)
        {
            got.entry(i).or_default().push(o)
        } else {
            shared.push(o.bounds)
        }
    }
    let mut out = HashMap::new();
    for (i, c) in cells.iter().enumerate() {
        let Some(r) = c.area else { continue };
        if shared.iter().any(|b| b.intersects(r, 0.)) {
            out.insert(c.key.clone(), None);
            continue;
        }
        let Some(objects) = got.remove(&i) else {
            continue;
        };
        let area = Rect {
            x0: r.x0 + 2.,
            x1: (r.x0 + 2.).max(r.x1 - 2.),
            y0: r.y0 + 1.,
            y1: (r.y0 + 1.).max(r.y1 - 1.),
        };
        let top = objects.iter().map(|o| o.bounds.y1).fold(area.y0, f64::max);
        out.insert(
            c.key.clone(),
            Some(Placement {
                objects,
                rect: Rect {
                    y1: area.y1.min(top),
                    ..area
                },
                area: Some(area),
            }),
        );
    }
    out
}

fn by_text<'a>(objects: &[&'a Object], cells: &[Cell], table: Rect) -> Cells<'a> {
    let mut ordered = objects.to_vec();
    reading_order(&mut ordered);
    let mut want: Vec<_> = cells
        .iter()
        .map(|c| {
            let t = norm(&c.text);
            let len = t.encode_utf16().count();
            (t, len, 0, Vec::new())
        })
        .collect();
    let mut loose = Vec::new();
    for o in ordered {
        let text = norm(&o.text);
        if text.is_empty() {
            continue;
        }
        let n = text.encode_utf16().count();
        if let Some((_, _, used, got)) = want
            .iter_mut()
            .find(|(t, len, used, _)| used + n <= len + 1 && t.contains(&text))
        {
            *used += n;
            got.push(o);
        } else {
            loose.push(o.bounds)
        }
    }
    let mut found = Vec::new();
    for (c, (_, n, used, got)) in cells.iter().zip(want) {
        let bounds = got.iter().map(|o| o.bounds);
        if n > 0
            && used * 5 >= n * 4
            && let Some(rect) = bounds.clone().reduce(Rect::union)
        {
            found.push((&c.key, rect, got))
        } else {
            loose.extend(bounds)
        }
    }
    let mut out = HashMap::new();
    for (key, r, objects) in &found {
        let mut right = table.x1;
        let mut bottom = table.y0;
        for ob in found
            .iter()
            .filter(|(k, _, _)| k != key)
            .map(|(_, r, _)| r)
            .chain(&loose)
        {
            if ob.y0 < r.y1 && ob.y1 > r.y0 && ob.x0 >= r.x1 - 0.5 {
                right = right.min(ob.x0 - 2.)
            }
            if ob.x0 < r.x1 && ob.x1 > r.x0 && ob.y1 <= r.y0 + 0.5 {
                bottom = bottom.max(ob.y1 + 2.)
            }
        }
        out.insert(
            (*key).clone(),
            Some(Placement {
                objects: objects.clone(),
                rect: Rect {
                    x1: r.x1.max(right),
                    y0: r.y0.min(bottom),
                    ..*r
                },
                area: None,
            }),
        );
    }
    out
}

fn distinct(lines: impl Iterator<Item = f64>, sizes: &[f64]) -> Vec<f64> {
    let size = median(sizes.iter().copied());
    let mut ys: Vec<_> = lines.collect();
    ys.sort_unstable_by(|a, b| b.total_cmp(a));
    ys.dedup_by(|y, prev| *prev - *y <= size * 0.3);
    ys
}
fn padded(rect: Rect, min: f64, amount: f64) -> Rect {
    rect.expand(min.max((rect.y1 - rect.y0) * amount))
}

fn text_part(page: usize, rect: Rect, objs: &[&Object], area: Option<Rect>) -> Part {
    let mut ordered = objs.to_vec();
    reading_order(&mut ordered);
    let sizes: Vec<_> = objs.iter().map(|o| o.size).collect();
    let color = objs.iter().find(|o| !o.invisible).map(|o| o.color);
    let sample = color.is_none().then(|| Sample {
        ink: objs
            .iter()
            .map(|o| o.bounds)
            .reduce(Rect::union)
            .unwrap_or(rect),
        backgrounds: objs.iter().map(|o| padded(o.bounds, 1., 0.15)).collect(),
        required: false,
    });
    Part {
        page,
        rect,
        remove: objs.iter().map(|o| o.index).collect(),
        source_text: ordered
            .iter()
            .map(|o| o.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        paints: vec![],
        lines: distinct(
            objs.iter().flat_map(|o| o.baselines.iter().copied()),
            &sizes,
        ),
        sizes,
        area,
        color: color.unwrap_or_default(),
        scan: false,
        sample,
    }
}

fn mostly_inside(r: Rect, b: Rect) -> bool {
    let overlap = r.clip(b);
    let share = |n: f64, d: f64| if d <= 0. { 1. } else { n.max(0.) / d };
    share(overlap.x1 - overlap.x0, r.x1 - r.x0) >= 0.7
        && share(overlap.y1 - overlap.y0, r.y1 - r.y0) >= 0.5
}

fn paragraph(
    page: usize,
    region: Rect,
    owned: &[&Object],
    label: bool,
    forms: &[FormChar],
    adopted: &HashSet<usize>,
) -> Result<Part, &'static str> {
    let upright: Vec<_> = owned.iter().copied().filter(|o| !o.vertical).collect();
    if !owned.is_empty() && upright.is_empty() {
        return Err("vertical-text");
    }
    let rect = upright
        .iter()
        .map(|o| o.bounds)
        .reduce(Rect::union)
        .map_or(region, |r| region.clip(r.expand(1.)));
    let in_form: Vec<_> = forms
        .iter()
        .filter(|c| rect.expand(1.).contains(c.at))
        .collect();
    if upright.is_empty() {
        if !label || in_form.is_empty() {
            return Err("text-not-found");
        }
        let sizes: Vec<_> = in_form.iter().map(|c| c.size).collect();
        return Ok(Part {
            page,
            rect,
            remove: vec![],
            source_text: String::new(),
            paints: vec![],
            lines: distinct(in_form.iter().map(|c| c.at[1]), &sizes),
            sizes,
            area: None,
            color: [0; 3],
            scan: true,
            sample: Some(Sample {
                ink: rect,
                backgrounds: vec![padded(rect, 0.5, 0.1)],
                required: true,
            }),
        });
    }
    if !in_form.is_empty() {
        return Err("text-in-form");
    }
    if upright
        .iter()
        .any(|o| !adopted.contains(&o.index) && !mostly_inside(o.bounds, rect.expand(2.)))
    {
        return Err("shared-text-object");
    }
    Ok(text_part(page, rect, &upright, None))
}

#[derive(Deserialize, Serialize)]
pub(super) struct Job {
    pub key: String,
    pub original: String,
    pub role: String,
    pub owners: Vec<usize>,
    pub translated: bool,
}

fn read(args: &Value) -> Result<Value, String> {
    let page = decode(&args["page"])?;
    let raw: Vec<RawObject> = decode(&args["objects"])?;
    let mut objects: Vec<_> = raw.into_iter().filter_map(RawObject::summarize).collect();
    objects.sort_by_key(|o| o.index);
    let forms: Vec<_> = decode::<Vec<Glyph>>(&args["formChars"])?
        .into_iter()
        .filter(Glyph::ink)
        .map(|Glyph(_, x, y, size, _)| FormChar { at: [x, y], size })
        .collect();
    let owners: Vec<Owner> = decode(&args["owners"])?;
    let jobs: Vec<Job> = decode(&args["jobs"])?;
    let cells: HashMap<String, Vec<Cell>> = decode(&args["cells"])?;
    let mut owned: HashMap<usize, Vec<&Object>> = HashMap::new();
    let mut loose = Vec::new();
    if owners.len().saturating_mul(objects.len() + forms.len()) > 32_000_000 {
        return Err("page too complex".into());
    }
    for o in &objects {
        let center = o.bounds.center();
        let best = owners
            .iter()
            .enumerate()
            .filter(|(_, w)| w.rect.expand(1.5).contains(center))
            .min_by(|(_, a), (_, b)| a.rect.area().total_cmp(&b.rect.area()));
        if let Some((i, _)) = best {
            owned.entry(i).or_default().push(o)
        } else {
            loose.push(o)
        }
    }
    let mut adopted = HashSet::new();
    for o in loose {
        if let Some(i) = adopt(o, &owners) {
            owned.entry(i).or_default().push(o);
            adopted.insert(o.index);
        }
    }
    let mut tables = HashMap::new();
    let mut parts = Vec::new();
    for job in jobs.iter().filter(|j| j.translated) {
        let mut results = Vec::new();
        if job.owners.is_empty() {
            results.push(Outcome::Skip("no-position".into()))
        }
        for &i in &job.owners {
            let owner = owners.get(i).ok_or("unknown owner")?;
            let objs = owned.get(&i).map_or(&[][..], Vec::as_slice);
            let result = if job.role == "cell" {
                let list = cells.get(&owner.id).ok_or("unknown table")?;
                if list.len().saturating_mul(list.len() + objs.len()) > 32_000_000 {
                    return Err("table too complex".into());
                }
                let placed = tables.entry(i).or_insert_with(|| {
                    if list.iter().all(|c| c.area.is_some()) {
                        by_area(objs, list)
                    } else {
                        by_text(objs, list, owner.rect)
                    }
                });
                match placed.get(&job.key) {
                    Some(None) => Err("shared-text-object"),
                    None => Err("text-not-found"),
                    Some(Some(c)) if c.objects.iter().any(|o| o.vertical) => Err("vertical-text"),
                    Some(Some(c)) => Ok(text_part(page, c.rect, &c.objects, c.area)),
                }
            } else {
                paragraph(
                    page,
                    owner.rect,
                    objs,
                    job.role == "label",
                    &forms,
                    &adopted,
                )
            };
            results.push(match result {
                Ok(part) => Outcome::Write(Box::new(part)),
                Err(reason) => Outcome::Skip(reason.into()),
            })
        }
        parts.push((&job.key, results));
    }
    let text: Vec<_> = objects.iter().map(|o| o.bounds).collect();
    let content = text
        .iter()
        .copied()
        .reduce(Rect::union)
        .unwrap_or(decode(&args["extent"])?);
    Ok(json!({"parts":parts,"space":{"text":text,"content":content,"shapes":args["shapes"]}}))
}

#[derive(Deserialize)]
struct Line {
    text: String,
    confidence: f64,
    #[serde(rename = "box")]
    rect: Rect,
}
fn match_lines(
    lines: &[String],
    cursor: usize,
    text: &str,
    budget: &mut usize,
) -> Result<Option<std::ops::Range<usize>>, String> {
    let t = norm(text);
    if t.is_empty() {
        return Ok(None);
    }
    let max = t.encode_utf16().count() as f64 * 1.6;
    let mut best = (0., 0..0);
    for start in cursor..lines.len().min(cursor + 4) {
        let mut acc = String::new();
        for (i, line) in lines.iter().enumerate().skip(start) {
            // Each candidate compares its entire prefix. Bound the total work
            // even if a malformed recognition splits every character.
            *budget = budget
                .checked_sub(acc.len() + line.len() + t.len())
                .ok_or("OCR comparison limit exceeded")?;
            acc.push_str(line);
            let score = similarity(&acc, &t);
            if score > best.0 {
                best = (score, start..i + 1)
            }
            if acc.encode_utf16().count() as f64 > max {
                break;
            }
        }
    }
    Ok((best.0 >= 0.45).then_some(best.1))
}

fn scanned(page: usize, rect: Rect, boxes: Vec<Rect>, original: &str) -> Outcome {
    let cjk = original.chars().any(
        |c| matches!(c as u32,0x3040..=0x30ff|0x3400..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff),
    );
    let share = if cjk { 0.9 } else { 0.72 };
    let mut lines: Vec<_> = boxes.iter().map(|b| b.center()[1]).collect();
    lines.sort_unstable_by(|a, b| b.total_cmp(a));
    let rects = if boxes.is_empty() { vec![rect] } else { boxes };
    Outcome::Write(Box::new(Part {
        page,
        rect,
        remove: vec![],
        source_text: String::new(),
        paints: vec![],
        sizes: rects.iter().map(|r| (r.y1 - r.y0) * share).collect(),
        lines,
        area: None,
        color: [0; 3],
        scan: true,
        sample: Some(Sample {
            ink: rects.iter().copied().reduce(Rect::union).unwrap_or(rect),
            backgrounds: rects.iter().map(|r| padded(*r, 1., 0.12)).collect(),
            required: true,
        }),
    }))
}

fn scan(args: &Value) -> Result<Value, String> {
    let page = decode(&args["page"])?;
    let extent: Rect = decode(&args["extent"])?;
    let owners: Vec<Owner> = decode(&args["owners"])?;
    let jobs: Vec<Job> = decode(&args["jobs"])?;
    let lines: Vec<Line> = decode(&args["lines"])?;
    let (texts, rects): (Vec<_>, Vec<_>) = lines
        .into_iter()
        .filter(|l| l.confidence >= 0.3 && !jscompat::trim(&l.text).is_empty())
        .map(|l| {
            let b = l.rect;
            (
                norm(&l.text),
                Rect {
                    x0: b.x0 * extent.x1,
                    x1: b.x1 * extent.x1,
                    y0: b.y0 * extent.y1,
                    y1: b.y1 * extent.y1,
                },
            )
        })
        .unzip();
    if texts.is_empty() {
        return Ok(json!({"parts":[],"kept":{"reason":"ocr-unavailable"}}));
    }
    if texts.len().saturating_mul(jobs.len()) > 8_000_000 {
        return Err("OCR page too complex".into());
    }
    let mut parts = Vec::new();
    let mut cursor = 0;
    let mut budget = 128usize << 20;
    let mut regions = 100_000usize;
    for j in &jobs {
        let mut results = Vec::new();
        if j.owners.is_empty() {
            if let Some(range) = match_lines(&texts, cursor, &j.original, &mut budget)? {
                cursor = range.end;
                let boxes = rects.get(range).ok_or("invalid OCR range")?;
                if let Some(rect) = boxes.iter().copied().reduce(Rect::union) {
                    results.push(scanned(page, rect, boxes.to_vec(), &j.original))
                }
            } else {
                results.push(Outcome::Skip("no-position".into()))
            }
        } else if j.translated {
            for &owner in &j.owners {
                let rect = owners.get(owner).ok_or("unknown OCR region")?.rect;
                let boxes: Vec<_> = rects
                    .iter()
                    .copied()
                    .filter(|r| rect.expand(2.).contains(r.center()))
                    .collect();
                regions = regions
                    .checked_sub(boxes.len().max(1))
                    .ok_or("OCR paint limit exceeded")?;
                results.push(scanned(page, rect, boxes, &j.original));
            }
        }
        if j.translated {
            parts.push((&j.key, results))
        }
    }
    Ok(json!({"parts":parts,"space":{"text":[],"shapes":[],"content":Rect::default()}}))
}
pub(super) fn dispatch(op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "adopt" => {
            let objs: Vec<Object> = decode(&args["objects"])?;
            let owners: Vec<Owner> = decode(&args["owners"])?;
            if objs.len().saturating_mul(owners.len()) > 32_000_000 {
                return Err("too many owners".into());
            }
            encode(objs.iter().map(|o| adopt(o, &owners)).collect::<Vec<_>>())
        }
        "cells" => {
            let objs: Vec<Object> = decode(&args["objects"])?;
            let cells: Vec<Cell> = decode(&args["cells"])?;
            if objs.len().saturating_mul(cells.len()) > 32_000_000 {
                return Err("too many cells".into());
            }
            let placements = by_area(&objs.iter().collect::<Vec<_>>(), &cells);
            let mut out = Vec::new();
            for c in cells {
                if let Some(p) = placements.get(&c.key) {
                    out.push((
                        c.key,
                        match p {
                            None => json!("shared"),
                            Some(p) => encode(p)?,
                        },
                    ))
                }
            }
            encode(out)
        }
        "read" => read(args),
        _ => scan(args),
    }
}
