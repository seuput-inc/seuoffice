//! Page margins, repeated furniture, and continuous column sections.
use super::*;
pub(super) struct Geometry {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub width: f64,
    pub section: V,
}
fn margin(x: f64, max: f64) -> f64 {
    if x.is_finite() {
        x.clamp(12., max)
    } else {
        72.
    }
}
fn orientation(w: f64, h: f64) -> &'static str {
    if w > h { "landscape" } else { "portrait" }
}
impl Geometry {
    pub fn new(pages: &[IrPage]) -> Self {
        let w = pages
            .first()
            .map(|p| p.width_pt)
            .filter(|n| *n != 0.)
            .unwrap_or(612.);
        let h = pages
            .first()
            .map(|p| p.height_pt)
            .filter(|n| *n != 0.)
            .unwrap_or(792.);
        let (mut left, mut right, mut top, mut bottom) =
            (f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::INFINITY);
        for p in pages {
            for b in &p.blocks {
                let r = b.bounds();
                if !matches!(b,PageBlock::Image(img) if img.float.is_some()&&(r.y1<=0.12*p.height_pt||r.y0>=0.88*p.height_pt))
                {
                    if r.x0 >= 0. {
                        left = left.min(r.x0)
                    }
                    if r.x1 <= p.width_pt {
                        right = right.min(p.width_pt - r.x1)
                    }
                }
                top = jscompat::math_min(top, p.height_pt - r.y1);
                bottom = jscompat::math_min(bottom, r.y0);
            }
        }
        let max = (w * 0.48).max(108.);
        left = margin(left, max);
        right = margin(right, max);
        if left > 108. {
            right = (right - 24.).max(12.)
        } else if right > 108. {
            left = (left - 24.).max(12.)
        }
        top = margin(top, 108.);
        bottom = (margin(bottom, 108.) - 24.).max(20.);
        let section = json!({
            "pageWidth":tw(w),
            "pageHeight": tw(h),
            "orientation": orientation(w,h),
            "marginTop": tw(top),
            "marginRight": tw(right),
            "marginBottom": tw(bottom),
            "marginLeft": tw(left),
            "pageBorder": false,
            "columns": 1
        });
        Self {
            left,
            right,
            top,
            bottom,
            width: (w - left - right).max(72.),
            section,
        }
    }
    fn header(&self, band: &[&FurnitureHf]) -> V {
        let width = self.section["pageWidth"].as_f64().unwrap_or_default() / 20.;
        let text = band
            .iter()
            .map(|f| f.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let paras:Vec<_>=band.iter().map(|s|{
 let mut r=json!({"text":s.text});
 let size=round(s.font_size_pt*2.);
 if size>0.{r["sizeHalfPoints"]=json!(size)}
 if s.bold{r["bold"]=json!(true)}
 if s.italic{r["italic"]=json!(true)}
 if !s.color.is_empty()&&s.color!="000000"{r["color"]=json!(s.color)}
 if !s.font_family.is_empty(){
 let east=s.text.chars().any(|c|matches!(c as u32,0x2e80..=0x9fff|0xf900..=0xfaff));
 r[if east{"font"}else{"fontAscii"}]=json!(s.font_family)
 }
 let mut p=json!({"runs":[r],"spaceAfter":0,"lineRule":"exact","lineRawTwips":tw(s.font_size_pt*1.16).max(20.)});
 if ((s.x0+s.x1)/2.-width/2.).abs()<=width*0.06{p["align"]=json!("center")}
 else if s.x1>=width-self.right-8.{p["align"]=json!("right")}
 else if tw(s.x0-self.left)>20.{p["indentLeft"]=json!(tw(s.x0-self.left))}
 p
 }).collect();
        json!({"text":text,"paras":paras})
    }
    pub fn furniture(&mut self, slots: &[FurnitureHf]) -> V {
        let mut out = json!({});
        for (key, band, margin) in [
            ("header", "top", self.top),
            ("footer", "bottom", self.bottom),
        ] {
            let mut items: Vec<_> = slots.iter().filter(|s| s.band == band).collect();
            if items.is_empty() {
                continue;
            }
            items.sort_by(|a, b| {
                let order = a.edge_dist_pt.total_cmp(&b.edge_dist_pt);
                if band == "top" {
                    order
                } else {
                    order.reverse()
                }
            });
            out[key] = self.header(&items);
            let dist = items
                .iter()
                .map(|s| (s.edge_dist_pt - s.font_size_pt).max(0.))
                .fold(f64::INFINITY, f64::min);
            let height = items
                .iter()
                .map(|s| (s.font_size_pt * 1.4 * 20.).ceil())
                .sum::<f64>();
            self.section[format!("{key}Dist")] = json!(tw(dist).min((tw(margin) - height).max(0.)));
            if slots.iter().any(|s| !s.covers_first_page) {
                items.retain(|s| s.covers_first_page);
                if !items.is_empty() {
                    out[format!("{key}First")] = self.header(&items)
                }
            }
        }
        out
    }
}
pub(super) struct Signature {
    pub w: f64,
    pub h: f64,
    n: usize,
    gap: f64,
    widths: Vec<f64>,
    sep: bool,
    bidi: bool,
}
impl Signature {
    pub fn single(p: &IrPage) -> Self {
        Self {
            w: tw(p.width_pt),
            h: tw(p.height_pt),
            n: 1,
            gap: 0.,
            widths: vec![],
            sep: false,
            bidi: false,
        }
    }
    pub fn layout(p: &IrPage, s: &PageSection, g: &Geometry) -> (Self, Vec<f64>) {
        let n = s.columns.len();
        if n <= 1 {
            return (Self::single(p), vec![g.width]);
        }
        let widths: Vec<_> = s.columns.iter().map(|c| c.bounds.width().max(1.)).collect();
        let total = if s.gutter_widths_pt.len() == n - 1 {
            s.gutter_widths_pt.iter().sum()
        } else {
            18. * (n - 1) as f64
        };
        let ratio = g.width / (widths.iter().sum::<f64>() + total).max(1.);
        let uneven = widths.iter().copied().fold(0., f64::max)
            > 1.05 * widths.iter().copied().fold(f64::INFINITY, f64::min);
        let actual: Vec<_> = widths.iter().map(|w| w * ratio).collect();
        (
            Self {
                n,
                gap: tw(total / (n - 1) as f64 * ratio).max(0.),
                widths: if uneven {
                    actual.iter().map(|&x| tw(x).max(1.)).collect()
                } else {
                    vec![]
                },
                sep: s.column_separator,
                bidi: s.direction == Direction::Rtl,
                ..Self::single(p)
            },
            actual,
        )
    }
    pub fn same(&self, b: &Self, at_start: bool) -> bool {
        self.n == b.n
            && !(at_start && b.n > 1)
            && self.bidi == b.bidi
            && self.sep == b.sep
            && (self.w - b.w).abs() <= 100.
            && (self.h - b.h).abs() <= 100.
            && (self.gap - b.gap).abs() <= 100.
            && self.widths.len() == b.widths.len()
            && self
                .widths
                .iter()
                .zip(&b.widths)
                .all(|(a, b)| (a - b).abs() <= 100.)
    }
    pub fn apply(&self, v: &mut V) {
        v["pageWidth"] = json!(self.w);
        v["pageHeight"] = json!(self.h);
        v["orientation"] = json!(orientation(self.w, self.h));
        if self.n > 1 {
            v["columns"] = json!(self.n);
            v["colSpace"] = json!(self.gap);
            if !self.widths.is_empty() {
                v["colWidths"] = json!(self.widths)
            }
            if self.bidi {
                v["bidi"] = json!(true)
            }
        }
    }
    fn cols(&self) -> String {
        if self.n <= 1 {
            return String::new();
        }
        let sep = if self.sep { r#" w:sep="1""# } else { "" };
        let mut s = format!(r#"<w:cols w:num="{}" w:space="{}"{sep}"#, self.n, self.gap);
        if self.widths.is_empty() {
            s += "/>"
        } else {
            s += r#" w:equalWidth="0">"#;
            for (i, w) in self.widths.iter().enumerate() {
                s += &format!(r#"<w:col w:w="{w}""#);
                if i + 1 < self.n {
                    s += &format!(r#" w:space="{}""#, self.gap)
                }
                s += "/>"
            }
            s += "</w:cols>"
        }
        s
    }
    pub fn section_break(&self, g: &Geometry, continuous: bool, title: bool) -> V {
        let kind = if continuous {
            r#"<w:type w:val="continuous"/>"#
        } else {
            ""
        };
        let orient = if self.w > self.h {
            r#" w:orient="landscape""#
        } else {
            ""
        };
        let title = if title { "<w:titlePg/>" } else { "" };
        let bidi = if self.bidi { "<w:bidi/>" } else { "" };
        let dist = |key: &str| g.section[key].as_f64().unwrap_or(708.);
        xml(format!(
            r#"<w:p><w:pPr><w:spacing w:after="0" w:line="20" w:lineRule="exact"/><w:sectPr>{kind}<w:pgSz w:w="{}" w:h="{}"{orient}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="0"/>{}{title}{bidi}</w:sectPr></w:pPr></w:p>"#,
            self.w,
            self.h,
            tw(g.top),
            tw(g.right),
            tw(g.bottom),
            tw(g.left),
            dist("headerDist"),
            dist("footerDist"),
            self.cols()
        ))
    }
}
