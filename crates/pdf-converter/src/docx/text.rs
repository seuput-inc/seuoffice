use super::*;
use crate::escape_xml as esc;

pub fn highlight(hex: &str) -> Option<&'static str> {
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    let colors: [(&str, u32); 16] = [
        ("black", 0),
        ("blue", 255),
        ("cyan", 65535),
        ("green", 65280),
        ("magenta", 0xff00ff),
        ("red", 0xff0000),
        ("yellow", 0xffff00),
        ("white", 0xffffff),
        ("darkBlue", 139),
        ("darkCyan", 0x008b8b),
        ("darkGreen", 0x006400),
        ("darkMagenta", 0x8b008b),
        ("darkRed", 0x8b0000),
        ("darkYellow", 0x808000),
        ("darkGray", 0x808080),
        ("lightGray", 0xc0c0c0),
    ];
    colors
        .into_iter()
        .min_by_key(|(_, n)| {
            [0, 8, 16]
                .into_iter()
                .map(|k: u32| ((rgb >> k) & 255).abs_diff((n >> k) & 255).pow(2))
                .sum::<u32>()
        })
        .map(|p| p.0)
        .filter(|s| *s != "white")
}

fn span_width(s: &Span, text: &str, size: f64, measure: &Measure) -> Result<Option<f64>> {
    if east_asian(s.script) {
        let ems: f64 = text
            .chars()
            .map(|c| match c as u32 {
                0x2015
                | 0x1100..=0x115f
                | 0x2e80..=0x9fff
                | 0xa000..=0xa4cf
                | 0xac00..=0xd7a3
                | 0xf900..=0xfaff
                | 0xfe30..=0xfe4f
                | 0xff00..=0xff60
                | 0xffe0..=0xffe6
                | 0x20000..=0x3fffd => 1.,
                _ => 0.5,
            })
            .sum();
        return Ok(Some(ems * size));
    }
    let width = |family: &str| measure(text, family, size, s.bold, s.italic);
    if s.script == Script::Arabic {
        for family in [
            s.font_family.as_str(),
            "Geeza Pro",
            "Arial",
            "Times New Roman",
        ] {
            if !family.is_empty()
                && let Some(n) = width(family)?
            {
                return Ok(Some(n * 0.75));
            }
        }
        return Ok(None);
    }
    if s.font_family.is_empty() {
        Ok(width("Arial")?.map(|n| n * 0.95))
    } else {
        width(&s.font_family)
    }
}
pub(super) fn max_font(b: &TextBlock) -> f64 {
    b.lines
        .iter()
        .flat_map(|l| &l.spans)
        .map(|s| s.font_size)
        .fold(0., f64::max)
}
pub fn fit(b: &mut TextBlock, available: f64, strict: bool, measure: &Measure) -> Result<()> {
    if available <= 0.
        || b.lines.is_empty()
        || b.toc_entry.is_some()
        || b.list.is_some()
        || b.card_id.is_some()
        || b.lines.iter().flat_map(|l| &l.spans).any(|s| {
            s.note_ref.is_none()
                && !s.invisible
                // A malformed run cannot give a reliable shrink floor for the rest of the paragraph.
                && (s.font_size <= 0. || !s.font_size.is_finite() || matches!(s.script, Script::Hebrew | Script::Thai) || s.text.contains('\t'))
        })
    {
        return Ok(());
    }
    let size = max_font(b).max(1.);
    let cap = 0.05 * size;
    let floor = (0.85 * size).max(6.);
    for step in 0..=3 {
        let target = size - step as f64 * 0.5;
        let scale = target / size;
        let mut spacing = 0f64;
        for (i, line) in b.lines.iter().enumerate() {
            let mut width = 0.;
            let mut count = 0;
            for (j, s) in line.spans.iter().enumerate() {
                if s.note_ref.is_some() || s.invisible {
                    continue;
                }
                let t = if j + 1 == line.spans.len() {
                    s.text.trim_end_matches(' ')
                } else {
                    &s.text
                };
                if t.is_empty() {
                    continue;
                }
                let Some(w) = span_width(s, t, s.font_size * scale, measure)? else {
                    return Ok(());
                };
                let cps = t.chars().count();
                width += w * s.char_scale.unwrap_or(1.)
                    + s.char_spacing_pt.unwrap_or_default() * cps as f64;
                count += cps;
            }
            if count == 0 {
                return Ok(());
            }
            let limit = (available
                - if i == 0 {
                    b.first_line_indent_pt.max(0.)
                } else {
                    0.
                })
                * if strict { 0.99 } else { 0.998 };
            if width > limit + 0.25 {
                spacing = spacing.min((limit - width) / count as f64)
            }
        }
        if spacing < -cap - 0.05 && step < 3 && target - 0.5 >= floor {
            continue;
        }
        spacing = (spacing.max(-cap) * 20.).floor() / 20.;
        for s in b
            .lines
            .iter_mut()
            .flat_map(|l| &mut l.spans)
            .filter(|s| s.note_ref.is_none())
        {
            if step > 0 {
                s.font_size = (s.font_size * scale).max(floor)
            }
            if spacing < -0.01 {
                *s.char_spacing_pt.get_or_insert(0.) += spacing
            }
        }
        break;
    }
    Ok(())
}

fn style(s: &Span) -> V {
    if let Some(id) = &s.note_ref {
        return json!({"noteRef":{"kind":"footnote","id":id}});
    }
    let mut v = json!({});
    for (k, on) in [
        ("bold", s.bold),
        ("italic", s.italic),
        ("underline", s.underline),
        ("strike", s.strike),
        ("vanish", s.invisible),
        ("vanishOwn", s.invisible),
    ] {
        if on {
            v[k] = json!(true)
        }
    }
    if let Some(h) = s.highlight.as_deref().and_then(highlight) {
        v["highlight"] = json!(h)
    }
    if !s.color.is_empty() && s.color != "000000" {
        v["color"] = json!(s.color)
    }
    let half = round(s.font_size * 2.);
    if (1.0..=3276.).contains(&half) {
        v["sizeHalfPoints"] = json!(half)
    }
    if !s.font_family.is_empty() {
        v[if east_asian(s.script) {
            "font"
        } else {
            "fontAscii"
        }] = json!(s.font_family)
    }
    if s.direction == Direction::Rtl {
        v["rtl"] = json!(true);
        v["fontCs"] = json!(if !s.font_family.is_empty() {
            &s.font_family
        } else if s.script == Script::Hebrew {
            "David"
        } else {
            "Traditional Arabic"
        });
    }
    if let Some(n) = s.char_spacing_pt {
        v["charSpacingTwips"] = json!(tw(n))
    }
    if let Some(n) = s.char_scale.map(|x| round(x * 100.)).filter(|x| *x != 100.) {
        v["charScalePct"] = json!(n)
    }
    if let Some(h) = &s.href {
        v["link"] = json!({"href":h})
    }
    v
}
pub(super) fn runs(b: &TextBlock, marker: bool) -> Vec<V> {
    let mut out: Vec<(String, V)> = Vec::new();
    let mut prev: Option<&Line> = None;
    for line in &b.lines {
        if let Some(p) = prev {
            if line.hard_break_before {
                if let Some((text, _)) = out.last_mut().filter(|(_, v)| v["noteRef"].is_null()) {
                    text.push('\n')
                } else {
                    out.push(("\n".into(), json!({})))
                }
            } else if let Some((text, _)) = out.last_mut() {
                if p.ends_with_hyphen {
                    if text.ends_with(['-', '\u{ad}', '\u{2010}']) {
                        text.pop();
                    }
                } else if p
                    .spans
                    .last()
                    .zip(line.spans.first())
                    .is_some_and(|(a, z)| !no_space(a.script) && !no_space(z.script))
                {
                    text.push(' ')
                }
            }
        }
        for s in &line.spans {
            let attrs = style(s);
            if let Some((text, _)) = out
                .last_mut()
                .filter(|(_, old)| s.note_ref.is_none() && *old == attrs)
            {
                text.push_str(&s.text)
            } else {
                out.push((s.text.clone(), attrs))
            }
        }
        prev = Some(line)
    }
    if marker && let (Some(list), Some((_, v))) = (&b.list, out.first()) {
        out.insert(
            0,
            (
                format!("{} ", list.marker.trim_end_matches(is_js_space)),
                v.clone(),
            ),
        )
    }
    out.into_iter()
        .map(|(text, mut v)| {
            v["text"] = V::String(text);
            v
        })
        .collect()
}

pub(super) fn native(b: &TextBlock) -> usize {
    b.lines
        .len()
        .min(b.stitched_from_line.unwrap_or(usize::MAX))
}
pub(super) fn pitch(b: &TextBlock, scale: f64) -> f64 {
    let n = native(b);
    let h = tw(b.bounds.height() / n.max(1) as f64).max(40.);
    let h = if n <= 1 {
        h.max(tw(b
            .lines
            .iter()
            .take(n)
            .flat_map(|l| &l.spans)
            .map(|s| s.font_size)
            .fold(1., f64::max)
            * 1.16))
    } else {
        h
    };
    if scale < 1. {
        round(h * scale).max(20.)
    } else {
        h
    }
}
pub(super) fn format(b: &TextBlock, scale: f64) -> V {
    let mut f = json!({"lineRule":"exact","lineRawTwips":pitch(b,scale),"spaceAfter":0});
    if b.direction == Direction::Rtl {
        f["bidi"] = json!(true);
        if b.align != Alignment::Right {
            f["align"] = json!(b.align)
        }
    } else {
        if b.align != Alignment::Left {
            f["align"] = json!(b.align)
        }
        if b.first_line_indent_pt > 0. {
            f["indentFirstLine"] = json!(tw(b.first_line_indent_pt))
        }
    }
    f
}
#[derive(Default)]
pub(super) struct Numbering {
    ids: HashMap<(usize, usize), String>,
    defs: Vec<V>,
    restarts: Vec<V>,
}
impl Numbering {
    fn id(&mut self, page: usize, list: &ListInfo) -> String {
        if list.kind == "bullet" {
            return "1".into();
        }
        let key = (page, list.sequence_id.unwrap_or_default());
        if let Some(id) = self.ids.get(&key) {
            return id.clone();
        }
        let id = (100 + self.ids.len()).to_string();
        self.ids.insert(key, id.clone());
        let start = |i: usize| {
            if i == list.level {
                list.start.unwrap_or(1)
            } else {
                1
            }
        };
        if let Some(style @ ("multi" | "paren" | "parens")) = list.style.as_deref() {
            let levels:Vec<_>=(0..5).map(|i|{
 let n=i+1;
 let (left,hanging,number,label)=if style=="multi"{(720,720,list.start_values.as_ref().and_then(|a|a.get(i)).copied().unwrap_or(1),(1..=n).map(|k|format!("%{k}.")).collect::<String>())}
 else{(720*n,360,start(i),if i!=list.level{format!("%{n}.")}else if style=="paren"{format!("%{n})")}else{format!("(%{n})")})};
 json!({"numFmt":"decimal","lvlText":label,"indentLeft":left,"hanging":hanging,"start":number})
 }).collect();
            self.defs
                .push(json!({"numId":id,"kind":"ordered","levels":levels}));
        } else {
            let starts: serde_json::Map<_, _> =
                (0..5).map(|i| (i.to_string(), json!(start(i)))).collect();
            self.restarts
                .push(json!({"numId":id,"abstractNumId":"1","startOverrides":starts}));
        }
        id
    }
    pub(super) fn save(self) -> Option<V> {
        if self.ids.is_empty() {
            return None;
        }
        let mut v = json!({});
        if !self.defs.is_empty() {
            v["newDefs"] = V::Array(self.defs)
        }
        if !self.restarts.is_empty() {
            v["restartNums"] = V::Array(self.restarts)
        }
        Some(v)
    }
}

fn props(r: &V) -> String {
    let mut p = String::new();
    if let Some(font) = r["fontAscii"].as_str() {
        let f = esc(font);
        p += &format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}"/>"#)
    }
    if let Some(font) = r["font"].as_str() {
        p += &format!(r#"<w:rFonts w:eastAsia="{}"/>"#, esc(font))
    }
    if r["bold"] == true {
        p += "<w:b/>"
    }
    if r["italic"] == true {
        p += "<w:i/>"
    }
    if let Some(c) = r["color"].as_str() {
        p += &format!(r#"<w:color w:val="{}"/>"#, esc(c))
    }
    if let Some(n) = r["sizeHalfPoints"].as_f64() {
        p += &format!(r#"<w:sz w:val="{n}"/><w:szCs w:val="{n}"/>"#)
    }
    if p.is_empty() {
        p
    } else {
        format!("<w:rPr>{p}</w:rPr>")
    }
}
fn raw(r: &V, t: &str) -> String {
    format!(
        r#"<w:r>{}<w:t xml:space="preserve">{}</w:t></w:r>"#,
        props(r),
        esc(t)
    )
}
fn leader(b: &TextBlock) -> Option<&'static str> {
    let [l] = &b.lines[..] else { return None };
    if b.list.is_some()
        || b.border.is_some()
        || b.direction == Direction::Rtl
        || l.spans.iter().any(|s| s.note_ref.is_some())
    {
        return None;
    }
    let mut chars = l
        .spans
        .iter()
        .flat_map(|s| s.text.chars())
        .filter(|c| !is_js_space(*c));
    let c = chars.next()?;
    if chars.clone().count() < 7 || !chars.all(|x| x == c) {
        return None;
    }
    match c {
        '.' | '…' | '‥' => Some("dot"),
        '·' => Some("middleDot"),
        '_' => Some("underscore"),
        _ => None,
    }
}
pub(super) struct Placement {
    pub base: f64,
    pub width: f64,
    pub page_break: bool,
    pub gap: f64,
    pub scale: f64,
    pub index: usize,
}
fn tabbed(b: &TextBlock, pos: &Placement) -> Option<V> {
    let indent = (b.bounds.x0 - pos.base).max(0.);
    let mut tab = (tw(indent) + 36.).max(tw(b.bounds.x1 - pos.base));
    let mut pr = String::from("<w:pPr>");
    let (style_name, body) = if let Some(toc) = &b.toc_entry {
        tab = tab.min(tw(pos.width));
        pr += &format!(r#"<w:pStyle w:val="TOC{}"/>"#, toc.level.min(9));
        let rs = runs(b, false);
        let mut body: String = rs.iter().map(|r| raw(r, string(&r["text"]))).collect();
        body += "<w:r><w:tab/></w:r>";
        body += &raw(rs.last().unwrap_or(&V::Null), &toc.page_number);
        if let Some(anchor) = rs
            .iter()
            .find_map(|r| string(&r["link"]["href"]).strip_prefix('#'))
            .filter(|s| !s.is_empty())
        {
            body = format!(
                r#"<w:hyperlink w:anchor="{}">{body}</w:hyperlink>"#,
                esc(anchor)
            );
        }
        ("dot", body)
    } else {
        (
            leader(b)?,
            format!(
                "<w:r>{}<w:tab/></w:r>",
                props(&style(b.lines.first()?.spans.first()?))
            ),
        )
    };
    if pos.page_break {
        pr += "<w:pageBreakBefore/>"
    }
    pr += &format!(
        r#"<w:tabs><w:tab w:val="right" w:leader="{style_name}" w:pos="{tab}"/></w:tabs><w:spacing w:before="{}" w:after="0" w:line="{}" w:lineRule="exact"/>"#,
        tw(pos.gap),
        pitch(b, pos.scale)
    );
    if indent >= 1. {
        pr += &format!(r#"<w:ind w:left="{}"/>"#, tw(indent))
    }
    Some(xml(format!("<w:p>{pr}</w:pPr>{body}</w:p>")))
}
fn border(f: &mut V, b: &DecorBorder, gap: f64) {
    f["borders"] = json!(match b.side.as_str() {
        "top" => "t",
        "left" => "l",
        _ => "b",
    });
    f["borderStyle"] =
        json!({"color":b.color,"szEighths":round(b.width_pt*8.).max(2.),"spacePt":gap});
}
pub(super) fn canvas(b: &TextBlock, page: &IrPage) -> V {
    let mut f = format(b, 1.);
    let w = b.bounds.width().max(1.);
    let pad = (w * 0.04).max(4.);
    let x = b.bounds.x0
        - match b.align {
            Alignment::Center => pad / 2.,
            Alignment::Right => pad,
            _ => 0.,
        };
    f["frame"] = json!({"wTwips":tw(w+pad),"xTwips":tw(x),"yTwips":tw(page.height_pt-b.bounds.y1)});
    if let Some(rule) = &b.border {
        border(&mut f, rule, rule.space_pt);
        if b.lines.is_empty() {
            f["lineRawTwips"] = json!(20)
        }
    }
    json!({"kind":"generated","block":{"type":"paragraph","runs":runs(b,true),"format":f}})
}
pub(super) fn flow(
    b: &TextBlock,
    pos: Placement,
    numbering: &mut Numbering,
    measure: &Measure,
) -> Result<V> {
    if let Some(v) = tabbed(b, &pos) {
        return Ok(v);
    }
    let mut block = b.clone();
    fit(
        &mut block,
        pos.width,
        b.lines.iter().any(|l| l.hard_break_before),
        measure,
    )?;
    let b = &block;
    let mut f = format(b, pos.scale);
    if pos.page_break {
        f["pageBreakBefore"] = json!(true)
    }
    let mut gap = pos.gap;
    if let Some(rule) = &b.border {
        if rule.side == "left" {
            border(&mut f, rule, rule.space_pt)
        } else {
            let space = if pos.page_break && rule.side == "top" {
                0.
            } else {
                rule.space_pt.min(gap - rule.width_pt - 1.).max(0.)
            };
            border(&mut f, rule, space);
            gap = (gap - space - rule.width_pt - 1.).max(0.);
            if b.lines.is_empty() {
                f["lineRawTwips"] = json!(20);
                gap = (gap - (1. + rule.width_pt - b.bounds.height()).max(0.)).max(0.)
            }
            for (key, n) in [
                ("indentRight", rule.indent_right_pt),
                ("indentLeft", rule.indent_left_pt),
            ] {
                if let Some(v) = n.filter(|v| *v > 0.) {
                    f[key] = json!(tw(v))
                }
            }
        }
    }
    if gap > 0. {
        f["spaceBefore"] = json!(tw(gap))
    }
    let mut block = json!({"type":"paragraph","runs":runs(b,false)});
    if let Some(list) = &b.list {
        block["type"] = json!("listItem");
        block["list"] =
            json!({"kind":list.kind,"numId":numbering.id(pos.index,list),"ilvl":list.level});
        if let Some(map) = f.as_object_mut() {
            map.remove("indentFirstLine");
        }
    }
    block["format"] = f;
    Ok(json!({"kind":"generated","block":block}))
}

#[cfg(test)]
mod xml_tests {
    use super::*;

    #[test]
    fn toc_runs_preserve_xml_space_but_remove_invalid_characters() {
        let xml = raw(&serde_json::json!({"font":"A\u{0}B"}), "1\u{c}\t&2\u{fffe}");
        assert!(xml.contains(r#"w:eastAsia="AB""#));
        assert!(xml.contains("1\t&amp;2</w:t>"));
    }
}
