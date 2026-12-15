//! Two passes: measure, then place at the group's weighted mode, reserving
//! the ink of every accepted translation for subsequent blocks.
use super::{layout::*, *};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Block {
    pub text: String,
    pub boxes: Vec<Rect>,
    pub pages: Vec<usize>,
    pub size: f64,
    pub line_height: f64,
    pub align: String,
    pub font: usize,
    pub group: String,
    pub expandable: bool,
    pub container: Option<Rect>,
    #[serde(default)]
    pub alternatives: Vec<Vec<Rect>>,
}
#[derive(Deserialize, Serialize)]
pub(super) struct Space {
    pub text: Vec<Rect>,
    pub shapes: Vec<Rect>,
    pub content: Rect,
}
#[derive(Serialize)]
pub(super) struct Placement {
    pub layout: Layout,
    pub boxes: Vec<Rect>,
}

const EXPAND_BELOW: f64 = 0.9;
const GAP_DOWN_EM: f64 = 0.2;
const GAP_RIGHT_EM: f64 = 0.5;
const TOUCH: f64 = 0.25;
const SHRINK_STEP: f64 = 0.04;

struct Around {
    obstacles: Vec<Rect>,
    containers: Vec<Rect>,
}

impl Around {
    fn clear(&self, r: Rect) -> bool {
        !self.obstacles.iter().any(|o| r.intersects(*o, TOUCH))
            && self.containers.iter().all(|c| c.holds(r, TOUCH))
    }

    // Labels first widen around their center. Paragraphs first grow down.
    fn grow(&self, b: Rect, content: Rect, size: f64, label: bool) -> Vec<Rect> {
        let mut out = Vec::new();
        let mut wide = b;
        let gap = (GAP_DOWN_EM * size).max(if label { 2. } else { 1. });
        if label {
            let mut left = f64::NEG_INFINITY;
            let mut right = f64::INFINITY;
            for ob in &self.obstacles {
                if ob.y0 >= b.y1 || ob.y1 <= b.y0 {
                    continue;
                }
                if ob.x1 <= b.x0 + 0.5 {
                    left = left.max(ob.x1 + gap)
                }
                if ob.x0 >= b.x1 - 0.5 {
                    right = right.min(ob.x0 - gap)
                }
            }
            for c in &self.containers {
                left = left.max(c.x0 + 1.);
                right = right.min(c.x1 - 1.);
            }
            let half = (b.x0 - left).min(right - b.x1).max(0.);
            wide.x0 -= half;
            wide.x1 += half;
            if half > 0.5 {
                out.push(wide)
            }
        }
        let mut y0 = if label {
            f64::NEG_INFINITY
        } else {
            b.y0.min(content.y0)
        };
        for ob in &self.obstacles {
            if ob.x0 < wide.x1 && ob.x1 > wide.x0 && ob.y1 <= b.y0 + 0.5 {
                y0 = y0.max(ob.y1 + gap)
            }
        }
        for c in &self.containers {
            y0 = y0.max(c.y0 + 1.)
        }
        let down = Rect {
            y0: y0.min(b.y0),
            ..wide
        };
        if down.y0 < b.y0 - 0.5 {
            out.push(down)
        }
        if !label {
            let mut x1 = b.x1.max(content.x1);
            for ob in &self.obstacles {
                if ob.y0 < down.y1 && ob.y1 > down.y0 && ob.x0 >= b.x1 - 0.5 {
                    x1 = x1.min(ob.x0 - (size * GAP_RIGHT_EM).max(3.))
                }
            }
            for c in &self.containers {
                x1 = x1.min(c.x1 - 1.)
            }
            if x1 > b.x1 + 0.5 {
                out.push(Rect { x1, ..down })
            }
        }
        out
    }
}

#[derive(Default)]
struct Page<'a> {
    space: Option<&'a Space>,
    boxes: Vec<(usize, Rect)>,
    claimed: Vec<Rect>,
}
impl Page<'_> {
    fn near(&self, id: usize, b: &Block, own: Rect, content: Option<Rect>) -> Around {
        let extent = content.unwrap_or(own);
        let reach = Rect {
            x0: own.x0 - b.size,
            y0: own.y0.min(extent.y0) - b.size,
            x1: own.x1.max(extent.x1) + b.size,
            y1: own.y1 + b.size,
        };
        let mut obstacles = Vec::new();
        let mut containers = Vec::new();
        let solid = self
            .space
            .into_iter()
            .flat_map(|s| s.text.iter().copied())
            .chain(
                self.boxes
                    .iter()
                    .filter(|(other, _)| *other != id)
                    .map(|(_, r)| *r),
            );
        obstacles.extend(solid.filter(|r| !r.intersects(own, 0.) && r.intersects(reach, 0.)));
        obstacles.extend(
            self.claimed
                .iter()
                .copied()
                .filter(|r| r.intersects(reach, 0.)),
        );
        for r in self
            .space
            .into_iter()
            .flat_map(|s| s.shapes.iter().copied())
            .chain(b.container)
        {
            if r.holds(own, 1.) {
                containers.push(r)
            } else if !r.intersects(own, 0.) && r.intersects(reach, 0.) {
                obstacles.push(r)
            }
        }
        Around {
            obstacles,
            containers,
        }
    }
}

fn first_fit(
    id: usize,
    b: &Block,
    pages: &HashMap<usize, Page>,
    font: &Font,
    steps: &[f64],
    from: usize,
) -> Option<(usize, Placement)> {
    let first = b.pages.first()?;
    let content = b
        .container
        .or_else(|| pages.get(first)?.space.map(|s| s.content));
    let mut around = Vec::new();
    for (i, (r, p)) in b.boxes.iter().zip(&b.pages).enumerate() {
        around.push(
            pages
                .get(p)?
                .near(id, b, *r, content.filter(|_| i == 0 && b.expandable)),
        );
    }
    let mut grown = None;
    for (step, &scale) in steps.iter().enumerate().skip(from) {
        let size = b.size * scale;
        let attempt = |boxes: &[Rect]| {
            let layout = layout(
                &b.text,
                boxes,
                size,
                font,
                b.line_height,
                b.align == "center",
            )?;
            if layout.overflowed {
                return None;
            }
            for line in &layout.lines {
                if !around.get(line.part)?.clear(font.ink(line, size)) {
                    return None;
                }
            }
            Some((
                step,
                Placement {
                    layout,
                    boxes: boxes.to_vec(),
                },
            ))
        };
        if let Some(fit) = attempt(&b.boxes) {
            return Some(fit);
        }
        for alt in &b.alternatives {
            if let Some(fit) = attempt(alt) {
                return Some(fit);
            }
        }
        if b.expandable
            && scale < EXPAND_BELOW
            && let Some(content) = content
        {
            if grown.is_none() {
                grown = Some(around.first()?.grow(
                    *b.boxes.first()?,
                    content,
                    b.size,
                    b.container.is_some(),
                ))
            }
            for r in grown.as_ref()? {
                if let Some(fit) = attempt(&[*r]) {
                    return Some(fit);
                }
            }
        }
    }
    None
}

pub(super) fn place(
    blocks: &[Block],
    spaces: &[(usize, Space)],
    floor: f64,
    fonts: &[Option<Font>],
) -> Result<Vec<Option<Placement>>, String> {
    if !(0.0..=1.0).contains(&floor) {
        return Err("invalid font scale".into());
    }
    let mut steps: Vec<_> = (0..=25)
        .map(|k| 1. - f64::from(k) * SHRINK_STEP)
        .take_while(|s| *s > floor + 1e-6)
        .collect();
    steps.push(floor);
    let mut pages = HashMap::new();
    for (n, space) in spaces {
        pages.insert(
            *n,
            Page {
                space: Some(space),
                ..Page::default()
            },
        );
    }
    for (id, b) in blocks.iter().enumerate() {
        if b.boxes.len() != b.pages.len()
            || b.boxes.is_empty()
            || b.boxes.len() > 2048
            || b.text.len() > 500_000
            || b.alternatives.len() > 16
        {
            return Err("invalid placement dimensions".into());
        }
        for (r, p) in b.boxes.iter().zip(&b.pages) {
            pages.entry(*p).or_default().boxes.push((id, *r))
        }
    }
    for page in pages.values() {
        let count = page.boxes.len();
        let objects = page.space.map_or(0, |s| s.text.len() + s.shapes.len());
        if count.saturating_mul(count + objects) > 16_000_000 {
            return Err("too many overlapping objects".into());
        }
    }
    let lookup = |b: &Block| {
        fonts
            .get(b.font)
            .and_then(Option::as_ref)
            .ok_or("unknown font")
    };
    let mut weights: HashMap<&str, HashMap<usize, usize>> = HashMap::new();
    let mut best = Vec::new();
    for (id, b) in blocks.iter().enumerate() {
        let fit = first_fit(id, b, &pages, lookup(b)?, &steps, 0).map(|(step, _)| step);
        if let Some(step) = fit {
            *weights
                .entry(&b.group)
                .or_default()
                .entry(step)
                .or_default() += b.text.chars().count();
        }
        best.push(fit);
    }
    let mut out = Vec::new();
    for (id, (b, mine)) in blocks.iter().zip(best).enumerate() {
        let font = lookup(b)?;
        let fit = mine.and_then(|step| {
            let shared = weights
                .get(b.group.as_str())?
                .iter()
                .map(|(&k, &weight)| (weight, k))
                .max()?
                .1;
            first_fit(id, b, &pages, font, &steps, step.max(shared)).map(|(_, p)| p)
        });
        if let Some(at) = &fit {
            for line in &at.layout.lines {
                let p = b.pages.get(line.part).ok_or("invalid line index")?;
                pages
                    .entry(*p)
                    .or_default()
                    .claimed
                    .push(font.ink(line, at.layout.size));
            }
        }
        out.push(fit);
    }
    Ok(out)
}
