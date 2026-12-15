use super::*;
use docx_engine::save::save::xml_number_usable::{usable_number, usable_position_offset};
use section::Geometry;
use text::{max_font, native, pitch, runs};

pub(super) fn floating(b: &PageBlock) -> Option<&ImageBlock> {
    match b {
        PageBlock::Image(i) if i.float.is_some() => Some(i),
        _ => None,
    }
}
pub(super) fn wrap<'a>(img: &'a ImageBlock, p: &IrPage) -> &'a str {
    if p.width_pt > p.height_pt || img.bounds.height().max(1.) >= p.height_pt * 0.6 {
        "behind"
    } else {
        img.float.as_ref().map_or("behind", |f| f.wrap.as_str())
    }
}
fn px(n: f64) -> f64 {
    round(n * (96. / 72.)).max(1.)
}
pub(super) fn pinned(img: &ImageBlock, p: &IrPage, z: Option<usize>) -> V {
    let b = img.bounds;
    let mut v = json!({
        "source":img.source,
        "mime": img.mime,
        "widthPx": px(b.width().max(1.)),
        "heightPx": px(b.height().max(1.)),
        "wrap": wrap(img,p),
        "posOffsetEmu": {"x":emu(b.x0),
        "y": emu(p.height_pt-b.y1),
        "relativeTo": "page"},
        "paraSpacing": {"afterTwips":0,
        "lineTwips": 20,
        "lineRule": "exact"}
    });
    if let Some(z) = z {
        v["zOrder"] = json!(z)
    }
    v
}
pub(super) fn background(r: &PageRender, p: &IrPage) -> V {
    json!({
        "source":r.source,
        "mime": r.mime,
        "widthPx": px(p.width_pt),
        "heightPx": px(p.height_pt),
        "wrap": "behind",
        "posOffsetEmu": {"x":0,
        "y": 0,
        "relativeTo": "page"},
        "paraSpacing": {"afterTwips":0,
        "lineTwips": 20,
        "lineRule": "exact"}
    })
}
fn display(i: &ImageBlock, g: &Geometry, scale: f64) -> (f64, f64) {
    let w = i.bounds.width().max(1.);
    let x = w.min(g.width) * scale;
    (x, i.bounds.height().max(1.) * (x / w))
}
pub(super) fn inline(i: &ImageBlock, g: &Geometry, p: &IrPage, gap: f64, scale: f64) -> V {
    let right = p.width_pt - g.right;
    let tol = (g.width * 0.02).max(6.);
    let align = if (i.bounds.center_x() - (g.left + right) / 2.).abs() <= 2. * tol {
        "center"
    } else if i.bounds.x1 >= right - tol && i.bounds.x0 > g.left + tol {
        "right"
    } else {
        "left"
    };
    let (w, h) = display(i, g, scale);
    let mut spacing = json!({"afterTwips":0,"lineTwips":20,"lineRule":"atLeast"});
    if gap > 0. {
        spacing["beforeTwips"] = json!(tw(gap))
    }
    json!({"kind":"image","image":{"source":i.source,"mime":i.mime,"widthPx":px(w),"heightPx":px(h),"align":align,"paraSpacing":spacing}})
}
pub(super) struct Card<'a> {
    pub id: usize,
    pub region: &'a CardRegion,
    members: Vec<&'a TextBlock>,
    ink: Rect,
}
fn usable(b: Rect) -> bool {
    [b.x0, b.y0, b.x1, b.y1]
        .into_iter()
        .all(|n| usable_number(n, 12700.).is_some())
}
pub(super) fn cards(p: &IrPage) -> HashMap<usize, Card<'_>> {
    let mut groups: HashMap<usize, Vec<&TextBlock>> = HashMap::new();
    for b in &p.blocks {
        if let PageBlock::Text(t) = b
            && let Some(id) = t.card_id
        {
            groups.entry(id).or_default().push(t)
        }
    }
    groups
        .into_iter()
        .filter_map(|(id, members)| {
            let region = p.cards.get(id)?;
            let r = region.bounds;
            if !usable(r) || members.iter().any(|m| !usable(m.bounds)) {
                return None;
            }
            usable_number(p.height_pt, 12700.)?;
            usable_position_offset(r.x0, 12700.)?;
            usable_position_offset(p.height_pt - r.y1, 12700.)?;
            let ink = members.iter().map(|t| t.bounds).reduce(Rect::union)?;
            Some((
                id,
                Card {
                    id,
                    region,
                    members,
                    ink,
                },
            ))
        })
        .collect()
}
impl Card<'_> {
    pub fn pad(&self) -> f64 {
        (self.ink.y0 - self.region.bounds.y0).max(0.)
    }
    pub fn gap(&self, b: &PageBlock) -> f64 {
        (spacing(b) - (self.region.bounds.y1 - b.bounds().y1).max(0.)).max(0.)
    }
    pub fn save(&self, page: &IrPage, br: bool, gap: f64, scale: f64) -> Result<V> {
        let r = self.region.bounds;
        let l = (self.ink.x0 - r.x0).max(0.);
        let t = (r.y1 - self.ink.y1).max(0.) * scale;
        let right = (r.x1 - self.ink.x1 - (r.width() * 0.04).max(4.)).max(0.);
        let paragraphs: Vec<_> = self
            .members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut f = text::format(m, scale);
                if i > 0
                    && let Some(n) = m.spacing_before_pt.filter(|n| *n > 0.)
                {
                    f["spaceBefore"] = json!(tw(n * scale))
                }
                let indent = m.bounds.x0 - (r.x0 + l);
                if m.align == Alignment::Left && m.direction != Direction::Rtl && indent >= 1. {
                    f["indentLeft"] = json!(tw(indent))
                }
                json!({"runs":runs(m,true),"format":f})
            })
            .collect();
        let id = page
            .index
            .checked_mul(8)
            .and_then(|n| n.checked_add(7000))
            .and_then(|n| n.checked_add(self.id))
            .ok_or("PDF card id out of range")?;
        let mut v = json!({
            "anchor":"page",
            "wrap": "topAndBottom",
            "xEmu": emu(r.x0),
            "yEmu": emu(page.height_pt-r.y1),
            "widthEmu": emu(r.width()),
            "heightEmu": emu(r.height()*scale),
            "fillHex": self.region.color,
            "insetsEmu": {"l":emu(l),
            "t": emu(t),
            "r": emu(right),
            "b": emu(self.pad()*scale)},
            "zOrder": 2000+self.id,
            "id": id,
            "paragraphs": paragraphs,
            "holderLineTwips": 20
        });
        if self.region.rounded {
            v["cornerRadiusEmu"] = json!(emu(6f64.min(r.height() / 4.)))
        }
        if gap > 0. {
            v["holderSpacingBeforeTwips"] = json!(tw(gap))
        }
        if br {
            v["holderPageBreakBefore"] = json!(true)
        }
        let opts = serde_json::from_value(v).map_err(|e| format!("PDF Word card: {e}"))?;
        docx_engine::generate::drawing_build::build_anchored_textbox_paragraph_xml(&opts).map(xml)
    }
}
pub(super) fn card_for<'a>(
    group: &'a HashMap<usize, Card<'a>>,
    b: &PageBlock,
) -> Option<&'a Card<'a>> {
    if let PageBlock::Text(t) = b {
        group.get(&t.card_id?)
    } else {
        None
    }
}
pub(super) fn spacing(b: &PageBlock) -> f64 {
    match b {
        PageBlock::Image(i) => i.spacing_before_pt,
        PageBlock::Text(t) => t.spacing_before_pt,
        PageBlock::Table(t) => t.spacing_before_pt,
    }
    .unwrap_or_default()
}
pub(super) fn height(b: &PageBlock, g: &Geometry, scale: f64) -> f64 {
    match b {
        PageBlock::Text(t) => {
            native(t).max(1) as f64
                * if t.border.is_some() && t.lines.is_empty() {
                    20.
                } else {
                    pitch(t, scale)
                }
                / 20.
        }
        PageBlock::Image(i) => display(i, g, scale).1,
        PageBlock::Table(t) => table::heights(t).into_iter().flatten().sum::<f64>() * scale,
    }
}
pub(super) fn surplus(b: &PageBlock) -> f64 {
    if let PageBlock::Text(t) = b
        && !t.lines.is_empty()
        && max_font(t) <= 14.
    {
        (pitch(t, 1.) * native(t) as f64 / 20. - t.bounds.height()).max(0.)
    } else {
        0.
    }
}
fn at_risk(t: &TextBlock, w: f64) -> bool {
    max_font(t) >= 28. && t.lines.iter().any(|l| l.bounds.width() >= 0.85 * w.max(1.))
}
fn body_risk(t: &TextBlock, g: &Geometry) -> bool {
    max_font(t) < 28.
        && t.lines.len() <= 3
        && t.lines.iter().any(|l| {
            if g.left + g.width - l.bounds.x1 > 0.015 * g.width || l.bounds.width() < 0.5 * g.width
            {
                return false;
            }
            let letters = l.spans.iter().flat_map(|s| s.text.chars());
            let n = letters.clone().filter(|&c| !is_js_space(c)).count();
            n > 0
                && letters
                    .filter(|&c| matches!(c as u32,0x2e80..=0x9fff|0xf900..=0xfaff|0xff00..=0xffef))
                    .count()
                    * 2
                    >= n
        })
}
pub(super) struct Budget {
    pub usable: f64,
    pub scale: f64,
    pub gaps: f64,
    pub pay: bool,
    pub lead: f64,
    pub split: bool,
}
/// Reserve space for footnotes and likely reflow before distributing vertical gaps.
pub(super) fn budget(
    p: &IrPage,
    sections: &[PageSection],
    g: &Geometry,
    cards: &HashMap<usize, Card>,
    pins: &[&ImageBlock],
) -> Budget {
    let lead = sections
        .first()
        .and_then(|s| s.columns.first())
        .and_then(|c| c.blocks.iter().find(|b| floating(b).is_none()))
        .map(|b| p.height_pt - g.top - b.bounds().y1)
        .filter(|n| !p.flows_from_previous && *n >= 2.)
        .unwrap_or_default();
    let notes: f64 = p
        .footnotes
        .iter()
        .map(|n| n.blocks.iter().map(|t| t.bounds.height()).sum::<f64>())
        .sum();
    let usable =
        (p.height_pt - g.top - g.bottom - 48. - if notes > 0. { notes + 12. } else { 0. }).max(0.);
    let mut total = if !pins.is_empty() || p.background_render.is_some() {
        1.
    } else {
        0.
    };
    let (mut want, mut risk, mut body, mut extra, mut pad) = (0., 0., 0f64, 0., 0.);
    let mut emitted = HashSet::new();
    let mut has_table = false;
    let mut micro = 0;
    for s in sections {
        let (mut high, mut spaced) = (0f64, 0f64);
        let mut small = s.columns.len() == 2;
        for c in &s.columns {
            let (mut h, mut gap, mut plain) = (0., 0., 0.);
            for b in c.blocks.iter().filter(|b| floating(b).is_none()) {
                has_table |= matches!(b, PageBlock::Table(_));
                let n = height(b, g, 1.);
                plain += n;
                if s.columns.len() == 1 {
                    extra += surplus(b)
                }
                if let Some(card) = card_for(cards, b) {
                    if emitted.insert(card.id) {
                        h += card.region.bounds.height();
                        gap += (card.gap(b) - pad).max(0.);
                        pad = card.pad()
                    }
                    continue;
                }
                h += n;
                gap += (spacing(b) - pad).max(0.);
                pad = 0.;
                if let PageBlock::Text(t) = b
                    && t.lines.len() >= 2
                {
                    if at_risk(t, c.bounds.width()) {
                        risk += n / t.lines.len() as f64
                    } else if s.columns.len() == 1 && body_risk(t, g) {
                        body += n / t.lines.len() as f64
                    }
                }
            }
            small &= plain <= 48.;
            high = high.max(h);
            spaced = spaced.max(h + gap)
        }
        if small {
            micro += 1
        }
        total += high;
        want += (spaced - high).max(0.);
    }
    total += risk;
    let chrome = if !has_table && micro >= 2 {
        micro.min(3) as f64 * 16.
    } else {
        0.
    };
    let scale = if total > usable {
        ((usable - 36.) / total).max(0.55)
    } else {
        1.
    };
    let lead = lead.min((usable - total * scale).max(0.));
    let left = usable - total * scale - chrome - lead;
    let guard = if want <= 0. || left >= want {
        0.
    } else {
        body.min(40.)
    };
    let room = usable - total * scale - guard - chrome - lead;
    let gaps = if want > 0. {
        (room / want).clamp(0., 1.)
    } else {
        1.
    };
    let pay = room - want < extra + 96.;
    emitted.clear();
    let split = sections.iter().flat_map(|s| &s.columns).all(|c| {
        let mut h = 0.;
        for b in c.blocks.iter().filter(|b| floating(b).is_none()) {
            if let Some(card) = card_for(cards, b) {
                if emitted.insert(card.id) {
                    h += card.region.bounds.height() * scale + card.gap(b) * gaps
                }
                continue;
            }
            let n = height(b, g, scale);
            h += n + spacing(b) * gaps;
            if let PageBlock::Text(t) = b
                && !t.lines.is_empty()
                && at_risk(t, c.bounds.width())
            {
                h += n / t.lines.len() as f64
            }
        }
        h <= usable + 24. - 36.
    }) && pins.iter().all(|i| wrap(i, p) == "behind");
    Budget {
        usable,
        scale,
        gaps,
        pay,
        lead,
        split,
    }
}
