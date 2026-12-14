//! One slide per page. Center mixed page sizes without stretching text or pictures.
use jscompat::{JsNum, math_round as round, random_uuid};
use pdf_analyzer::{geometry::Rect, ir::*, script::no_space};
use pptx_engine::{
    blank, deck, insert,
    types::{EmuRect, Slide},
};
use serde_json::{Value, json};

const EMU: f64 = 12700.;
struct Mapper {
    scale: f64,
    x: f64,
    y: f64,
    height: f64,
}
impl Mapper {
    fn len(&self, n: f64) -> f64 {
        round(n * self.scale * EMU)
    }
    fn rect(&self, b: Rect) -> EmuRect {
        EmuRect {
            x: JsNum(round((self.x + b.x0 * self.scale) * EMU)),
            y: JsNum(round((self.y + (self.height - b.y1) * self.scale) * EMU)),
            cx: JsNum(self.len(b.width()).max(1.)),
            cy: JsNum(self.len(b.height()).max(1.)),
        }
    }
}

// Consecutive spans merge only when every emitted style attribute agrees.
pub fn runs(b: &TextBlock, scale: f64, hard: bool) -> Vec<Value> {
    let mut runs: Vec<(String, Value)> = Vec::new();
    let mut prev: Option<&Line> = None;
    for line in &b.lines {
        if let Some(p) = prev {
            if hard || line.hard_break_before {
                if let Some((text, _)) = runs.last_mut() {
                    text.push('\n')
                } else {
                    runs.push(("\n".into(), json!({})))
                }
            } else if let Some((text, _)) = runs.last_mut() {
                if p.ends_with_hyphen {
                    if text.ends_with(['-', '\u{ad}', '\u{2010}']) {
                        text.pop();
                    }
                } else if p
                    .spans
                    .last()
                    .zip(line.spans.first())
                    .is_some_and(|(l, r)| !no_space(l.script) && !no_space(r.script))
                {
                    text.push(' ')
                }
            }
        }
        prev = Some(line);
        for s in line.spans.iter().filter(|s| !s.invisible) {
            let mut style =
                json!({"color":format!("#{}",if s.color.is_empty(){"000000"}else{&s.color})});
            for (key, on) in [
                ("bold", s.bold),
                ("italic", s.italic),
                ("underline", s.underline),
                ("strike", s.strike),
            ] {
                if on {
                    style[key] = json!(true)
                }
            }
            if s.font_size > 0. {
                style["fontSize"] = json!(s.font_size * scale)
            }
            if !s.font_family.is_empty() {
                style["fontFamily"] = json!(s.font_family)
            }
            if let Some(h) = s.highlight.as_ref().filter(|h| !h.is_empty()) {
                style["highlight"] = json!(format!("#{h}"))
            }
            if let Some(n) = s.char_spacing_pt.filter(|n| *n != 0.) {
                style["letterSpacing"] = json!(n * scale)
            }
            if let Some((text, _)) = runs.last_mut().filter(|(_, last)| *last == style) {
                text.push_str(&s.text)
            } else {
                runs.push((s.text.clone(), style))
            }
        }
    }
    runs.retain(|(t, _)| !t.is_empty());
    runs.into_iter()
        .map(|(text, mut s)| {
            s["text"] = Value::String(text);
            s
        })
        .collect()
}
pub fn paragraph(b: &TextBlock, scale: f64, hard: bool) -> Value {
    let mut runs = runs(b, scale, hard);
    if let (Some(l), Some(s)) = (&b.list, runs.first()) {
        let mut marker = s.clone();
        marker["text"] = json!(format!(
            "{} ",
            l.marker.trim_end_matches(jscompat::is_js_space)
        ));
        runs.insert(0, marker)
    }
    if let (Some(t), Some(s)) = (&b.toc_entry, runs.last()) {
        let mut toc = s.clone();
        toc["text"] = json!(format!("\t{}", t.page_number));
        runs.push(toc)
    }

    let mut p = json!({"runs":runs});
    if b.align != Alignment::Left {
        p["align"] = json!(b.align)
    }
    if b.direction == Direction::Rtl {
        p["rtl"] = json!(true);
        if b.align == Alignment::Left {
            p["align"] = json!("right")
        }
    }
    if !b.lines.is_empty() && b.bounds.height() > 0. {
        p["lineExact"] = json!(b.bounds.height() / b.lines.len() as f64 * scale)
    }
    p
}

pub fn table(
    b: &TableBlock,
    scale: f64,
    offset: EmuRect,
    len: impl Fn(f64) -> f64,
) -> Result<Value, String> {
    // Validate the whole grid before following a merge into later rows.
    let count = b
        .rows
        .iter()
        .flatten()
        .fold(0usize, |n, c| n.saturating_add(c.grid_span.max(1)));
    if count > 100_000 {
        return Err("PDF slide table exceeds cell limit".into());
    }
    let tops = b.row_tops();
    let heights: Vec<_> = tops
        .iter()
        .zip(tops.iter().copied().skip(1).chain([b.bounds.y0]))
        .map(|(a, z)| len((a - z).max(1.)))
        .collect();
    let widths: Vec<_> = b.col_widths_pt.iter().map(|&w| len(w)).collect();
    let mut rows = Vec::new();

    for (r, row) in b.rows.iter().enumerate() {
        let mut cells = Vec::new();
        for cell in row {
            let span = cell.grid_span.max(1);
            let merged = cell.v_merge.as_deref() == Some("continue");
            let mut spec = json!({});
            if merged {
                spec["vMerge"] = json!(true)
            } else {
                if span > 1 {
                    spec["gridSpan"] = json!(span)
                }
                if cell.v_merge.as_deref() == Some("restart") {
                    let n = b.v_merge_span(r, cells.len());
                    if n > 1 {
                        spec["rowSpan"] = json!(n)
                    }
                }
                if let Some(color) = &cell.fill {
                    spec["fillColor"] = json!(format!("#{color}"))
                }
                if let Some(a) = &cell.v_align {
                    spec["anchor"] = json!(if a == "center" { "ctr" } else { "b" })
                }
                let mut margins = json!({"l":0,"t":0,"r":0,"b":0});
                if let Some(ink) = cell.blocks.iter().map(|t| t.bounds).reduce(Rect::union) {
                    spec["paragraphs"] = Value::Array(
                        cell.blocks
                            .iter()
                            .map(|t| paragraph(t, scale, false))
                            .collect(),
                    );
                    let edge = cell.bounds;
                    let v = |n: f64| {
                        if cell.v_align.is_some() {
                            0.
                        } else {
                            len(n.max(0.))
                        }
                    };
                    margins = json!({"l":len((ink.x0-edge.x0).max(0.)),"r":len((edge.x1-ink.x1).max(0.)),"t":v(edge.y1-ink.y1),"b":v(ink.y0-edge.y0)});
                }
                spec["marginsEmu"] = margins;
            }
            cells.push(spec);
            cells.extend((1..span).map(|_| {
                if merged {
                    json!({"vMerge":true,"hMerge":true})
                } else {
                    json!({"hMerge":true})
                }
            }));
        }
        rows.push(cells);
    }
    let mut opts =
        json!({"offset":offset,"cells":rows,"colWidthsEmu":widths,"rowHeightsEmu":heights});
    let grid = b.confidence.is_none();
    if grid || b.separator_rule.is_some() {
        opts["border"] = json!({"color":format!("#{}",b.border_color.as_deref().unwrap_or("000000")),"widthEmu":len(if grid{0.75}else{1.}),"scope":if grid{"all"}else{"insideV"}});
    }
    Ok(opts)
}

struct Painter<'a> {
    deck: &'a mut deck::OpenedPptx,
    index: usize,
    media: &'a [&'a [u8]],
    now: f64,
    mapper: Mapper,
    remaining: &'a mut usize,
}
impl Painter<'_> {
    fn slide(&mut self) -> Result<&mut Slide, String> {
        self.deck
            .deck
            .slides
            .get_mut(self.index)
            .ok_or_else(|| "Missing slide".to_owned())
    }
    fn element(&mut self, value: Value) -> Result<(), String> {
        let options = serde_json::from_value(value).map_err(|e| format!("PDF shape: {e}"))?;
        let now = self.now;
        insert::add_element(self.slide()?, &options, &random_uuid(), now)?;
        Ok(())
    }
    fn image(
        &mut self,
        source: Option<usize>,
        data: &[u8],
        mime: &str,
        offset: EmuRect,
    ) -> Result<(), String> {
        let bytes = match source {
            Some(i) => *self.media.get(i).ok_or("Missing PDF media")?,
            None => data,
        };
        *self.remaining = self
            .remaining
            .checked_sub(bytes.len())
            .ok_or("PDF slide media limit exceeded")?;
        let options = insert::NewPictureOptions {
            bytes: bytes.to_vec(),
            ext: if mime == "image/jpeg" { "jpg" } else { "png" }.into(),
            offset,
            name: None,
            descr: None,
        };
        insert::add_picture(self.deck, self.index, &options, &random_uuid(), self.now)?;
        Ok(())
    }
    fn picture(&mut self, img: &ImageBlock) -> Result<(), String> {
        self.image(
            img.source,
            &img.data,
            &img.mime,
            self.mapper.rect(img.bounds),
        )
    }
    fn text(&mut self, b: &TextBlock) -> Result<(), String> {
        let r = b.bounds;
        if !b.lines.is_empty() {
            let mut offset = self.mapper.rect(r);
            let pad = round(4f64.max(r.width().max(1.) * self.mapper.scale * 0.04) * EMU);
            offset.x.0 -= match b.align {
                Alignment::Center => round(pad / 2.),
                Alignment::Right => pad,
                _ => 0.,
            };
            offset.cx.0 += pad;
            self.element(json!({"kind":"textbox","offset":offset,"paragraphs":[paragraph(b,self.mapper.scale,true)],"bodyPr":{"wrap":"none","anchor":"t","insetsEmu":{"l":0,"t":0,"r":0,"b":0}}}))?;
        }
        if let Some(rule) = &b.border {
            let rect = if rule.side == "left" {
                let x = r.x0 - rule.space_pt;
                Rect::new(x - rule.width_pt, r.y0, x, r.y1)
            } else {
                let x = r.x0 + rule.indent_left_pt.unwrap_or_default();
                let y = if rule.side == "top" {
                    r.y1 + rule.space_pt
                } else {
                    r.y0 - rule.space_pt
                };
                Rect::new(
                    x,
                    y - rule.width_pt / 2.,
                    (r.x1 - rule.indent_right_pt.unwrap_or_default()).max(x + 1.),
                    y + rule.width_pt / 2.,
                )
            };
            self.element(json!({"kind":"rect","offset":self.mapper.rect(rect),"fillColor":format!("#{}",rule.color)}))?;
        }
        Ok(())
    }
    fn paint(&mut self, page: &IrPage, full: EmuRect) -> Result<(), String> {
        if page.scanned || page.degraded {
            if let Some(r) = &page.render {
                self.image(r.source, &r.data, &r.mime, full)?
            }
            return Ok(());
        }
        if let Some(color) = &page.background_color {
            self.element(json!({"kind":"rect","offset":full,"fillColor":format!("#{color}")}))?;
        }
        if let Some(r) = &page.background_render {
            self.image(r.source, &r.data, &r.mime, full)?
        }
        enum Layer<'a> {
            Picture(&'a ImageBlock),
            Shape(&'a Fill, bool),
        }
        let behind = |img: &ImageBlock| img.float.as_ref().is_some_and(|f| f.wrap == "behind");
        let floats = page.blocks.iter().filter_map(|b| match b {
            PageBlock::Image(i) if behind(i) => Some(i),
            _ => None,
        });
        let mut layers = Vec::new();
        for img in page
            .background_panels
            .iter()
            .chain(&page.decor_images)
            .chain(floats)
        {
            layers.push((img.z.unwrap_or_default(), 0, Layer::Picture(img)));
        }
        if let Some(shapes) = &page.shapes {
            for (fills, curved) in [(&shapes.fills, false), (&shapes.curved_fills, true)] {
                for fill in fills {
                    layers.push((
                        fill.z.unwrap_or_default(),
                        fill.sequence.unwrap_or_default(),
                        Layer::Shape(fill, curved),
                    ))
                }
            }
        }
        layers.sort_by_key(|(z, seq, _)| (*z, *seq));
        for (_, _, layer) in layers {
            match layer {
                Layer::Picture(img) => self.picture(img)?,
                Layer::Shape(fill, curved) => {
                    let kind = if curved {
                        fill.geometry.as_deref().unwrap_or("roundRect")
                    } else {
                        "rect"
                    };
                    let alpha = fill.alpha.map(|a| format!("{a:02x}")).unwrap_or_default();
                    let mut shape = json!({"kind":kind,"offset":self.mapper.rect(fill.bounds),"fillColor":format!("#{}{alpha}",fill.color)});
                    if let ("roundRect", Some(radius)) = (kind, fill.corner_radius_pt) {
                        let short = fill.bounds.width().min(fill.bounds.height()).max(1.);
                        shape["adjustments"] =
                            json!({"adj":round((radius/short*100000.).min(50000.))});
                    }
                    self.element(shape)?;
                }
            }
        }
        for block in &page.blocks {
            match block {
                PageBlock::Image(img) => {
                    if !behind(img) {
                        self.picture(img)?
                    }
                }
                PageBlock::Table(t) => {
                    let m = &self.mapper;
                    let opts =
                        serde_json::from_value(table(t, m.scale, m.rect(t.bounds), |n| m.len(n))?)
                            .map_err(|e| e.to_string())?;
                    let xml = insert::build_table_grid_xml(self.slide()?, &opts, &random_uuid());
                    deck::append_raw_elements(self.deck, self.index, &[xml])?;
                }
                PageBlock::Text(t) => self.text(t)?,
            }
        }
        for note in &page.footnotes {
            for t in &note.blocks {
                self.text(t)?
            }
        }
        Ok(())
    }
}
pub fn rebuild(pages: &[IrPage], media: &[&[u8]], now: f64) -> Result<Vec<u8>, String> {
    if pages.len() > 4096 {
        return Err("PDF slide limit exceeded".into());
    }
    let mut opened = deck::open_pptx(&blank::create_blank_pptx(now)?)?;
    let (w, h) = pages
        .first()
        .map_or((720., 540.), |p| (p.width_pt, p.height_pt));
    let full = EmuRect {
        x: JsNum(0.),
        y: JsNum(0.),
        cx: JsNum(round(w * EMU)),
        cy: JsNum(round(h * EMU)),
    };
    deck::set_slide_size(&mut opened, full.cx.0, full.cy.0)?;
    for i in 1..pages.len() {
        deck::insert_blank_slide(&mut opened, (i - 1) as f64)?;
    }
    let mut remaining = 128usize << 20;
    for (index, page) in pages.iter().enumerate() {
        let scale = (w / page.width_pt.max(1.)).min(h / page.height_pt.max(1.));
        let mapper = Mapper {
            scale,
            x: (w - page.width_pt * scale) / 2.,
            y: (h - page.height_pt * scale) / 2.,
            height: page.height_pt,
        };
        Painter {
            deck: &mut opened,
            index,
            media,
            now,
            mapper,
            remaining: &mut remaining,
        }
        .paint(page, full)?;
    }
    deck::save_pptx(&mut opened)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_following_merge_is_rejected_before_expansion() {
        let b = TableBlock {
            rows: vec![
                vec![TableCell {
                    v_merge: Some("restart".into()),
                    ..Default::default()
                }],
                vec![
                    TableCell {
                        grid_span: usize::MAX,
                        ..Default::default()
                    },
                    TableCell::default(),
                ],
            ],
            ..Default::default()
        };
        let rect = EmuRect {
            x: JsNum(0.),
            y: JsNum(0.),
            cx: JsNum(1.),
            cy: JsNum(1.),
        };
        assert!(table(&b, 1., rect, |v| v).is_err());
    }
}
