use super::*;
use docx_engine::{
    block_passes::keeps_hangul_kana_single,
    generate::paragraph::{GenerateContext, generate_paragraph_xml},
    model::MapEntries,
    save::save::section_write::apply_section_settings,
};

fn generate_runs(runs: Vec<V>, format: &V) -> Result<String, String> {
    let block = decode(json!({"type":"paragraph","runs":runs,"format":format}))?;
    generate_paragraph_xml(
        &block,
        &mut GenerateContext {
            heading_style_ids: &MapEntries(vec![]),
            list_paragraph_style_id: None,
            allocate_hyperlink_rel: &mut |_| String::new(),
            allocate_bookmark_id: None,
            allocate_revision_id: None,
            part: None,
        },
    )
}
fn paragraph_props(xml: &mut String, props: &str) {
    if props.is_empty() {
        return;
    }
    if let Some(i) = xml.find("</w:pPr>") {
        xml.insert_str(i, props)
    } else {
        *xml = xml.replacen("<w:p>", &format!("<w:p><w:pPr>{props}</w:pPr>"), 1)
    }
}
enum Segment {
    Text(V, String),
    Pic(image::Drawing),
}
struct Paragraph {
    format: V,
    percent: i64,
    flags: String,
    segments: Vec<Segment>,
    mark: i64,
    emitted: bool,
    table: bool,
}
impl Paragraph {
    fn text(&mut self, s: &str, shape: &V) -> Result<(), String> {
        for (i, text) in s.split('\u{2005}').enumerate() {
            if self.segments.len() >= 16384 {
                return Err(LIMIT.into());
            }
            if i > 0 {
                self.run("\u{2002}", shape, true)
            }
            if !text.is_empty() {
                self.run(text, shape, false)
            }
        }
        Ok(())
    }
    fn run(&mut self, s: &str, shape: &V, fixed: bool) {
        let mut run = shape.clone();
        let spacing = val(&run["spacingPct"]) as f64 / 100.;
        if let Some(obj) = run.as_object_mut() {
            obj.remove("spacingPct");
        }
        let size = val(&run["sizeHalfPoints"]) as f64;
        if fixed {
            let ratio = run["charScalePct"].as_f64().unwrap_or(100.) / 100.;
            run["charSpacingTwips"] = json!(round(
                10. * if size > 0. { size } else { 20. } * ratio * (0.25 * (1. + spacing) - 0.5)
            ));
        } else if spacing != 0. && size > 0. {
            let single = keeps_hangul_kana_single(run["eastAsiaFont"].as_str())
                && s.chars().all(
                    |c| matches!(c as u32,0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af),
                );
            run["charSpacingTwips"] =
                json!(round(spacing * size * 10. / if single { 1. } else { 2. }));
        }
        if let Some(Segment::Text(prev, t)) = self.segments.last_mut()
            && prev == &run
        {
            t.push_str(s)
        } else {
            self.segments.push(Segment::Text(run, s.into()))
        }
    }
    fn flush(
        &mut self,
        force: bool,
        last: bool,
        ctx: &mut Context<'_>,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        if self.segments.is_empty() && !force {
            return Ok(());
        }
        let mut f = self.format.clone();
        if self.emitted
            && let Some(obj) = f.as_object_mut()
        {
            obj.remove("pageBreakBefore");
        }
        let over = matches!(self.segments.as_slice(),[Segment::Pic(pic)] if pic.over);
        if self.percent > 0 {
            let mut largest = if self.mark > 0 { self.mark } else { 20 };
            let mut picture = false;
            for s in &self.segments {
                match s {
                    Segment::Text(r, _) => largest = largest.max(val(&r["sizeHalfPoints"])),
                    Segment::Pic(p) => picture |= !p.floating && !over,
                }
            }
            f["lineRule"] = json!(if picture { "atLeast" } else { "exact" });
            f["lineRawTwips"] = json!(round(largest as f64 * 10. * (self.percent as f64 / 100.)));
        }
        if last && !self.table {
            f["spaceAfter"] = json!(0)
        }
        let mut xml = generate_runs(vec![], &f)?;
        if let Some(i) = [
            "snapToGrid",
            "spacing",
            "ind",
            "contextualSpacing",
            "jc",
            "textAlignment",
            "outlineLvl",
            "rPr",
        ]
        .iter()
        .filter_map(|tag| xml.find(&format!("<w:{tag}")))
        .min()
        {
            xml.insert_str(i, &self.flags)
        } else {
            paragraph_props(&mut xml, &self.flags)
        }
        if self.mark > 0 {
            paragraph_props(
                &mut xml,
                &format!(
                    r#"<w:rPr><w:sz w:val="{0}"/><w:szCs w:val="{0}"/></w:rPr>"#,
                    self.mark
                ),
            )
        }
        let textless = self
            .segments
            .iter()
            .all(|s| !matches!(s,Segment::Text(_,s) if !s.trim().is_empty()));
        let mut runs = vec![];
        let mut inner = String::new();
        let flush = |runs: &mut Vec<V>, inner: &mut String| -> Result<(), String> {
            if !runs.is_empty() {
                let s = generate_runs(std::mem::take(runs), &json!({}))?;
                inner.push_str(
                    s.strip_prefix("<w:p>")
                        .and_then(|s| s.strip_suffix("</w:p>"))
                        .ok_or(BAD)?,
                );
            }
            Ok(())
        };
        for segment in self.segments.drain(..) {
            match segment {
                Segment::Text(mut run, s) => {
                    run["text"] = V::String(s);
                    runs.push(run)
                }
                Segment::Pic(pic) => {
                    flush(&mut runs, &mut inner)?;
                    inner += &pic.layout(&f, ctx.cell.as_ref(), over, textless)
                }
            }
        }
        flush(&mut runs, &mut inner)?;
        if let Some(i) = xml.rfind("</w:p>") {
            xml.insert_str(i, &inner)
        }
        ctx.charge(xml.len())?;
        out.push(xml);
        self.emitted = true;
        Ok(())
    }
}

impl Context<'_> {
    pub(super) fn write_section(
        &mut self,
        sec: &XNode,
        body: &mut Vec<String>,
    ) -> Result<(), String> {
        if !body.is_empty() {
            while body.len() > 1
                && body.last().is_some_and(|s| {
                    s.starts_with("<w:p>")
                        && ![
                            "<w:t ",
                            "<w:t>",
                            "<w:drawing",
                            "<w:br",
                            "<w:tab/>",
                            "<w:pageBreakBefore/>",
                        ]
                        .iter()
                        .any(|n| s.contains(n))
                })
            {
                body.pop();
            }
            if !self.section.is_null() {
                let base = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="0" w:right="0" w:bottom="0" w:left="0" w:header="0" w:footer="0" w:gutter="0"/></w:sectPr>"#;
                let props = apply_section_settings(base, &decode(self.section.clone())?)?;
                if !body
                    .last()
                    .is_some_and(|s| s.starts_with("<w:p>") && !s.contains("<w:sectPr"))
                {
                    body.push(table::gap(20))
                }
                if let Some(last) = body.last_mut() {
                    paragraph_props(last, &props)
                }
            }
            self.hf.first_done = true;
        }
        let mut blocks = vec![];
        for p in sec.find_children("hp:p") {
            if let Some(line) = p.child("hp:linesegarray").find_child("hp:lineseg") {
                let y = line.n("vertpos");
                if p.a("pageBreak") == "1" || y < self.hf.y.unwrap_or(-1) {
                    self.hf.first_done = true
                }
                self.hf.y = Some(y);
            }
            blocks.extend(self.paragraph(p, false)?)
        }
        body.extend(table::settle(blocks, false));
        Ok(())
    }
    fn sheet(&mut self, n: &XNode) {
        if let Some(id) = n.attr("outlineShapeIDRef") {
            self.outline = id.into()
        }
        let Some(page) = n.find_child("hp:pagePr") else {
            return;
        };
        let (mut w, mut h) = (tw(page.num("width", 59528)), tw(page.num("height", 84188)));
        if page.a("landscape") == "NARROWLY" && w < h {
            std::mem::swap(&mut w, &mut h)
        }
        let m = |k: &str| tw(page.child("hp:margin").n(k));
        // Word measures the body margin from the sheet edge, including the
        // header and footer bands. Hangul gives each band its own height.
        self.section = json!({
            "pageWidth": w, "pageHeight": h,
            "orientation": if w>h { "landscape" } else { "portrait" },
            "marginTop": m("top")+m("header"),
            "marginBottom": m("bottom")+m("footer"),
            "marginLeft": m("left")+m("gutter"),
            "marginRight": m("right"),
            "headerDist": m("top"), "footerDist": m("bottom"),
            "pageBorder": false, "columns": 1
        });
    }
    pub(super) fn sublist(&mut self, n: &XNode, cell: bool) -> Result<Vec<String>, String> {
        let mut paras = n.child("hp:subList").find_children("hp:p").peekable();
        let mut blocks = vec![];
        while let Some(p) = paras.next() {
            blocks.extend(self.paragraph(p, cell && paras.peek().is_none())?)
        }
        Ok(table::settle(blocks, cell))
    }
    fn paragraph(&mut self, p: &XNode, last: bool) -> Result<Vec<String>, String> {
        let shape = self
            .header
            .paras
            .get(p.a("paraPrIDRef"))
            .copied()
            .unwrap_or(&EMPTY);
        let (mut format, percent, flags, heading) = header::shape(shape);
        if p.a("pageBreak") == "1" {
            format["pageBreakBefore"] = json!(true)
        }
        let kind = heading.a("type");
        let mut head = None;
        if matches!(kind, "OUTLINE" | "NUMBER" | "BULLET") {
            head = self.header.next(
                kind,
                if kind == "OUTLINE" {
                    &self.outline
                } else {
                    heading.a("idRef")
                },
                heading.n("level"),
            );
            self.dropped(if head.is_some() {
                "auto-numbering-static"
            } else {
                "auto-numbering"
            })
        }
        let mut para = Paragraph {
            format,
            percent,
            flags,
            segments: vec![],
            mark: 0,
            emitted: false,
            table: false,
        };
        let mut out = vec![];
        let mut trailing = vec![];
        let mut had_box = false;
        for run in p.find_children("hp:run") {
            let shape = self
                .header
                .chars
                .get(run.a("charPrIDRef"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let size = val(&shape["sizeHalfPoints"]);
            if size > 0 {
                para.mark = size
            }
            for n in run.children() {
                match n.tag() {
                    "hp:t" => {
                        let mut text = String::new();
                        for c in n.children() {
                            if let XNode::Text(s) = c {
                                text += s;
                                continue;
                            }
                            match c.tag() {
                                "hp:tab" => text.push('\t'),
                                "hp:lineBreak" => text.push('\n'),
                                "hp:fwSpace" => text.push('\u{2005}'),
                                "hp:nbSpace" => text.push('\u{a0}'),
                                "hp:hyphen" => text.push('-'),
                                "hp:titleMark" | "hp:markpenBegin" | "hp:markpenEnd" => (),
                                _ => self.dropped("inline-markers"),
                            }
                        }
                        if !text.is_empty()
                            && let Some(h) = head.take()
                        {
                            let title = h["text"].as_str().unwrap_or_default();
                            para.text(&format!("{title}\u{2002}"), &shape)?;
                            if h["autoIndent"] == true && val(&para.format["indentFirstLine"]) == 0
                            {
                                let em = if size > 0 { size } else { 20 } as f64 * 10.;
                                let width: f64 = title
                                    .chars()
                                    .map(|c| {
                                        if ('\u{1100}'..='\u{ffff}').contains(&c) {
                                            em
                                        } else {
                                            em / 2.
                                        }
                                    })
                                    .sum();
                                let gap = val(&h["textOffset"]["value"]) as f64 / 100.
                                    * if h["textOffset"]["percent"] == true {
                                        em
                                    } else {
                                        20.
                                    };
                                let width = round(width + gap);
                                para.format["indentLeft"] =
                                    json!(val(&para.format["indentLeft"]).saturating_add(width));
                                para.format["indentFirstLine"] = json!(width.saturating_neg());
                            }
                        }
                        para.text(&text, &shape)?
                    }
                    "hp:secPr" => self.sheet(n),
                    "hp:ctrl" => self.controls(n)?,
                    "hp:tbl" => {
                        para.flush(false, false, self, &mut out)?;
                        let cap = n.child("hp:caption");
                        let mut blocks = self.sublist(cap, false)?;
                        if cap.a("side") == "TOP" {
                            out.append(&mut blocks)
                        }
                        out.push(self.table(n, p, &para.format, last)?);
                        out.extend(blocks);
                        para.table = true;
                        para.emitted = true
                    }
                    "hp:pic" => {
                        if let Some(pic) = self.picture(n, false)? {
                            para.segments.push(Segment::Pic(pic))
                        }
                    }
                    "hp:container" | "hp:rect" | "hp:ellipse" | "hp:polygon" | "hp:curve"
                    | "hp:arc" | "hp:line" | "hp:connectLine" => {
                        let before = trailing.len();
                        self.shape_content(n, &mut para, &mut trailing)?;
                        if trailing.len() > before && n.child("hp:pos").a("treatAsChar") == "1" {
                            had_box = true;
                            if let Some((top, bottom)) = table::box_gaps(p, n) {
                                if bottom > 0 {
                                    trailing.push(table::gap(bottom))
                                }
                                if top > 0 {
                                    trailing.insert(before, table::gap(top))
                                }
                            }
                        }
                    }
                    "hp:equation" => self.dropped("equations"),
                    "hp:ole" => self.dropped("ole-objects"),
                    "hp:textart" => self.dropped("shapes"),
                    _ => (),
                }
            }
        }
        para.flush(!para.emitted && !had_box, last, self, &mut out)?;
        out.extend(trailing);
        Ok(out)
    }
    fn shape_content(
        &mut self,
        n: &XNode,
        para: &mut Paragraph,
        trailing: &mut Vec<String>,
    ) -> Result<(), String> {
        if n.tag() == "hp:container" {
            for c in n.children() {
                if c.tag() == "hp:pic" {
                    if let Some(pic) = self.picture(c, true)? {
                        para.segments.push(Segment::Pic(pic))
                    }
                } else if !c.tag().is_empty() {
                    self.shape_content(c, para, trailing)?
                }
            }
        } else if let Some(sub) = n.child("hp:drawText").find_child("hp:subList") {
            self.dropped("textboxes-flattened");
            for p in sub.find_children("hp:p") {
                trailing.extend(self.paragraph(p, false)?)
            }
        } else if !matches!(n.tag(), "hp:offset" | "hp:orgSz" | "hp:curSz" | "hp:flip") {
            self.dropped("shapes")
        }
        Ok(())
    }
}
