use super::*;

pub(super) struct CellLayout {
    pub height: i64,
    pub margins: i64,
    pub align: &'static str,
    pub over: i64,
}
struct Cell<'a> {
    r: usize,
    c: usize,
    rs: usize,
    cs: usize,
    width: i64,
    height: i64,
    margin: Option<&'a XNode>,
    border: String,
    line: f64,
    layout: CellLayout,
    xml: String,
}

fn border(n: &XNode) -> (String, f64) {
    if n.tag().is_empty() {
        return (String::new(), 0.);
    }
    let mut xml = "<w:tcBorders>".to_owned();
    let mut line = 0_f64;
    for side in ["top", "left", "bottom", "right"] {
        let b = n.child(&format!("hh:{side}Border"));
        let kind = match b.a("type") {
            "" | "NONE" => {
                xml += &format!(r#"<w:{side} w:val="nil"/>"#);
                continue;
            }
            "DASH" | "LONG_DASH" => "dashed",
            "DOT" | "CIRCLE" => "dotted",
            "DASH_DOT" => "dotDash",
            "DASH_DOT_DOT" => "dotDotDash",
            "DOUBLE_SLIM" => "double",
            "SLIM_THICK" => "thinThickSmallGap",
            "THICK_SLIM" => "thickThinSmallGap",
            "SLIM_THICK_SLIM" => "thinThickThinSmallGap",
            "WAVE" => "wave",
            "DOUBLE_WAVE" => "doubleWave",
            "THICK_3D" | "3D" => "threeDEmboss",
            "THICK_3D_REVERS" | "3D_REVERS" => "threeDEngrave",
            _ => "single",
        };
        let mm = jscompat::parse_float(b.attr("width").unwrap_or("0.1"));
        let total = if mm.is_finite() && mm > 0. {
            round(mm * 72. / 25.4 * 8.).clamp(2, 96)
        } else {
            4
        };
        let strokes = if kind == "double" || kind.ends_with("SmallGap") {
            3.
        } else {
            1.
        };
        let sz = round(total as f64 / strokes).max(2);
        if matches!(side, "top" | "bottom") {
            line = line.max(sz as f64 * strokes * 2.5)
        }
        let color = header::color(b.a("color")).unwrap_or_else(|| "000000".into());
        xml += &format!(r#"<w:{side} w:val="{kind}" w:sz="{sz}" w:space="0" w:color="{color}"/>"#)
    }
    xml += "</w:tcBorders>";
    if let Some(brush) = n.descendants("hc:winBrush").first()
        && let Some(fill) = header::color(brush.a("faceColor"))
    {
        xml += &format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#);
    }
    (xml, line)
}
fn margins(n: &XNode, kind: &str) -> String {
    if n.tag().is_empty() {
        return String::new();
    }
    let mut s = format!("<w:{kind}>");
    for side in ["top", "left", "bottom", "right"] {
        s += &format!(r#"<w:{side} w:w="{}" w:type="dxa"/>"#, tw(n.n(side)))
    }
    s + &format!("</w:{kind}>")
}

// Resolve grid boundaries from the narrowest cells first. Equal tallies
// choose the first declared position, as with an insertion-ordered Map.
fn widths(cells: &[Cell<'_>], cols: usize, width: i64) -> Vec<i64> {
    let mut x = vec![None; cols + 1];
    x[0] = Some(0);
    if width > 0 {
        x[cols] = Some(width)
    }
    for span in 1..=cells.iter().map(|c| c.cs).max().unwrap_or(0) {
        for _ in 0..=cols {
            let mut votes = vec![HashMap::<i64, (usize, usize)>::new(); cols + 1];
            for (i, cell) in cells.iter().enumerate() {
                if cell.cs > span || cell.width <= 0 {
                    continue;
                }
                let (a, b) = (cell.c, cell.c + cell.cs);
                let (k, v) = match (x[a], x[b]) {
                    (Some(l), None) => (b, l + cell.width),
                    (None, Some(r)) => (a, r - cell.width),
                    _ => continue,
                };
                votes[k].entry(v).or_insert((0, usize::MAX - i)).0 += 1;
            }
            let mut changed = false;
            for (i, v) in votes.iter().enumerate() {
                if let Some((&best, _)) = v.iter().max_by_key(|(_, score)| *score) {
                    x[i] = Some(best);
                    changed = true
                }
            }
            if !changed {
                break;
            }
        }
    }
    x[cols].get_or_insert(48000);
    let mut prev = 0.;
    let mut result = vec![];
    for i in 1..=cols {
        let (offset, next) = x[i..]
            .iter()
            .enumerate()
            .find_map(|(j, x)| x.map(|n| (j, n)))
            .unwrap_or((0, 48000));
        let width = (next as f64 - prev) / (offset + 1) as f64;
        result.push(tw(round(width).max(1)).max(1));
        prev += width;
    }
    result
}

impl Context<'_> {
    pub(super) fn table(
        &mut self,
        t: &XNode,
        p: &XNode,
        f: &V,
        last: bool,
    ) -> Result<String, String> {
        if self.depth >= 8 {
            self.dropped("deep-nested-tables");
            return Ok("<w:p/>".into());
        }
        self.depth += 1;
        let mut rows = t.n("rowCnt").clamp(1, 4096) as usize;
        let mut cols = t.n("colCnt").clamp(1, 63) as usize;
        let default = t.child("hp:inMargin");
        let mut cells = vec![];
        let mut outside = 0;
        for (index, row) in t.find_children("hp:tr").enumerate() {
            for tc in row.find_children("hp:tc") {
                let addr = tc.child("hp:cellAddr");
                let span = tc.child("hp:cellSpan");
                let sz = tc.child("hp:cellSz");
                let margin = tc
                    .find_child("hp:cellMargin")
                    .filter(|_| tc.a("hasMargin") == "1");
                let m = margin.unwrap_or(default);
                let margins = m.n("top") + m.n("bottom");
                let align = match tc.child("hp:subList").a("vertAlign") {
                    "CENTER" => "center",
                    "BOTTOM" => "bottom",
                    _ => "top",
                };
                let outer = self.cell.replace(CellLayout {
                    height: sz.n("height") - margins,
                    margins,
                    align,
                    over: 0,
                });
                let mut blocks = self.sublist(tc, true)?;
                let layout = self.cell.take().ok_or(BAD)?;
                self.cell = outer;
                let (r, c) = (addr.num("rowAddr", index as i64), addr.n("colAddr"));
                if !(0..4096).contains(&r) || !(0..63).contains(&c) {
                    outside += 1;
                    continue;
                }
                let (rs, cs) = (
                    span.n("rowSpan").clamp(1, 4096 - r) as usize,
                    span.n("colSpan").clamp(1, 63 - c) as usize,
                );
                self.slots = self.slots.checked_sub(rs * cs).ok_or(LIMIT)?;
                let (r, c) = (r as usize, c as usize);
                rows = rows.max(r + rs);
                cols = cols.max(c + cs);
                if blocks.last().is_none_or(|s| s.starts_with("<w:tbl>")) {
                    blocks.push("<w:p/>".into())
                }
                let (border, line) = border(
                    self.header
                        .borders
                        .get(tc.a("borderFillIDRef"))
                        .copied()
                        .unwrap_or(&EMPTY),
                );
                cells.push(Cell {
                    r,
                    c,
                    rs,
                    cs,
                    width: sz.n("width"),
                    height: sz.n("height"),
                    border,
                    line,
                    layout,
                    margin,
                    xml: blocks.concat(),
                })
            }
        }
        for _ in 0..outside {
            self.dropped("table-cells-out-of-range")
        }
        let widths = widths(&cells, cols, t.child("hp:sz").n("width"));
        let width = widths.iter().sum();
        self.charge(rows * cols * 80)?;
        let mut grid = vec![vec![None; cols]; rows];
        let mut heights = vec![(0_i64, 0_i64, 0_i64, 0_i64, 0_f64); rows];
        for cell in &cells {
            for row in grid.iter_mut().skip(cell.r).take(cell.rs) {
                for slot in row.iter_mut().skip(cell.c).take(cell.cs) {
                    slot.get_or_insert(cell);
                }
            }
            let (h, over, top, bottom, line) = &mut heights[cell.r];
            if cell.rs == 1 {
                if cell.height > 0 && (*h == 0 || cell.height < *h) {
                    *h = cell.height
                }
                *over = (*over).max(cell.layout.over);
            }
            let m = cell.margin.unwrap_or(default);
            *top = (*top).max(tw(m.n("top")));
            *bottom = (*bottom).max(tw(m.n("bottom")));
            *line = line.max(cell.line)
        }
        let inset = grid[0][0]
            .and_then(|cell| cell.margin)
            .or_else(|| t.find_child("hp:inMargin"))
            .map_or(108, |m| tw(m.n("left")));
        let (placement, marker) = placement(t, p, f, last, width, inset);
        let mar = margins(default, "tblCellMar");
        let mut xml = format!(
            r#"{marker}<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/>{placement}<w:tblLayout w:type="fixed"/>{mar}<w:tblLook w:val="0000"/></w:tblPr><w:tblGrid>"#
        );
        for w in &widths {
            xml += &format!(r#"<w:gridCol w:w="{w}"/>"#)
        }
        xml += "</w:tblGrid>";
        let available = if self.section.is_null() {
            13606
        } else {
            val(&self.section["pageHeight"])
                - val(&self.section["marginTop"])
                - val(&self.section["marginBottom"])
        };
        let whole =
            self.depth == 1 && !marker.is_empty() && tw(t.child("hp:sz").n("height")) <= available;
        for (r, row) in grid.iter().enumerate() {
            let (declared, over, top, bottom, line) = heights[r];
            let h = declared.max(over);
            let content = round((tw(h) - top - bottom) as f64 - line).max(1);
            let mut props = String::new();
            if h > 0 && content <= available {
                props += &format!(r#"<w:trHeight w:val="{content}" w:hRule="atLeast"/>"#)
            }
            if whole {
                props += "<w:cantSplit/>"
            }
            xml += "<w:tr>";
            if !props.is_empty() {
                xml += &format!("<w:trPr>{props}</w:trPr>")
            }
            for (c, slot) in row.iter().enumerate() {
                let keep = whole && r + 1 < rows && c == 0;
                let mut text = "<w:p/>";
                if let Some(cell) = slot {
                    if c != cell.c {
                        continue;
                    }
                    let width = widths[c..c + cell.cs].iter().sum::<i64>();
                    xml += &format!(r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>"#);
                    if cell.cs > 1 {
                        xml += &format!(r#"<w:gridSpan w:val="{}"/>"#, cell.cs)
                    }
                    if cell.rs > 1 {
                        xml += if r == cell.r {
                            r#"<w:vMerge w:val="restart"/>"#
                        } else {
                            "<w:vMerge/>"
                        }
                    }
                    xml += &cell.border;
                    if let Some(m) = cell.margin {
                        xml += &margins(m, "tcMar")
                    }
                    xml += &format!(r#"<w:vAlign w:val="{}"/></w:tcPr>"#, cell.layout.align);
                    if cell.r == r {
                        text = &cell.xml
                    }
                } else {
                    xml += &format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/></w:tcPr>"#,
                        widths[c]
                    )
                }
                if keep {
                    xml += &keep_next(text)
                } else {
                    xml += text
                }
                xml += "</w:tc>";
            }
            xml += "</w:tr>";
            if xml.len() > 64 * MIB {
                return Err(LIMIT.into());
            }
        }
        self.depth -= 1;
        Ok(xml + "</w:tbl>")
    }
}
fn keep_next(xml: &str) -> String {
    let Some(i) = ["<w:p>", "<w:p/>"].iter().filter_map(|k| xml.find(k)).min() else {
        return xml.into();
    };
    let rest = &xml[i..];
    if rest.starts_with("<w:p/>") {
        return xml.replacen("<w:p/>", "<w:p><w:pPr><w:keepNext/></w:pPr></w:p>", 1);
    }
    if rest.starts_with("<w:p><w:pPr>") {
        if rest
            .split("</w:pPr>")
            .next()
            .is_some_and(|s| s.contains("<w:keepNext"))
        {
            return xml.into();
        }
        return xml.replacen("<w:p><w:pPr>", "<w:p><w:pPr><w:keepNext/>", 1);
    }
    xml.replacen("<w:p>", "<w:p><w:pPr><w:keepNext/></w:pPr>", 1)
}
fn lines(p: &XNode) -> impl Iterator<Item = &XNode> {
    p.child("hp:linesegarray").find_children("hp:lineseg")
}
fn own_line<'a>(p: &'a XNode, obj: &XNode) -> Option<&'a XNode> {
    let mut it = lines(p);
    let line = it.next()?;
    let m = obj.child("hp:outMargin");
    (it.next().is_none()
        && (line.n("vertsize") - obj.child("hp:sz").n("height") - m.n("top") - m.n("bottom")).abs()
            <= 2)
        .then_some(line)
}
pub(super) fn box_gaps(p: &XNode, n: &XNode) -> Option<(i64, i64)> {
    let line = own_line(p, n)?;
    let d = n.child("hp:drawText");
    let mut top = i64::MAX;
    let mut bottom = i64::MIN;
    for seg in d.child("hp:subList").find_children("hp:p").flat_map(lines) {
        let y = seg.n("vertpos");
        top = top.min(y);
        bottom = bottom.max(y + seg.n("vertsize") + seg.n("spacing"))
    }
    if bottom <= top {
        return None;
    }
    let before = n.child("hp:outMargin").n("top") + d.child("hp:textMargin").n("top");
    Some((
        tw(before),
        tw(line.n("vertsize") + line.n("spacing") - before - (bottom - top)),
    ))
}
fn placement(t: &XNode, p: &XNode, f: &V, last: bool, width: i64, inset: i64) -> (String, String) {
    let pos = t.child("hp:pos");
    let jc = |a: &str| format!(r#"<w:jc w:val="{a}"/>"#);
    let indent = |n: i64| {
        if n == 0 {
            String::new()
        } else {
            format!(r#"<w:tblInd w:w="{n}" w:type="dxa"/>"#)
        }
    };
    if pos.a("treatAsChar") != "1" {
        let offset = tw(pos.n("horzOffset"));
        return (
            match (pos.a("horzRelTo"), pos.a("horzAlign")) {
                ("PAGE", _) => String::new(),
                (_, "CENTER") => jc("center"),
                (_, "RIGHT") => jc("right"),
                _ if (1..20000).contains(&offset) => indent(offset),
                _ => String::new(),
            },
            String::new(),
        );
    }
    let mut tables = 0;
    let alone = p.children().iter().all(|n| match n.tag() {
        "" | "hp:linesegarray" => true,
        "hp:run" => n.children().iter().all(|c| match c.tag() {
            "hp:tbl" => {
                tables += 1;
                true
            }
            "hp:t" => c
                .children()
                .iter()
                .all(|s| matches!(s.tag(), "" | "hp:nbSpace")),
            "" | "hp:ctrl" | "hp:secPr" => true,
            _ => false,
        }),
        _ => false,
    }) && tables == 1;
    let m = t.child("hp:outMargin");
    let start = val(&f["indentLeft"])
        .saturating_add(if alone { val(&f["indentFirstLine"]) } else { 0 })
        .clamp(-1_000_000_000_000_000, 1_000_000_000_000_000);
    let end = val(&f["indentRight"]);
    let saved = lines(p).next().map_or(0, |s| tw(s.n("horzsize")));
    let room = saved - start - end;
    let gap = if alone && !last {
        own_line(p, t).map_or(0, |s| s.n("spacing"))
    } else {
        0
    };
    let top = tw(m.n("top"))
        + if alone && f["pageBreakBefore"] != true {
            val(&f["spaceBefore"])
        } else {
            0
        };
    let bottom = tw(m.n("bottom") + gap)
        + if alone && !last {
            val(&f["spaceAfter"])
        } else {
            0
        };
    let (left, right) = (tw(m.n("left")), tw(m.n("right")));
    let slack = room - width - left - right;
    let align = f["align"].as_str().unwrap_or_default();
    let place = match align {
        "center" if start == 0 && end == 0 && left == right && (saved <= 0 || slack >= 0) => {
            jc("center")
        }
        "center" | "right" if saved <= 0 => jc(align),
        _ => indent(
            start
                + left
                + inset
                + match align {
                    "center" => round(slack.max(0) as f64 / 2.),
                    "right" => slack.max(0),
                    _ => 0,
                },
        ),
    };
    (place, format!("<!--gap:{top}:{bottom}-->"))
}
pub(super) fn gap(n: i64) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{}" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/><w:szCs w:val="2"/></w:rPr></w:pPr></w:p>"#,
        n.max(2)
    )
}
fn space(xml: &mut String, side: &str, n: i64) -> bool {
    if !xml.starts_with("<w:p>") {
        return false;
    }
    let Some((pr, _)) = xml.split_once("</w:pPr>") else {
        return false;
    };
    let Some((_, rest)) = pr
        .split("<w:rPr>")
        .next()
        .and_then(|s| s.split_once("<w:spacing "))
    else {
        return false;
    };
    let Some((attr, _)) = rest.split_once("/>") else {
        return false;
    };
    let current = |key: &str| {
        attr.split_once(&format!("w:{key}=\""))
            .and_then(|(_, s)| s.split('"').next()?.parse::<i64>().ok())
    };
    let old = current(side);
    if old.is_none() && side == "after" {
        return false;
    }
    let value = old.unwrap_or(0) + n;
    let mut updated = attr.to_owned();
    if value < 0
        && !xml.contains("<w:r>")
        && attr.contains("w:lineRule=\"exact\"")
        && let Some(line) = current("line")
    {
        updated = updated.replace(
            &format!("w:line=\"{line}\""),
            &format!("w:line=\"{}\"", (line + value).max(2)),
        )
    }
    let next = format!("w:{side}=\"{}\"", value.max(0));
    updated = if let Some(old) = old {
        updated.replace(&format!("w:{side}=\"{old}\""), &next)
    } else {
        format!("{next} {updated}")
    };
    *xml = xml.replacen(
        &format!("<w:spacing {attr}/>"),
        &format!("<w:spacing {updated}/>"),
        1,
    );
    true
}
pub(super) fn settle(blocks: Vec<String>, cell: bool) -> Vec<String> {
    let mut out = vec![];
    let mut pending: Option<i64> = None;
    for mut block in blocks {
        if let Some((mark, xml)) = block
            .strip_prefix("<!--gap:")
            .and_then(|s| s.split_once("-->"))
            && let Some((top, bottom)) = mark.split_once(':')
        {
            let top = top.parse().unwrap_or(0);
            if let Some(n) = pending {
                out.push(gap(n.max(0) + top))
            } else if top > 0 && !out.last_mut().is_some_and(|s| space(s, "after", top)) {
                out.push(gap(top))
            }
            pending = bottom.parse().ok();
            out.push(xml.to_owned());
            continue;
        }
        if let Some(n) = pending.take()
            && !space(&mut block, "before", n)
            && (n > 0 || block.starts_with("<w:tbl>"))
        {
            out.push(gap(n))
        }
        out.push(block)
    }
    if cell && let Some(n) = pending {
        out.push(gap(n))
    }
    out
}
