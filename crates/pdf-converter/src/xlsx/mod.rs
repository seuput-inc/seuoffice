//! Map each PDF page or run of continuation tables to an editable worksheet.
mod numbers;
mod split;
mod styles;
mod workbook;
use jscompat::{is_js_space, math_round, trim};
pub use numbers::parse;
use pdf_analyzer::{geometry::Rect, ir::*};
use serde_json::{Value, json};
pub use split::split;
use std::collections::{BTreeMap, HashMap};
use styles::Styles;
pub use workbook::{normalize, worksheet};

const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
pub fn width(pt: f64) -> f64 {
    ((pt * (4. / 3.) - 5.) / 7.).max(2.)
}
pub fn flatten(b: &TextBlock) -> String {
    let mut text = String::new();
    for (i, line) in b.lines.iter().enumerate() {
        if i > 0 {
            text.push('\n')
        }
        for span in &line.spans {
            if !span.invisible {
                text += &span.text
            }
        }
    }
    if !text.is_empty() {
        if let Some(l) = &b.list {
            text = format!("{} {text}", l.marker.trim_end_matches(is_js_space))
        }
        if let Some(t) = &b.toc_entry {
            text += &format!("\t{}", t.page_number)
        }
    }
    text
}
fn dominant(blocks: &[TextBlock]) -> Option<Value> {
    let mut weights: HashMap<String, (usize, usize, Value)> = HashMap::new();
    for s in blocks
        .iter()
        .flat_map(|b| &b.lines)
        .flat_map(|l| &l.spans)
        .filter(|s| !s.invisible && !s.text.is_empty())
    {
        let mut f = json!({});
        if s.bold {
            f["bold"] = json!(true)
        }
        if s.italic {
            f["italic"] = json!(true)
        }
        if !s.color.is_empty() && s.color != "000000" {
            f["color"] = json!(s.color)
        }
        if s.font_size > 0. {
            f["sizePt"] = json!(math_round(s.font_size * 2.) / 2.)
        }
        if !s.font_family.is_empty() {
            f["name"] = json!(s.font_family)
        }
        let order = weights.len();
        weights.entry(f.to_string()).or_insert((0, order, f)).0 += s.text.encode_utf16().count()
    }
    weights
        .into_values()
        .max_by_key(|(n, i, _)| (*n, std::cmp::Reverse(*i)))
        .map(|(_, _, v)| v)
}
fn text(cell: &TableCell) -> String {
    cell.blocks
        .iter()
        .map(flatten)
        .collect::<Vec<_>>()
        .join("\n")
}
fn header(t: &TableBlock) -> Vec<String> {
    t.rows
        .first()
        .into_iter()
        .flatten()
        .map(|c| {
            text(c)
                .split(is_js_space)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}
fn continues(a: &TableBlock, b: &TableBlock) -> bool {
    if a.col_widths_pt.len() != b.col_widths_pt.len()
        || (a.bounds.x0 - b.bounds.x0).abs() > 2.
        || (a.bounds.x1 - b.bounds.x1).abs() > 2.
        || a.col_widths_pt
            .iter()
            .zip(&b.col_widths_pt)
            .any(|(x, y)| (x - y).abs() > 2.)
    {
        return false;
    }
    let h = header(a);
    h.iter().filter(|s| !s.is_empty()).count() >= 2 && h == header(b)
}
fn tables(page: &IrPage) -> impl DoubleEndedIterator<Item = &TableBlock> {
    page.blocks.iter().filter_map(|b| {
        if let PageBlock::Table(t) = b {
            Some(t)
        } else {
            None
        }
    })
}
pub fn groups(pages: &[IrPage]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![];
    let mut prev = None;
    for (i, p) in pages.iter().enumerate() {
        let ok = !p.scanned && !p.degraded;
        if ok
            && let Some(group) = out.last_mut()
            && prev
                .zip(tables(p).next())
                .is_some_and(|(a, b)| continues(a, b))
        {
            group.push(i)
        } else {
            out.push(vec![i])
        }
        prev = if ok { tables(p).next_back() } else { None };
    }
    out
}
fn bounds(t: &TableBlock) -> Vec<f64> {
    let mut x = t.bounds.x0;
    let mut xs = vec![x];
    for w in &t.col_widths_pt {
        x += w;
        xs.push(x)
    }
    xs
}
fn slot(xs: &[f64], x: f64) -> usize {
    let n = xs.partition_point(|v| *v < x);
    if n == 0 {
        return 0;
    }
    match xs.get(n - 1).zip(xs.get(n)) {
        Some((a, b)) if b - x < x - a => n,
        _ => n - 1,
    }
}
fn base_style(t: &TableBlock, c: &TableCell, start: usize, end: usize) -> Value {
    let mut style = json!({});
    if let Some(fill) = &c.fill {
        style["fill"] = json!(fill)
    }
    let color = t.border_color.as_deref().unwrap_or("000000");
    if t.confidence.is_none() {
        let edges = c.soft_edges.clone().unwrap_or_default();
        let mut border = json!({});
        for (key, soft) in [
            ("top", edges.top),
            ("right", edges.right),
            ("bottom", edges.bottom),
            ("left", edges.left),
        ] {
            if !soft {
                border[key] = json!(color)
            }
        }
        style["border"] = border;
    } else if t.separator_rule.is_some() {
        if start > 0 {
            style["border"]["left"] = json!(color)
        }
        if end < t.col_widths_pt.len() {
            style["border"]["right"] = json!(color)
        }
    }
    style
}

#[derive(Default)]
struct Sheet {
    row: usize,
    slots: Vec<f64>,
    cells: Vec<Value>,
    merges: Vec<String>,
    widths: Vec<Option<f64>>,
    heights: BTreeMap<usize, f64>,
}
impl Sheet {
    fn emit(
        &mut self,
        styles: &mut Styles,
        col: usize,
        mut style: Value,
        blocks: &[TextBlock],
        s: String,
    ) {
        let mut value = parse(&s);
        if let Some(font) = dominant(blocks) {
            style["font"] = font
        }
        if s.contains('\n') {
            style["align"]["wrapText"] = json!(true)
        }
        if let Some(fmt) = value.as_object_mut().and_then(|v| v.remove("numFmt")) {
            if fmt != "General" {
                style["numFmt"] = fmt
            }
        } else if style
            .get("align")
            .is_some_and(|a| a.get("vertical").is_some())
            && let Some(b) = blocks.first()
            && matches!(b.align, Alignment::Center | Alignment::Right)
        {
            style["align"]["horizontal"] = json!(b.align)
        }
        let mut cell = json!({"row":self.row,"col":col,"styleId":styles.id(&style)});
        if !s.is_empty() {
            cell["value"] = value
        }
        self.cells.push(cell)
    }
    fn prose(&mut self, styles: &mut Styles, b: &TextBlock) {
        let s = flatten(b);
        if !trim(&s).is_empty() {
            self.emit(
                styles,
                slot(&self.slots, b.bounds.x0),
                json!({}),
                std::slice::from_ref(b),
                s,
            );
            self.row += 1;
        }
    }
    fn table(
        &mut self,
        styles: &mut Styles,
        t: &TableBlock,
        anchor: &[f64],
        continuation: bool,
    ) -> Result<(), String> {
        let columns: Vec<_> = anchor.iter().map(|&x| slot(&self.slots, x)).collect();
        for (&col, &w) in columns.iter().zip(&t.col_widths_pt) {
            if col >= 16384 {
                continue;
            }
            if self.widths.len() <= col {
                self.widths.resize(col + 1, None)
            }
            if let Some(v) = self.widths.get_mut(col)
                && w > 0.
            {
                *v = Some(v.unwrap_or(0.).max(width(w)))
            }
        }
        if t.rows.iter().flatten().any(|c| c.grid_span > 16384) {
            return Err("Invalid spreadsheet column span".into());
        }
        let tops = t.row_tops();
        for (r, row) in t.rows.iter().enumerate().skip(usize::from(continuation)) {
            if let Some(top) = tops.get(r) {
                self.heights.insert(
                    self.row,
                    (top - tops.get(r + 1).copied().unwrap_or(t.bounds.y0)).clamp(1., 409.),
                );
            }
            let mut start = 0usize;
            for c in row {
                let end = start
                    .checked_add(c.grid_span.max(1))
                    .ok_or("Invalid column")?;
                let base = base_style(t, c, start, end);
                let first = columns.get(start).copied().unwrap_or_default();
                let last = columns
                    .get(end)
                    .copied()
                    .unwrap_or_default()
                    .saturating_sub(1)
                    .max(first);
                let mut covered = first;
                if c.v_merge.as_deref() != Some("continue") {
                    let rows = if c.v_merge.as_deref() == Some("restart") {
                        t.v_merge_span(r, start)
                    } else {
                        1
                    };
                    if first != last || rows > 1 {
                        self.merges.push(format!(
                            "{}:{}",
                            workbook::address(self.row, first),
                            workbook::address(self.row + rows - 1, last)
                        ))
                    }
                    let mut style = base.clone();
                    style["align"] = json!({"vertical":c.v_align.as_deref().unwrap_or("top")});
                    self.emit(styles, first, style, &c.blocks, text(c));
                    covered += 1;
                }
                if self
                    .cells
                    .len()
                    .saturating_add((last + 1).saturating_sub(covered))
                    > 200_000
                {
                    return Err("Expanded PDF worksheet exceeds limit".into());
                }
                if covered <= last {
                    let id = styles.id(&base);
                    for col in covered..=last {
                        self.cells
                            .push(json!({"row":self.row,"col":col,"styleId":id}))
                    }
                }
                start = end;
            }
            self.row += 1;
        }
        Ok(())
    }
}

fn group(pages: &[IrPage], styles: &mut Styles) -> Result<Value, String> {
    let Some(first) = pages.first() else {
        return Ok(json!({"name":"Page 1","cells":[]}));
    };
    let number = first.index.saturating_add(1);
    let name = if pages.len() == 1 {
        format!("Page {number}")
    } else {
        format!(
            "Pages {number}-{}",
            pages.last().unwrap_or(first).index.saturating_add(1)
        )
    };
    if first.scanned || first.degraded {
        let kind = if first.scanned {
            "scanned page".into()
        } else {
            format!(
                "degraded page ({})",
                first.degraded_reason.as_deref().unwrap_or("unknown")
            )
        };
        return Ok(
            json!({"name":name,"cells":[{"row":0,"col":0,"styleId":0,"value":{"kind":"text","text":format!("Page {number}: {kind} — not convertible to cells")}}]}),
        );
    }
    // All pages in a continuing run use the first table's column boundaries.
    let mut sheet = Sheet::default();
    let mut anchors: Vec<Vec<f64>> = vec![];
    for (i, p) in pages.iter().enumerate() {
        let mut continuation = i > 0;
        for b in &p.blocks {
            match b {
                PageBlock::Image(_) => {}
                PageBlock::Text(t) => sheet.slots.push(t.bounds.x0),
                PageBlock::Table(t) => {
                    let xs = if continuation {
                        anchors.last().cloned().ok_or("Missing anchor")?
                    } else {
                        bounds(t)
                    };
                    continuation = false;
                    sheet.slots.extend_from_slice(&xs);
                    anchors.push(xs);
                }
            }
        }
        sheet.slots.extend(
            p.footnotes
                .iter()
                .flat_map(|n| &n.blocks)
                .map(|b| b.bounds.x0),
        );
    }
    sheet.slots.sort_by(f64::total_cmp);
    sheet.slots.dedup_by(|a, b| *a - *b <= 1.5);
    let mut anchors = anchors.into_iter();
    let mut adjacent = false;
    for (i, p) in pages.iter().enumerate() {
        let mut continuation = i > 0;
        for b in &p.blocks {
            match b {
                PageBlock::Image(_) => {}
                PageBlock::Table(t) => {
                    if adjacent && !continuation {
                        sheet.row += 1
                    }
                    let xs = anchors.next().ok_or("Missing table bounds")?;
                    sheet.table(styles, &split(t.clone())?, &xs, continuation)?;
                    continuation = false;
                    adjacent = true;
                }
                PageBlock::Text(t) => {
                    sheet.prose(styles, t);
                    adjacent = false;
                }
            }
        }
        for b in p.footnotes.iter().flat_map(|n| &n.blocks) {
            sheet.prose(styles, b)
        }
    }
    let mut result = json!({"name":name});
    result["cells"] = Value::Array(sheet.cells);
    if !sheet.widths.is_empty() {
        result["colWidths"] = json!(sheet.widths)
    }
    if !sheet.heights.is_empty() {
        result["rowHeightsPt"] = json!(sheet.heights.into_iter().collect::<Vec<_>>())
    }
    if !sheet.merges.is_empty() {
        result["merges"] = json!(sheet.merges)
    }
    Ok(result)
}

fn furniture(hf: &[FurnitureHf], w: f64, cover: bool) -> Value {
    let mut result = json!({});
    for (band, field) in [("top", "oddHeader"), ("bottom", "oddFooter")] {
        let mut items: Vec<_> = hf
            .iter()
            .filter(|h| h.band == band && (!cover || h.covers_first_page))
            .collect();
        items.sort_by(|a, b| {
            let ord = a.edge_dist_pt.total_cmp(&b.edge_dist_pt);
            if band == "top" { ord } else { ord.reverse() }
        });
        let mut output = String::new();
        for section in ["L", "C", "R"] {
            let mut prefix = format!("&{section}");
            for h in &items {
                let x = (h.x0 + h.x1) / 2.;
                let side = if x < w / 3. {
                    "L"
                } else if x > 2. * w / 3. {
                    "R"
                } else {
                    "C"
                };
                if side == section {
                    output += &prefix;
                    output += &h.text.replace('&', "&&").replace('\u{e001}', "&P");
                    prefix = "\n".into()
                }
            }
        }
        if !output.is_empty() {
            result[field] = json!(output)
        }
    }
    result
}
fn setup(page: Option<&IrPage>, number: Option<usize>) -> Value {
    let mut setup = json!({"orientation":"portrait"});
    if let Some(p) = page {
        if p.width_pt > p.height_pt {
            setup["orientation"] = json!("landscape")
        }
        let w = p.width_pt.min(p.height_pt);
        let h = p.width_pt.max(p.height_pt);
        for (x, y, id) in [
            (612., 792., 1),
            (612., 1008., 5),
            (842., 1191., 8),
            (595., 842., 9),
            (420., 595., 11),
            (516., 729., 13),
        ] {
            if (w - x).abs() <= 3. && (h - y).abs() <= 3. {
                setup["paperSize"] = json!(id);
                break;
            }
        }
    }
    if let Some(n) = number {
        setup["firstPageNumber"] = json!(n)
    }
    setup
}
pub struct Workbook {
    pub sheets: Vec<Value>,
    pub warnings: Vec<String>,
    pub bytes: Vec<u8>,
}
pub fn rebuild(pages: &[IrPage], hf: &[FurnitureHf], now: f64) -> Result<Workbook, String> {
    if pages.len() > 4096 {
        return Err("PDF worksheet limit exceeded".into());
    }
    let mut styles = Styles::new();
    let mut sheets = vec![];
    let mut warnings = vec![];
    let w = pages.first().map_or(612., |p| p.width_pt);
    let all = furniture(hf, w, false);
    let cover = furniture(hf, w, true);
    let numbered = hf.iter().any(|h| h.page_no);
    let mut plan = groups(pages);
    if plan.is_empty() {
        plan.push(vec![])
    }
    let mut start = 0;
    let mut cells = 0usize;
    for indices in plan {
        let end = start + indices.len();
        let mut sheet = group(
            pages.get(start..end).ok_or("Invalid page group")?,
            &mut styles,
        )?;
        let fields = if start == 0 { &cover } else { &all };
        if fields.as_object().is_some_and(|v| !v.is_empty()) {
            sheet["headerFooter"] = fields.clone();
            sheet["pageSetup"] = setup(pages.get(start), numbered.then_some(start + 1));
        }
        cells += sheet["cells"].as_array().map_or(0, Vec::len);
        if cells > 240_000 {
            return Err("PDF workbook cell limit exceeded".into());
        }
        for warning in normalize(&mut sheet) {
            warnings.push(format!(
                "{}: {warning}",
                sheet["name"].as_str().unwrap_or_default()
            ))
        }
        sheets.push(sheet);
        start = end;
    }
    if !pages.iter().any(|p| tables(p).next().is_some())
        && pages.iter().any(|p| !p.scanned && !p.degraded)
    {
        warnings.push("no tables detected".into())
    }
    let bytes = workbook::package(&sheets, styles.xml(), now)?;
    Ok(Workbook {
        sheets,
        warnings,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_formats_and_identifiers() {
        assert_eq!(parse("0042"), json!({"kind":"text","text":"0042"}));
        assert_eq!(
            parse("45.3%"),
            json!({"kind":"number","value":0.453,"numFmt":"0.0%"})
        );
        assert_eq!(
            parse("-$1,200.50"),
            json!({"kind":"number","value":-1200.5,"numFmt":"\"$\"#,##0.00"})
        );
        assert_eq!(parse("123,456,789,012,345,678")["kind"], "text");
    }

    #[test]
    fn truncation_keeps_complete_surrogate_pairs() {
        let s = "x".repeat(32766);
        let mut sheet =
            json!({"cells":[{"row":0,"col":0,"value":{"kind":"text","text":format!("{s}🚀")}}]});
        assert_eq!(normalize(&mut sheet).len(), 1);
        assert_eq!(
            sheet.pointer("/cells/0/value/text").and_then(Value::as_str),
            Some(s.as_str())
        );
    }

    #[test]
    fn empty_document_has_one_usable_sheet() -> Result<(), String> {
        let book = rebuild(&[], &[], 0.)?;
        let pkg = ooxml_pkg::load_zip_package(&book.bytes)?;
        assert!(pkg.has("xl/worksheets/sheet1.xml"));
        assert!(pkg.has("xl/styles.xml"));
        assert_eq!(book.sheets.len(), 1);
        Ok(())
    }

    #[test]
    fn rejects_huge_merge_before_column_arithmetic() {
        let table = TableBlock {
            rows: vec![vec![TableCell {
                grid_span: usize::MAX,
                ..Default::default()
            }]],
            ..Default::default()
        };
        let p = IrPage {
            blocks: vec![PageBlock::Table(table)],
            ..Default::default()
        };
        assert!(rebuild(&[p], &[], 0.).is_err());
    }
}
