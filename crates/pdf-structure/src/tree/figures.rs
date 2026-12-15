//! Drawing and label detection in display space. PDFium objects and raster
//! buffers never cross this boundary. Each plan names its absorbed IR blocks.
use super::*;

const CLUSTER_GAP: f64 = 6.;
const ROW_GAP: f64 = 30.;
const LABEL_REACH: f64 = 10.;
const MAX_LABEL_CHARS: usize = 60;
const PICTURE_PAD: f64 = 2.;
const LABEL_STACK_GAP: f64 = 0.6;
const MIN_FIGURE_SHARE: f64 = 0.02;
const MAX_FIGURE_SHARE: f64 = 0.85;
const TABLE_SHARE: f64 = 0.3;
const MAX_COMPARISONS: usize = 40_000_000;

impl Rect {
    fn pad(self, p: f64) -> Self {
        Self {
            x0: self.x0 - p,
            x1: self.x1 + p,
            y0: self.y0 - p,
            y1: self.y1 + p,
        }
    }
    fn area(self) -> f64 {
        self.width().max(0.) * self.height().max(0.)
    }
    fn overlap(self, b: Self) -> Self {
        Self {
            x0: self.x0.max(b.x0),
            x1: self.x1.min(b.x1),
            y0: self.y0.max(b.y0),
            y1: self.y1.min(b.y1),
        }
    }
    fn holds(self, b: Self) -> bool {
        self.x0 <= b.x0 && self.x1 >= b.x1 && self.y0 <= b.y0 && self.y1 >= b.y1
    }
    fn centered(self, b: Self) -> bool {
        (self.x0..=self.x1).contains(&((b.x0 + b.x1) * 0.5))
            && (self.y0..=self.y1).contains(&((b.y0 + b.y1) * 0.5))
    }
    fn intersects(self, b: Self) -> bool {
        self.x0 < b.x1 && self.x1 > b.x0 && self.y0 < b.y1 && self.y1 > b.y0
    }
    fn aligned(self, b: Self) -> bool {
        let common = self.overlap(b);
        (common.height() >= -ROW_GAP && common.width() >= 0.5 * self.width().min(b.width()))
            || (common.width() >= -ROW_GAP
                && common.height() >= 0.5 * self.height().min(b.height()))
    }
}

#[derive(Clone, Copy)]
struct Group {
    rect: Rect,
    embedded: bool,
    curves: usize,
    bars: usize,
    count: usize,
}
impl Group {
    fn add(&mut self, other: Self) {
        self.rect = self.rect.union(other.rect);
        self.embedded |= other.embedded;
        self.curves += other.curves;
        self.bars += other.bars;
        self.count += other.count;
    }
    fn drawing(self) -> bool {
        self.embedded
            || self.curves >= 2
            || (self.curves >= 1 && self.count >= 4)
            || (self.bars >= 4 && self.count >= 8)
    }
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parents.get(i) {
        if p == i {
            break;
        }
        let next = parents.get(p).copied().unwrap_or(p);
        if let Some(slot) = parents.get_mut(i) {
            *slot = next;
        }
        i = next;
    }
    i
}
fn charge(budget: &mut usize, count: usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(count)
        .ok_or("PDF shape comparison limit")?;
    Ok(())
}

// Sweep along x for connected components, then restore first-seen order.
fn cluster(shapes: &[Group], budget: &mut usize) -> Result<Vec<Group>, String> {
    let mut parents = (0..shapes.len()).collect::<Vec<_>>();
    let mut order = shapes.iter().enumerate().collect::<Vec<_>>();
    order.sort_by(|a, b| a.1.rect.x0.total_cmp(&b.1.rect.x0));
    let mut active = Vec::<(usize, Rect)>::new();
    for (i, g) in order {
        let padded = g.rect.pad(CLUSTER_GAP);
        charge(budget, active.len())?;
        active.retain(|(_, r)| r.x1 > padded.x0);
        for &(j, r) in &active {
            if !padded.intersects(r) {
                continue;
            }
            let (a, b) = (root(&mut parents, i), root(&mut parents, j));
            if let Some(slot) = parents.get_mut(a) {
                *slot = b;
            }
        }
        active.push((i, g.rect));
    }
    let mut out = Vec::<Group>::new();
    let mut groups = HashMap::<usize, usize>::new();
    for (i, g) in shapes.iter().enumerate() {
        let key = root(&mut parents, i);
        if let Some(previous) = groups.get(&key).and_then(|&k| out.get_mut(k)) {
            previous.add(*g);
        } else {
            groups.insert(key, out.len());
            out.push(*g);
        }
    }
    Ok(out)
}

fn combine(
    groups: &mut Vec<Group>,
    matches: fn(Rect, Rect) -> bool,
    budget: &mut usize,
) -> Result<(), String> {
    loop {
        let mut pair = None;
        for (i, a) in groups.iter().enumerate() {
            if let Some((j, b)) = groups
                .iter()
                .enumerate()
                .skip(i + 1)
                .find(|(_, b)| matches(a.rect, b.rect))
            {
                charge(budget, j - i)?;
                pair = Some((i, j, *b));
                break;
            }
            charge(budget, groups.len() - i)?;
        }
        let Some((i, j, b)) = pair else { return Ok(()) };
        if let Some(a) = groups.get_mut(i) {
            a.add(b);
        }
        groups.remove(j);
    }
}

#[derive(Default)]
struct Block {
    rect: Rect,
    prose: bool,
    label: bool,
    letters: bool,
    table: bool,
    filled: bool,
    image: bool,
}
impl Block {
    fn read(b: &V) -> Self {
        let mut block = Self {
            rect: Rect::of(b),
            ..Self::default()
        };
        match s(&b["kind"]) {
            "text" => {
                let lines = arr(&b["lines"]);
                let lengths = lines
                    .iter()
                    .map(|l| trim(&inline::line_text(l)).chars().count())
                    .collect::<Vec<_>>();
                block.prose = lengths.iter().filter(|&&n| n >= 40).count() >= 2
                    || (lengths.len() >= 3 && lengths.iter().sum::<usize>() >= 30 * lengths.len());
                if !block.prose && lengths.iter().all(|&n| n <= MAX_LABEL_CHARS) {
                    static LETTER: LazyLock<Option<Regex>> =
                        LazyLock::new(|| Regex::with_flags(r"\p{L}", "u").ok());
                    let t = inline::text(lines);
                    block.label = !caption(&t);
                    block.letters = LETTER.as_ref().is_some_and(|re| re.find(&t).is_some());
                }
            }
            "table" => {
                block.table = true;
                let mut count = 0;
                let mut filled = 0;
                for c in arr(&b["rows"])
                    .iter()
                    .flat_map(arr)
                    .filter(|c| c["vMerge"] != "continue")
                {
                    count += 1;
                    if arr(&c["blocks"])
                        .iter()
                        .flat_map(|p| arr(&p["lines"]))
                        .flat_map(|l| arr(&l["spans"]))
                        .any(|span| !trim(s(&span["text"])).is_empty())
                    {
                        filled += 1;
                    }
                }
                block.filled = count > 0 && filled * 2 >= count;
            }
            "image" => block.image = true,
            _ => {}
        }
        block
    }
    fn belongs(&self, g: Group, reach: Rect) -> bool {
        if self.label {
            if self.letters {
                reach.centered(self.rect)
            } else {
                reach.intersects(self.rect)
            }
        } else if self.table {
            (g.embedded || !self.filled) && reach.pad(LABEL_REACH).holds(self.rect)
        } else {
            self.image && g.rect.centered(self.rect)
        }
    }
}

pub(super) fn drawings(args: &V) -> Result<V, String> {
    let mut budget = MAX_COMPARISONS;
    let blocks = arr(&args["blocks"])
        .iter()
        .map(Block::read)
        .collect::<Vec<_>>();
    let prose = blocks
        .iter()
        .filter(|b| b.prose)
        .map(|b| b.rect)
        .collect::<Vec<_>>();
    let tables = blocks
        .iter()
        .filter(|b| b.filled)
        .map(|b| b.rect)
        .collect::<Vec<_>>();
    let mut shapes = Vec::new();
    for shape in arr(&args["shapes"]) {
        charge(&mut budget, tables.len() + prose.len())?;
        let rect = Rect::of(shape);
        let kind = s(&shape["kind"]);
        if tables.iter().any(|t| t.pad(2.).holds(rect))
            || matches!(kind, "bar" | "rule" | "form")
                && prose.iter().any(|&p| rect.pad(1.).holds(p))
        {
            continue;
        }
        shapes.push(Group {
            rect,
            embedded: kind == "form",
            curves: usize::from(kind == "curve"),
            bars: usize::from(kind == "bar"),
            count: 1,
        });
    }
    let mut groups = cluster(&shapes, &mut budget)?;
    combine(&mut groups, Rect::aligned, &mut budget)?;
    let mut drawings = Vec::new();
    for g in groups {
        if !g.drawing() {
            continue;
        }
        let r = g.rect;
        let share = r.area() / n(&args["pageArea"]);
        if !(MIN_FIGURE_SHARE..=MAX_FIGURE_SHARE).contains(&share)
            || r.width() < 50.
            || r.height() < 30.
        {
            continue;
        }
        if prose.iter().any(|&p| r.centered(p)) {
            continue;
        }
        if !g.embedded
            && tables.iter().map(|t| t.overlap(r).area()).sum::<f64>() > TABLE_SHARE * r.area()
        {
            continue;
        }
        drawings.push(g);
    }
    combine(&mut drawings, Rect::intersects, &mut budget)?;
    let bounds = Rect {
        x1: n(&args["widthPt"]),
        y1: n(&args["heightPt"]),
        ..Rect::default()
    };
    let mut taken = HashSet::new();
    let mut plans = Vec::new();
    for g in drawings {
        charge(&mut budget, blocks.len())?;
        let reach = g.rect.pad(LABEL_REACH);
        let mut r = g.rect;
        let mut ids = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            if !taken.contains(&i) && b.belongs(g, reach) {
                ids.push(i);
                taken.insert(i);
                r = r.union(b.rect);
            }
        }
        plans.push(json!({"box":r.pad(PICTURE_PAD).overlap(bounds),"blocks":ids}));
    }
    Ok(V::Array(plans))
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or_default()
}
fn piece(chars: &[V]) -> Option<V> {
    let ink = chars
        .iter()
        .filter(|c| c["text"] != " ")
        .collect::<Vec<_>>();
    let first = ink.first()?;
    let rect = ink.iter().map(|c| Rect::of(c)).reduce(Rect::union)?;
    let text = chars.iter().map(|c| s(&c["text"])).collect::<String>();
    let baseline = median(ink.iter().map(|c| n(&c["baseline"])).collect());
    let size = median(ink.iter().map(|c| n(&c["size"])).collect());
    let script = ink
        .iter()
        .find(|c| c["script"] != "common")
        .unwrap_or(first);
    let bold = ink.iter().all(|c| c["bold"] == true);
    Some(
        json!({"spans":[{"text":trim(&text),"box":rect,"fontSize":size,"fontFamily":"","bold":bold,"italic":false,"color":"000000","dir":"ltr","script":script["script"]}],"box":rect,"baseline":baseline,"endsWithHyphen":false}),
    )
}
fn pieces(chars: &[V]) -> Vec<V> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut last: Option<&V> = None;
    for (i, c) in chars.iter().enumerate() {
        if c["text"] == " " {
            continue;
        }
        let upright = c["upright"] == true;
        if !upright
            || last.is_some_and(|prev| {
                let em = n(&prev["size"]).max(n(&c["size"]));
                let a = Rect::of(prev);
                let b = Rect::of(c);
                (n(&c["baseline"]) - n(&prev["baseline"])).abs() > 0.3 * em
                    || b.x0 - a.x1 > em
                    || b.x1 < a.x0
            })
        {
            out.extend(chars.get(start..i).and_then(piece));
            start = if upright { i } else { i + 1 };
        }
        last = upright.then_some(c);
    }
    out.extend(chars.get(start..).and_then(piece));
    out
}

fn stack(mut lines: Vec<V>, budget: &mut usize) -> Result<Vec<Vec<V>>, String> {
    static WORD: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::with_flags(r"\p{L}[^\p{L}]*\p{L}[^\p{L}]*\p{L}|[\p{Script=Han}\p{Script=Hangul}\p{Script=Hiragana}\p{Script=Katakana}]","u").ok()
    });
    lines.sort_by(|a, b| {
        let (x, y) = (Rect::of(a), Rect::of(b));
        y.y1.total_cmp(&x.y1).then(x.x0.total_cmp(&y.x0))
    });
    let mut groups = Vec::<Vec<V>>::new();
    for line in lines {
        charge(budget, groups.len())?;
        let r = Rect::of(&line);
        let under = groups.iter_mut().find(|group| {
            group.last().is_some_and(|last| {
                let a = Rect::of(last);
                let gap = a.y0 - r.y1;
                gap >= -0.2 * r.height()
                    && gap <= LABEL_STACK_GAP * r.height()
                    && a.overlap(r).width() >= 0.5 * a.width().min(r.width())
            })
        });
        if let Some(group) = under {
            group.push(line);
        } else {
            groups.push(vec![line]);
        }
    }
    groups.retain(|g| {
        WORD.as_ref()
            .is_some_and(|re| re.find(&inline::text(g)).is_some())
    });
    Ok(groups)
}

pub(super) fn labels(args: &V) -> Result<V, String> {
    let mut budget = MAX_COMPARISONS;
    let mut lines = pieces(arr(&args["chars"]));
    let mut plans = Vec::new();
    for plan in arr(&args["plans"]) {
        charge(&mut budget, lines.len())?;
        let rect = Rect::of(plan);
        let (mine, rest): (Vec<_>, Vec<_>) =
            lines.into_iter().partition(|l| rect.centered(Rect::of(l)));
        lines = rest;
        let bounds = mine.iter().map(Rect::of).fold(rect, Rect::union);
        let labels = stack(mine, &mut budget)?;
        plans.push(json!({"box":bounds,"blocks":plan["blocks"],"labels":labels}));
    }
    Ok(V::Array(plans))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_absorbs_ticks_but_keeps_numbered_caption() -> Result<(), String> {
        let area = json!({"x0":10,"x1":200,"y0":80,"y1":160});
        let label = json!({"x0":30,"x1":80,"y0":96,"y1":108});
        let plans = drawings(&json!({
           "pageArea":250000,"widthPt":500,"heightPt":500,
           "shapes":[{"kind":"curve","box":area},{"kind":"curve","box":area}],
           "blocks":[
               {"kind":"text","box":label,"lines":[{"spans":[{"text":"150"}]}]},
               {"kind":"text","box":label,"lines":[{"spans":[{"text":"Figure 2. Example"}]}]}
           ]
        }))?;
        assert_eq!(plans[0]["blocks"], json!([0]));
        let chars = ["월", "120", "Sales"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                json!({
                   "text":text,"box":label,"size":10,"baseline":96+i*6,"upright":true,
                   "script":"common"
                })
            })
            .collect::<Vec<_>>();
        let figures = labels(&json!({"plans":plans,"chars":chars}))?;
        assert_eq!(arr(&figures[0]["labels"]).len(), 2);
        Ok(())
    }
}
