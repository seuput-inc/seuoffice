//! Intermediate page representation shared by PDF analysis and Office rebuilds.
use super::{geometry::Rect, script::Script};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Direction {
    #[default]
    Ltr,
    Rtl,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Alignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

macro_rules! ir_structs {
    ($( $name:ident { $( $field:ident : $ty:ty ),* $(,)? } )*) => {
        $(
            #[derive(Debug, Clone, Default)]
            pub(super) struct $name { $( pub $field: $ty, )* }
        )*
    };
}

ir_structs! {
    PdfChar {
        code: u32, text: String, bounds: Rect, loose_box: Rect, origin_x: f64, origin_y: f64,
        angle: f64, font_size: f64, font_weight: f64, font_family: String, italic: bool,
        color: String, hscale: Option<f64>, invisible: bool, is_generated: bool,
        pdf_char_index: Option<usize>, text_object_id: Option<usize>, is_hyphen: bool,
        script: Script, highlight: Option<String>, underline: bool, strike: bool,
        note_ref: Option<String>, href: Option<String>,
    }
    Span {
        text: String, bounds: Rect, font_size: f64, font_family: String, bold: bool, italic: bool,
        color: String, direction: Direction, script: Script, highlight: Option<String>,
        underline: bool, strike: bool, char_scale: Option<f64>, char_spacing_pt: Option<f64>,
        note_ref: Option<String>, invisible: bool, href: Option<String>,
    }
    Line {
        spans: Vec<Span>, bounds: Rect, baseline: f64,
        ends_with_hyphen: bool, hard_break_before: bool,
    }
    ListInfo {
        kind: String, level: usize, sequence_id: Option<usize>, start: Option<i64>,
        style: Option<String>, start_values: Option<Vec<i64>>, marker: String,
    }
    TocEntry { level: usize, page_number: String }
    DecorBorder {
        side: String, color: String, width_pt: f64, space_pt: f64,
        indent_right_pt: Option<f64>, indent_left_pt: Option<f64>,
    }
    TextBlock {
        lines: Vec<Line>, bounds: Rect, align: Alignment, first_line_indent_pt: f64,
        direction: Direction, list: Option<ListInfo>, stitched_from_line: Option<usize>,
        toc_entry: Option<TocEntry>, spacing_before_pt: Option<f64>,
        border: Option<DecorBorder>, card_id: Option<usize>,
    }
    CardRegion { bounds: Rect, color: String, rounded: bool }
    FloatPlacement { wrap: String }
    ImageBlock {
        bounds: Rect, data: Vec<u8>, mime: String, float: Option<FloatPlacement>,
        spacing_before_pt: Option<f64>, z: Option<i64>, synthetic: bool, card_id: Option<usize>,
    }
    Stroke { bounds: Rect, orientation: String, width_pt: f64, color: String, from_form: bool }
    Fill {
        bounds: Rect, color: String, alpha: Option<u8>, z: Option<i64>,
        sequence: Option<usize>, geometry: Option<String>, corner_radius_pt: Option<f64>,
    }
    PageShapes {
        strokes: Vec<Stroke>, fills: Vec<Fill>, ignored_paths: usize, curved_fills: Vec<Fill>,
    }
    RawSubpath {
        points: Vec<(f64, f64)>, closed: bool, has_curves: bool, line_to: Option<Vec<bool>>,
    }
    RawPath {
        subpaths: Vec<RawSubpath>, filled: bool, stroked: bool, fill_color: String,
        stroke_color: String, stroke_width: f64, fill_alpha: Option<u8>, from_form: bool,
        z: Option<i64>, clip_box: Option<Rect>,
    }
    SoftEdges { left: bool, right: bool, top: bool, bottom: bool }
    TableCell {
        bounds: Rect, grid_span: usize, v_merge: Option<String>, fill: Option<String>,
        v_align: Option<String>, soft_edges: Option<SoftEdges>, blocks: Vec<TextBlock>,
    }
    TableBlock {
        bounds: Rect, col_widths_pt: Vec<f64>, rows: Vec<Vec<TableCell>>,
        confidence: Option<f64>, border_color: Option<String>, form: bool,
        separator_rule: Option<String>, spacing_before_pt: Option<f64>,
    }
    Footnote { id: String, marker: Option<String>, blocks: Vec<TextBlock> }
    PageRender { data: Vec<u8>, mime: String }
    PageColumn { bounds: Rect, blocks: Vec<PageBlock> }
    PageSection {
        bounds: Rect, columns: Vec<PageColumn>, gutter_widths_pt: Vec<f64>,
        direction: Direction, column_separator: bool,
    }
    IrPage {
        index: usize, flows_from_previous: bool, width_pt: f64, height_pt: f64,
        blocks: Vec<PageBlock>, degraded: bool, scanned: bool, ocr_recovered: bool,
        degraded_reason: Option<String>, render: Option<PageRender>,
        background_color: Option<String>, background_render: Option<PageRender>,
        background_panels: Vec<ImageBlock>, cards: Vec<CardRegion>, shapes: Option<PageShapes>,
        sections: Vec<PageSection>, warnings: Vec<String>, confidence: Option<f64>,
        footnotes: Vec<Footnote>, ignored_vertical_decor: usize, canvas: bool,
        decor_images: Vec<ImageBlock>,
    }
    ExtractedPage {
        index: usize, width_pt: f64, height_pt: f64, chars: Vec<PdfChar>,
        images: Vec<ImageBlock>, paths: Vec<RawPath>, degraded: bool,
        degraded_reason: Option<String>, scanned: bool, render: Option<PageRender>,
        ocr_text_recovered: bool, text_lost: bool, cell_data: bool, bad_unicode_ratio: f64,
        background_render: Option<PageRender>, content_box: Option<Rect>,
        decor_images: Vec<ImageBlock>,
    }
    FurnitureHf {
        band: String, text: String, page_no: bool, font_size_pt: f64, font_family: String,
        bold: bool, italic: bool, color: String, x0: f64, x1: f64, edge_dist_pt: f64,
        covers_first_page: bool,
    }
}

impl Line {
    pub(super) fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}
#[cfg(test)]
impl Stroke {
    pub(super) fn test(bounds: Rect, orientation: &str, width_pt: f64) -> Self {
        Self {
            bounds,
            orientation: orientation.into(),
            width_pt,
            color: "000000".into(),
            from_form: false,
        }
    }
}
#[derive(Debug, Clone)]
pub(super) enum PageBlock {
    Text(Box<TextBlock>),
    Image(ImageBlock),
    Table(TableBlock),
}
impl PageBlock {
    pub(super) fn bounds(&self) -> Rect {
        match self {
            Self::Text(b) => b.bounds,
            Self::Image(b) => b.bounds,
            Self::Table(b) => b.bounds,
        }
    }
}
impl TableBlock {
    pub(super) fn col_starts(row: &[TableCell]) -> Vec<usize> {
        let mut col = 0;
        row.iter()
            .map(|c| {
                let start = col;
                col += c.grid_span.max(1);
                start
            })
            .collect()
    }
    pub(super) fn row_tops(&self) -> Vec<f64> {
        self.rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                row.iter()
                    .find(|c| c.v_merge.as_deref() != Some("continue"))
                    .or_else(|| row.first())
                    .map_or(self.bounds.y1 - r as f64, |c| c.bounds.y1)
            })
            .collect()
    }
    pub(super) fn v_merge_span(&self, row: usize, col_start: usize) -> usize {
        let mut count = 1;
        for next in self.rows.iter().skip(row + 1) {
            let starts = Self::col_starts(next);
            if starts
                .iter()
                .position(|&n| n == col_start)
                .is_some_and(|i| next[i].v_merge.as_deref() == Some("continue"))
            {
                count += 1;
            } else {
                break;
            }
        }
        count
    }
    pub(super) fn row_boundaries(&self) -> Option<Vec<f64>> {
        let n = self.rows.len();
        if n == 0 {
            return None;
        }
        let mut ys = vec![None; n + 1];
        ys[0] = Some(self.bounds.y1);
        ys[n] = Some(self.bounds.y0);
        for r in 0..n {
            for c in &self.rows[r] {
                if c.v_merge.as_deref() == Some("continue") {
                    continue;
                }
                ys[r].get_or_insert(c.bounds.y1);
                let mut span = 1;
                while r + span < n
                    && self.rows[r + span].iter().any(|p| {
                        p.v_merge.as_deref() == Some("continue")
                            && (p.bounds.y0 - c.bounds.y0).abs() < 0.1
                            && (p.bounds.x0 - c.bounds.x0).abs() < 0.1
                    })
                {
                    span += 1;
                }
                ys[r + span].get_or_insert(c.bounds.y0);
            }
        }
        for i in 1..n {
            if ys[i].is_some() {
                continue;
            }
            let mut hi = i + 1;
            while hi < n && ys[hi].is_none() {
                hi += 1;
            }
            let lo = i - 1;
            let start = ys[lo]?;
            let step = (ys[hi]? - start) / (hi - lo) as f64;
            for (k, slot) in ys.iter_mut().enumerate().take(hi).skip(lo + 1) {
                *slot = Some(start + step * (k - lo) as f64);
            }
        }
        let ys: Vec<_> = ys.into_iter().collect::<Option<_>>()?;
        if ys.windows(2).any(|p| p[1] >= p[0] - 0.1) {
            return None;
        }
        Some(ys)
    }
}
