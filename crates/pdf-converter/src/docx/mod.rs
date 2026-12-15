//! Editable Word reconstruction from PDF page geometry.
use jscompat::{is_js_space, math_round as round};
use pdf_analyzer::{
    geometry::Rect,
    ir::*,
    script::{Script, east_asian, no_space},
};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};
type Result<T> = std::result::Result<T, String>;
fn tw(n: f64) -> f64 {
    round(n * 20.)
}
fn emu(n: f64) -> f64 {
    round(n * 12700.)
}
fn string(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn xml(s: String) -> V {
    json!({"kind":"xml","xml":s})
}
pub type Measure<'a> = dyn Fn(&str, &str, f64, bool, bool) -> Result<Option<f64>> + 'a;
mod text;
pub use text::{fit, highlight};
mod layout;
mod section;
mod table;

use layout::*;
use section::{Geometry, Signature};
fn spacer(gap: f64, br: bool) -> V {
    let mut f = json!({"spaceAfter":0,"lineRule":"exact","lineRawTwips":tw(gap).max(20.)});
    if br {
        f["pageBreakBefore"] = json!(true)
    }
    json!({"kind":"generated","block":{"type":"paragraph","runs":[],"format":f}})
}
#[derive(Default)]
struct Document {
    blocks: Vec<V>,
    numbering: text::Numbering,
    last_table: bool,
    need_break: bool,
    current: Option<Signature>,
    continuous: bool,
    has_sections: bool,
    force: bool,
    title: bool,
    starts: Vec<(usize, usize)>,
}
impl Document {
    fn open(&mut self, mut sig: Signature, g: &Geometry, at_start: bool) {
        if let Some(old) = &self.current {
            if !self.force && old.same(&sig, at_start) {
                return;
            }
            if !at_start {
                sig.w = old.w;
                sig.h = old.h
            }
            self.blocks
                .push(old.section_break(g, self.continuous, self.title));
            if at_start {
                if let Some((_, start)) = self.starts.last_mut() {
                    *start = self.blocks.len()
                }
                self.need_break = false;
            }
            self.title = false;
            self.has_sections = true;
            self.last_table = false;
            self.continuous = !at_start;
        }
        self.current = Some(sig);
        self.force = false;
    }
    fn page_break(&mut self) {
        if self.need_break {
            self.blocks.push(spacer(0., true));
            self.need_break = false;
            self.last_table = false
        }
    }
    fn pins(&mut self, p: &IrPage, mut images: Vec<&ImageBlock>) {
        images.sort_by_key(|i| i.z.unwrap_or_default());
        let mut values: Vec<_> = p
            .background_render
            .iter()
            .map(|r| background(r, p))
            .chain(
                images
                    .iter()
                    .enumerate()
                    .map(|(rank, i)| pinned(i, p, Some(rank + 1))),
            )
            .collect();
        if values.is_empty() {
            return;
        }
        self.page_break();
        self.blocks.push(if values.len() == 1 {
            json!({"kind":"image","image":values.pop()})
        } else {
            json!({"kind":"images","images":values})
        });
        self.last_table = false;
    }
    fn canvas(&mut self, p: &IrPage, g: &Geometry, measure: &Measure) -> Result<()> {
        self.force = true;
        self.open(Signature::single(p), g, self.need_break);
        self.pins(
            p,
            p.background_panels
                .iter()
                .chain(&p.decor_images)
                .chain(p.blocks.iter().filter_map(floating))
                .collect(),
        );
        for b in &p.blocks {
            if floating(b).is_some()
                || matches!(b,PageBlock::Text(t) if t.lines.is_empty()&&t.border.is_none())
            {
                continue;
            }
            self.page_break();
            let output = match b {
                PageBlock::Text(t) => text::canvas(t, p),
                PageBlock::Table(t) => {
                    if self.last_table {
                        self.blocks.push(spacer(0., false))
                    }
                    table::save(t, 1., 0., 0., Some(p.height_pt), measure)?
                }
                PageBlock::Image(i) => json!({"kind":"image","image":pinned(i,p,None)}),
            };
            self.blocks.push(output);
            self.last_table = matches!(b, PageBlock::Table(_));
        }
        self.page_break();
        self.force = true;
        Ok(())
    }
    fn page(&mut self, p: &IrPage, g: &Geometry, measure: &Measure) -> Result<()> {
        self.need_break = p.index > 0 && !p.flows_from_previous;
        let start = self.blocks.len();
        self.starts.push((p.index, start));
        if (p.scanned || p.degraded)
            && let Some(r) = &p.render
        {
            self.open(Signature::single(p), g, self.need_break);
            if self.need_break || self.last_table {
                self.blocks.push(spacer(0., self.need_break))
            }
            self.last_table = false;
            self.blocks
                .push(json!({"kind":"image","image":background(r,p)}));
            return Ok(());
        }
        if p.canvas {
            return self.canvas(p, g, measure);
        }
        let fallback;
        let sections = if p.sections.is_empty() && !p.blocks.is_empty() {
            let bounds = p
                .blocks
                .iter()
                .map(PageBlock::bounds)
                .reduce(Rect::union)
                .unwrap_or_default();
            fallback = vec![PageSection {
                bounds,
                columns: vec![PageColumn {
                    bounds,
                    blocks: p.blocks.clone(),
                }],
                ..Default::default()
            }];
            &fallback
        } else {
            &p.sections
        };
        let cards = cards(p);
        let mut pins: Vec<_> = p
            .background_panels
            .iter()
            .filter(|i| i.card_id.is_none())
            .chain(
                sections
                    .iter()
                    .flat_map(|s| &s.columns)
                    .flat_map(|c| &c.blocks)
                    .filter_map(floating),
            )
            .collect();
        let mut budget = budget(p, sections, g, &cards, &pins);
        if sections.is_empty() && p.background_render.is_some() {
            self.open(Signature::single(p), g, self.need_break);
            self.pins(p, vec![]);
        }
        let mut emitted = HashSet::new();
        let mut pad = 0.;
        let mut consumed = 0.;
        for (si, s) in sections.iter().enumerate() {
            let (sig, widths) = Signature::layout(p, s, g);
            self.open(sig, g, si == 0 && self.need_break);
            if si == 0 {
                self.pins(p, std::mem::take(&mut pins))
            }
            let mut tallest = 0f64;
            for (ci, c) in s.columns.iter().enumerate() {
                let mut top = ci > 0 && budget.split;
                if top {
                    self.page_break();
                    self.blocks.push(xml(r#"<w:p><w:pPr><w:spacing w:after="0" w:line="20" w:lineRule="exact"/></w:pPr><w:r><w:br w:type="column"/></w:r></w:p>"#.into()));
                    self.last_table = false
                }
                let mut col = 0.;
                let base = if ci > 0 { c.bounds.x0 } else { g.left };
                let width = widths.get(ci).copied().unwrap_or(g.width);
                for b in c.blocks.iter().filter(|b| floating(b).is_none()) {
                    let card = card_for(&cards, b);
                    let (h, y, want) = if let Some(k) = card {
                        if !emitted.insert(k.id) {
                            continue;
                        }
                        let want = (k.gap(b) - pad).max(0.) * budget.gaps;
                        pad = k.pad();
                        (
                            k.region.bounds.height() * budget.scale,
                            k.region.bounds.y1,
                            want,
                        )
                    } else {
                        let measured = (spacing(b) - pad).max(0.);
                        pad = 0.;
                        let surplus = if budget.pay && s.columns.len() == 1 {
                            surplus(b)
                        } else {
                            0.
                        };
                        (
                            height(b, g, budget.scale),
                            b.bounds().y1,
                            (measured * budget.gaps).min((measured - surplus).max(0.)),
                        )
                    };
                    let lead = s.bounds.y1 - y;
                    let want = want
                        + budget.lead
                        + if top && lead >= 24. {
                            lead * budget.scale
                        } else {
                            0.
                        };
                    top = false;
                    budget.lead = 0.;
                    let gap = want.min(budget.usable - consumed - col - h).max(0.);
                    let out = if let Some(k) = card {
                        k.save(p, self.need_break, gap, budget.scale)?
                    } else {
                        match b {
                            PageBlock::Text(t) => text::flow(
                                t,
                                text::Placement {
                                    base,
                                    width,
                                    page_break: self.need_break,
                                    gap,
                                    scale: budget.scale,
                                    index: p.index,
                                },
                                &mut self.numbering,
                                measure,
                            )?,
                            PageBlock::Table(t) => {
                                if self.need_break || self.last_table || gap >= 2. {
                                    self.blocks.push(spacer(gap, self.need_break))
                                }
                                let indent = (t.bounds.x0 - base)
                                    .max(0.)
                                    .min((g.width - t.col_widths_pt.iter().sum::<f64>()).max(0.));
                                table::save(
                                    t,
                                    budget.scale,
                                    indent,
                                    if h >= 0.93 * budget.usable { 12. } else { 0. },
                                    None,
                                    measure,
                                )?
                            }
                            PageBlock::Image(i) => {
                                if self.need_break {
                                    self.blocks.push(spacer(gap, true))
                                }
                                inline(
                                    i,
                                    g,
                                    p,
                                    if self.need_break { 0. } else { gap },
                                    budget.scale,
                                )
                            }
                        }
                    };
                    self.blocks.push(out);
                    self.last_table = matches!(b, PageBlock::Table(_));
                    self.need_break = false;
                    col += gap + h;
                }
                tallest = tallest.max(col);
            }
            consumed += tallest;
        }
        if self.need_break {
            self.page_break()
        } else if self.blocks.len() == start {
            self.open(Signature::single(p), g, false);
            self.blocks.push(spacer(0., false))
        }
        Ok(())
    }
    fn bookmarks(&mut self, pages: &[IrPage]) {
        let mut targets = HashSet::new();
        let mut collect = |t: &TextBlock| {
            for href in t
                .lines
                .iter()
                .flat_map(|l| &l.spans)
                .filter_map(|s| s.href.as_deref())
            {
                if let Some(n) = href
                    .strip_prefix("#_pdfpage")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    targets.insert(n);
                }
            }
        };
        for b in pages.iter().flat_map(|p| &p.blocks) {
            match b {
                PageBlock::Text(t) => collect(t),
                PageBlock::Table(t) => t
                    .rows
                    .iter()
                    .flatten()
                    .flat_map(|c| &c.blocks)
                    .for_each(&mut collect),
                _ => (),
            }
        }
        let mut end = self.blocks.len();
        if self.last_table {
            self.blocks.push(spacer(0., false))
        }
        for &(index, start) in self.starts.iter().rev() {
            let n = index.saturating_add(1);
            if targets.contains(&n) {
                let bookmark = json!([format!("_pdfpage{n}")]);
                if let Some(first) = self
                    .blocks
                    .get_mut(start..end)
                    .and_then(|r| r.iter_mut().find(|b| b["kind"] == "generated"))
                {
                    first["block"]["hiddenBookmarks"] = bookmark
                } else if start <= self.blocks.len() {
                    let mut holder = spacer(0., false);
                    holder["block"]["hiddenBookmarks"] = bookmark;
                    self.blocks.insert(start, holder)
                }
            }
            end = start;
        }
    }
}
fn note(f: &Footnote) -> V {
    let mut plain = Vec::new();
    let mut rich = Vec::new();
    for b in &f.blocks {
        let mut runs = text::runs(b, false);
        plain.push(runs.iter().map(|r| string(&r["text"])).collect::<String>());
        runs.retain(|r| r["noteRef"].is_null() && r["text"] != "");
        for run in &mut runs {
            if let Some(map) = run.as_object_mut() {
                map.retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "text"
                            | "bold"
                            | "italic"
                            | "underline"
                            | "strike"
                            | "color"
                            | "sizeHalfPoints"
                            | "fontAscii"
                            | "font"
                    )
                });
            }
        }
        rich.push(runs);
    }
    json!({"id":f.id,"text":plain.join("\n"),"richParas":rich})
}
fn dominant(pages: &[IrPage]) -> Option<&str> {
    let mut votes = HashMap::new();
    let mut total = 0;
    for p in pages.iter().filter(|p| !p.scanned && !p.degraded) {
        total += 1;
        if let Some(c) = p.background_color.as_deref().filter(|s| s.len() == 6)
            && let Ok(rgb) = u32::from_str_radix(c, 16)
        {
            let order = votes.len();
            votes.entry(c).or_insert((rgb, 0usize, order)).1 += 1;
        }
    }
    votes
        .iter()
        .filter_map(|(name, &(rgb, n, order))| {
            let count: usize = votes
                .values()
                .filter(|(other, _, _)| {
                    [0, 8, 16]
                        .into_iter()
                        .all(|s: u32| ((rgb >> s) & 255).abs_diff((other >> s) & 255) <= 18)
                })
                .map(|v| v.1)
                .sum();
            (count * 2 >= total).then_some(((count, n, std::cmp::Reverse(order)), *name))
        })
        .max_by_key(|v| v.0)
        .map(|v| v.1)
}
pub fn blocks(pages: &[IrPage], slots: &[FurnitureHf], measure: &Measure) -> Result<V> {
    if pages.len() > 10000 {
        return Err("PDF page limit exceeded".into());
    }
    let mut g = Geometry::new(pages);
    let mut hf = g.furniture(slots);
    let mut doc = Document {
        title: slots.iter().any(|s| !s.covers_first_page),
        ..Default::default()
    };
    for p in pages {
        doc.page(p, &g, measure)?
    }
    doc.bookmarks(pages);
    if let Some(sig) = doc.current {
        sig.apply(&mut g.section)
    }
    let mut out = json!({"section":g.section});
    out["blocks"] = V::Array(doc.blocks);
    if !slots.is_empty() {
        if doc.title {
            hf["titlePg"] = json!(true)
        }
        out["hf"] = hf;
    }
    if doc.has_sections {
        out["sectionStartType"] = json!(if doc.continuous {
            "continuous"
        } else {
            "nextPage"
        })
    }
    if let Some(nums) = doc.numbering.save() {
        out["numbering"] = nums
    }
    let notes: Vec<_> = pages.iter().flat_map(|p| &p.footnotes).map(note).collect();
    if !notes.is_empty() {
        out["footnotes"] = V::Array(notes)
    }
    if let Some(c) = dominant(pages) {
        out["pageColor"] = json!(c)
    }
    Ok(out)
}
pub mod fonts;

/// Word clips full-page images that exceed 22 inches in either dimension.
pub fn scan_size((w, h): (f64, f64)) -> (f64, f64) {
    let limit = 22. * 72.;
    let scale = 1f64.min(limit / w).min(limit / h);
    (w * scale, h * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bogus_grid_is_rejected_before_word_expands_it() {
        let t = TableBlock {
            rows: vec![vec![TableCell {
                grid_span: usize::MAX,
                ..Default::default()
            }]],
            ..Default::default()
        };
        let result = table::save(&t, 1., 0., 0., None, &|_, _, _, _, _| Ok(None));
        assert!(result.is_err());
    }
    #[test]
    fn missing_metrics_leave_the_whole_paragraph_untouched() -> Result<()> {
        let span = |text: &str| Span {
            text: text.into(),
            font_size: 10.,
            font_family: "Arial".into(),
            ..Default::default()
        };
        let mut b = TextBlock {
            lines: vec![Line {
                spans: vec![span("A"), span("B")],
                ..Default::default()
            }],
            ..Default::default()
        };
        fit(&mut b, 1., true, &|t, _, _, _, _| {
            Ok((t == "A").then_some(80.))
        })?;
        assert!(
            b.lines
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| s.font_size == 10. && s.char_spacing_pt.is_none())
        );
        Ok(())
    }
}
