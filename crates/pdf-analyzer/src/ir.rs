//! Intermediate page representation shared by PDF analysis and Office rebuilds.
use super::{geometry::Rect, script::Script};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

fn zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PdfChar {
    /// Position in a host glyph array before double-draw removal.
    #[serde(skip)]
    pub source_index: usize,
    pub code: u32,
    pub text: String,
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub loose_box: Rect,
    pub origin_x: f64,
    pub origin_y: f64,
    pub angle: f64,
    pub font_size: f64,
    pub font_weight: f64,
    pub font_family: String,
    pub italic: bool,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hscale: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub invisible: bool,
    pub is_generated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_char_index: Option<usize>,
    #[serde(rename = "textObjId", skip_serializing_if = "Option::is_none")]
    pub text_object_id: Option<usize>,
    pub is_hyphen: bool,
    pub script: Script,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Span {
    pub text: String,
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub font_size: f64,
    pub font_family: String,
    pub bold: bool,
    pub italic: bool,
    pub color: String,
    #[serde(rename = "dir")]
    pub direction: Direction,
    pub script: Script,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_spacing_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_ref: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub invisible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Line {
    pub spans: Vec<Span>,
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub baseline: f64,
    pub ends_with_hyphen: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hard_break_before: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ListInfo {
    pub kind: String,
    pub level: usize,
    #[serde(rename = "seqId", skip_serializing_if = "Option::is_none")]
    pub sequence_id: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_values: Option<Vec<i64>>,
    pub marker: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TocEntry {
    pub level: usize,
    pub page_number: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DecorBorder {
    pub side: String,
    pub color: String,
    pub width_pt: f64,
    pub space_pt: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_right_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_left_pt: Option<f64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextBlock {
    pub lines: Vec<Line>,
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub align: Alignment,
    pub first_line_indent_pt: f64,
    #[serde(rename = "dir")]
    pub direction: Direction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stitched_from_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toc_entry: Option<TocEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing_before_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<DecorBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<usize>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CardRegion {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub color: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rounded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<i64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FloatPlacement {
    pub wrap: String,
    pub x_offset_pt: f64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ImageBlock {
    pub pixel_width: usize,
    pub pixel_height: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<usize>,
    #[serde(rename = "box")]
    pub bounds: Rect,
    #[serde(skip)]
    pub data: Vec<u8>,
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub float: Option<FloatPlacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing_before_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub synthetic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<usize>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stroke {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub orientation: String,
    pub width_pt: f64,
    pub color: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_form: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fill {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alpha: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<i64>,
    #[serde(rename = "seq", skip_serializing_if = "Option::is_none")]
    pub sequence: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner_radius_pt: Option<f64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PageShapes {
    pub strokes: Vec<Stroke>,
    pub fills: Vec<Fill>,
    pub ignored_paths: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub curved_fills: Vec<Fill>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RawSubpath {
    pub points: Vec<(f64, f64)>,
    pub closed: bool,
    pub has_curves: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_to: Option<Vec<bool>>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RawPath {
    pub subpaths: Vec<RawSubpath>,
    pub filled: bool,
    pub stroked: bool,
    pub fill_color: String,
    pub stroke_color: String,
    pub stroke_width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_alpha: Option<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_form: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_box: Option<Rect>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SoftEdges {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub right: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub top: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bottom: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TableCell {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub grid_span: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_merge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft_edges: Option<SoftEdges>,
    pub blocks: Vec<TextBlock>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TableBlock {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub col_widths_pt: Vec<f64>,
    pub rows: Vec<Vec<TableCell>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub form: bool,
    #[serde(rename = "sepRule", skip_serializing_if = "Option::is_none")]
    pub separator_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing_before_pt: Option<f64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Footnote {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    pub blocks: Vec<TextBlock>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PageRender {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<usize>,
    #[serde(skip)]
    pub data: Vec<u8>,
    pub mime: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PageColumn {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub blocks: Vec<PageBlock>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PageSection {
    #[serde(rename = "box")]
    pub bounds: Rect,
    pub columns: Vec<PageColumn>,
    pub gutter_widths_pt: Vec<f64>,
    #[serde(rename = "dir")]
    pub direction: Direction,
    #[serde(rename = "colSep", skip_serializing_if = "std::ops::Not::not")]
    pub column_separator: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IrPage {
    pub index: usize,
    #[serde(rename = "flowsFromPrev", skip_serializing_if = "std::ops::Not::not")]
    pub flows_from_previous: bool,
    pub width_pt: f64,
    pub height_pt: f64,
    pub blocks: Vec<PageBlock>,
    pub degraded: bool,
    pub scanned: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ocr_recovered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render: Option<PageRender>,
    #[serde(rename = "bgColor", skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(rename = "bgRender", skip_serializing_if = "Option::is_none")]
    pub background_render: Option<PageRender>,
    #[serde(rename = "bgPanels", skip_serializing_if = "Vec::is_empty")]
    pub background_panels: Vec<ImageBlock>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<CardRegion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shapes: Option<PageShapes>,
    pub sections: Vec<PageSection>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub footnotes: Vec<Footnote>,
    #[serde(skip_serializing_if = "zero")]
    pub ignored_vertical_decor: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub canvas: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decor_images: Vec<ImageBlock>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExtractedPage {
    pub index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
    pub chars: Vec<PdfChar>,
    pub images: Vec<ImageBlock>,
    pub paths: Vec<RawPath>,
    pub degraded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
    pub scanned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render: Option<PageRender>,
    pub ocr_text_recovered: bool,
    pub text_lost: bool,
    pub cell_data: bool,
    pub bad_unicode_ratio: f64,
    #[serde(rename = "bgRender", skip_serializing_if = "Option::is_none")]
    pub background_render: Option<PageRender>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_box: Option<Rect>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decor_images: Vec<ImageBlock>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FurnitureHf {
    pub band: String,
    pub text: String,
    pub page_no: bool,
    pub font_size_pt: f64,
    pub font_family: String,
    pub bold: bool,
    pub italic: bool,
    pub color: String,
    pub x0: f64,
    pub x1: f64,
    pub edge_dist_pt: f64,
    pub covers_first_page: bool,
}
impl Line {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}
#[cfg(test)]
impl Stroke {
    pub fn test(bounds: Rect, orientation: &str, width_pt: f64) -> Self {
        Self {
            bounds,
            orientation: orientation.into(),
            width_pt,
            color: "000000".into(),
            from_form: false,
        }
    }
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PageBlock {
    Text(Box<TextBlock>),
    Image(ImageBlock),
    Table(TableBlock),
}
impl PageBlock {
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Text(b) => b.bounds,
            Self::Image(b) => b.bounds,
            Self::Table(b) => b.bounds,
        }
    }
}
impl TableBlock {
    pub fn col_starts(row: &[TableCell]) -> Vec<usize> {
        let mut col = 0;
        row.iter()
            .map(|c| {
                let start = col;
                col += c.grid_span.max(1);
                start
            })
            .collect()
    }
    pub fn row_tops(&self) -> Vec<f64> {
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
    pub fn v_merge_span(&self, row: usize, col_start: usize) -> usize {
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
    pub fn row_boundaries(&self) -> Option<Vec<f64>> {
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
