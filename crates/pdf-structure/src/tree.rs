//! PDF reflow and translation. The IR only contains indexes for image payloads.
//! Pixel buffers stay with the PDFium host, including when a tree is derived.
mod build;
mod derive;
mod figures;
mod headings;
mod inline;
use jscompat::{is_js_space, trim};
use regress::Regex;
use serde_json::{Value as V, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

fn arr(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn n(v: &V) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn put(v: &mut V, key: &str, value: impl Into<V>) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_owned(), value.into());
    }
}

pub(crate) fn runs_text(runs: &V) -> String {
    arr(runs)
        .iter()
        .map(|r| match s(&r["kind"]) {
            "text" => s(&r["text"]),
            "lineBreak" => "\n",
            "math" => s(&r["latex"]),
            _ => "",
        })
        .collect()
}

fn caption(text: &str) -> bool {
    static PAT: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::with_flags(
 r"^\s*(?:Figure|Fig\.?|Table|Tab\.|Chart|Plate|Exhibit|Illustration|Abbildung|Abb\.|Tabelle|Tableau|Tabla|Figura|Tabela|Рисунок|Рис\.|Таблица|그림|표|도표|사진|圖|图|表|図|插图|附图)\s*(?:[0-9０-９]+(?:[.\-–][0-9]+)*|[IVXLC]+\b|[一二三四五六七八九十百]+)(?=$|[\s.:：、。)）\-–—])","u").ok()
    });
    PAT.as_ref().is_some_and(|p| p.find(trim(text)).is_some())
}

const MAX_GRID: usize = 1_000_000;
fn spans(rows: &[V]) -> Result<V, String> {
    let mut cells = Vec::new();
    let mut columns = 0;
    let mut covered = Vec::<usize>::new();
    let mut total = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut c = 0;
        for input in arr(row) {
            while covered.get(c).is_some_and(|end| *end > r) {
                c += 1;
            }
            let height = (n(&input["rowSpan"]).max(1.) as usize).min(rows.len() - r);
            let width = n(&input["colSpan"]).max(1.) as usize;
            if width > MAX_GRID - c || height.saturating_mul(width) > MAX_GRID - total {
                return Err("PDF table exceeds grid limit".into());
            }
            total += width * height;
            columns = columns.max(c + width);
            covered.resize(columns, 0);
            if let Some(part) = covered.get_mut(c..c + width) {
                for end in part {
                    *end = (*end).max(r + height);
                }
            }
            let mut cell = json!({"row":r,"col":c,"rowSpan":height,"colSpan":width,"paragraphs":input["paragraphs"]});
            if input["header"] == true {
                put(&mut cell, "header", true);
            }
            cells.push(cell);
            c += width;
        }
    }
    if rows.len().saturating_mul(columns) > MAX_GRID {
        return Err("PDF table exceeds grid limit".into());
    }
    Ok(json!({"rowCount":rows.len(),"colCount":columns,"cells":cells}))
}

pub fn dispatch(op: &str, args: &V) -> Result<V, String> {
    Ok(match op {
        "runsText" => V::String(runs_text(args)),
        "caption" => V::Bool(caption(s(args))),
        "spans" => spans(arr(args))?,
        "units" => derive::units(args)?,
        "derive" => derive::translate(args)?,
        "inline" => inline::standalone(args),
        "build" => build::document(args)?,
        "drawings" => figures::drawings(args)?,
        "labels" => figures::labels(args)?,
        _ => return Err("unknown PDF tree operation".into()),
    })
}

#[derive(Clone, Copy, Default, serde::Serialize)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}
impl Rect {
    fn read(v: &V) -> Self {
        Self {
            x0: n(&v["x0"]),
            y0: n(&v["y0"]),
            x1: n(&v["x1"]),
            y1: n(&v["y1"]),
        }
    }
    fn union(self, b: Self) -> Self {
        Self {
            x0: self.x0.min(b.x0),
            x1: self.x1.max(b.x1),
            y0: self.y0.min(b.y0),
            y1: self.y1.max(b.y1),
        }
    }
    fn width(self) -> f64 {
        self.x1 - self.x0
    }
    fn height(self) -> f64 {
        self.y1 - self.y0
    }
    fn of(v: &V) -> Self {
        Self::read(&v["box"])
    }
    fn bounds(values: &[V]) -> Self {
        values
            .iter()
            .map(Self::of)
            .reduce(Self::union)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_wraps_keep_script_and_style_boundaries() -> Result<(), String> {
        let result = dispatch(
            "inline",
            &json!({
                "lines": [
                    {"spans": [{"text": "학교"}]},
                    {"spans": [{"text": "에서 co-"}]},
                    {"spans": [{"text": "operate", "bold": true, "href": "#_pdfpage2"}]},
                    {"hardBreakBefore": true, "spans": [{"text": "", "noteRef": "foot"}]}
                ],
                "seams": [2],
                "pages": {"1": 5}
            }),
        )?;
        assert_eq!(
            result,
            json!({
                "runs": [
                    {"kind": "text", "text": "학교에서 co"},
                    {"kind": "text", "text": "operate", "bold": true, "href": "#page=5"},
                    {"kind": "lineBreak"},
                    {"kind": "footnoteRef", "id": "foot"}
                ],
                "refs": ["foot"]
            })
        );
        Ok(())
    }

    #[test]
    fn caption_boundaries_and_bookmark_precedence() -> Result<(), String> {
        assert!(caption("표 3. 결과"));
        assert!(caption("Table IV Summary"));
        assert!(!caption("Figure out the details"));
        let doc = dispatch(
            "build",
            &json!({
                "pageNumbers":[3], "fingerprints":["fp"],
                "pages":[{"blocks":[
                    {"kind":"text","lines":[{"spans":[{"text":"Chapter 2. Oﬃce"}]}]},
                    {"kind":"text","lines":[{"spans":[{"text":"Text"},{"noteRef":"missing","text":""}]}]}
                ]}],
                "bookmarks":[{"pageIndex":2,"title":"Office","level":8}],
                "warnings":["page 1: low confidence"]
            }),
        )?;
        assert_eq!(doc["blocks"][1]["levelSource"], "bookmark");
        assert_eq!(doc["blocks"][1]["level"], 6);
        assert_eq!(doc["warnings"], json!(["page 3: low confidence"]));
        assert_eq!(doc["footnoteLinkFailedPages"], json!([3]));
        Ok(())
    }

    #[test]
    fn bounded_rowspans_and_occupied_columns() -> Result<(), String> {
        let table = dispatch("spans", &json!([[{"rowSpan":100,"colSpan":2}],[{}]]))?;
        assert_eq!(table["cells"][0]["rowSpan"], 2);
        assert_eq!(table["cells"][1]["col"], 2);
        assert!(dispatch("spans", &json!([[{"colSpan":1e30}]])).is_err());
        Ok(())
    }

    #[test]
    fn bilingual_caption_preserves_single_image() -> Result<(), String> {
        let doc = dispatch(
            "derive",
            &json!({
                "tree":{"blocks":[{"kind":"image","data":0,"id":"b","caption":{"kind":"caption","id":"c","runs":[]}}],"footnotes":[]},
                "translations":{"c":[{"kind":"text","text":"title"}]},
                "lang":"en","bilingual":true
            }),
        )?;
        assert_eq!(arr(&doc["blocks"]).len(), 1);
        assert_eq!(doc["blocks"][0]["caption"]["id"], "c");
        assert_eq!(doc["blocks"][0]["captionTranslation"]["id"], "c@en");
        Ok(())
    }
}
