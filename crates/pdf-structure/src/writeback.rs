//! Stateless translated PDF writeback. The host owns PDFium and HarfBuzz
//! resources. Only document data, metrics and drawing commands cross the ABI.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

mod analyze;
mod font;
mod layout;
mod place;
mod plan;

fn decode<'a, T: Deserialize<'a>>(v: &'a Value) -> Result<T, String> {
    T::deserialize(v).map_err(|e| e.to_string())
}
fn encode<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}
impl Rect {
    fn center(self) -> [f64; 2] {
        [(self.x0 + self.x1) / 2., (self.y0 + self.y1) / 2.]
    }
    fn area(self) -> f64 {
        (self.x1 - self.x0).max(0.) * (self.y1 - self.y0).max(0.)
    }
    fn expand(self, d: f64) -> Self {
        Self {
            x0: self.x0 - d,
            x1: self.x1 + d,
            y0: self.y0 - d,
            y1: self.y1 + d,
        }
    }
    fn contains(self, [x, y]: [f64; 2]) -> bool {
        self.x0 <= x && x <= self.x1 && self.y0 <= y && y <= self.y1
    }
    fn holds(self, r: Self, t: f64) -> bool {
        self.x0 <= r.x0 + t && self.x1 >= r.x1 - t && self.y0 <= r.y0 + t && self.y1 >= r.y1 - t
    }
    fn intersects(self, r: Self, t: f64) -> bool {
        self.x0 < r.x1 - t && self.x1 > r.x0 + t && self.y0 < r.y1 - t && self.y1 > r.y0 + t
    }
    fn clip(self, r: Self) -> Self {
        Self {
            x0: self.x0.max(r.x0),
            x1: self.x1.min(r.x1),
            y0: self.y0.max(r.y0),
            y1: self.y1.min(r.y1),
        }
    }
    fn union(self, r: Self) -> Self {
        Self {
            x0: self.x0.min(r.x0),
            x1: self.x1.max(r.x1),
            y0: self.y0.min(r.y0),
            y1: self.y1.max(r.y1),
        }
    }
}

fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<_> = values.collect();
    v.sort_unstable_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or_default()
}

fn norm(s: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc()
        .normalize(s)
        .chars()
        .filter(|&c| !jscompat::is_js_space(c))
        .collect::<String>()
        .to_lowercase()
}

// Dice coefficient over UTF-16 bigrams.
fn similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.;
    }
    let left: Vec<_> = a.encode_utf16().collect();
    let right: Vec<_> = b.encode_utf16().collect();
    if left.len() < 2 || right.len() < 2 {
        return if a.contains(b) || b.contains(a) {
            0.5
        } else {
            0.
        };
    }
    let mut grams = HashMap::<&[u16], usize>::new();
    for pair in left.windows(2) {
        *grams.entry(pair).or_default() += 1
    }
    let mut hits = 0;
    for pair in right.windows(2) {
        if let Some(n) = grams.get_mut(pair)
            && *n > 0
        {
            *n -= 1;
            hits += 1;
        }
    }
    f64::from(2 * hits) / (left.len() + right.len() - 2) as f64
}

#[derive(Serialize, Deserialize)]
struct Region {
    page: usize,
    #[serde(rename = "box")]
    rect: Rect,
}
type Color = [u8; 3];
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    page: usize,
    #[serde(rename = "box")]
    rect: Rect,
    remove: Vec<usize>,
    source_text: String,
    #[serde(default)]
    paints: Vec<Value>,
    sizes: Vec<f64>,
    lines: Vec<f64>,
    area: Option<Rect>,
    color: Color,
    scan: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample: Option<Sample>,
}
#[derive(Serialize, Deserialize)]
struct Sample {
    ink: Rect,
    backgrounds: Vec<Rect>,
    required: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Outcome {
    Skip(String),
    Write(Box<Part>),
}

pub fn dispatch(op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "sheet" => {
            let (w, h, v, k): (f64, f64, f64, f64) = decode(args)?;
            let height = h.max(k);
            Ok(json!([w + v, height, height - h, w, height - k]))
        }
        "metrics" => font::read(args),
        "place" => {
            let blocks: Vec<place::Block> = decode(&args["blocks"])?;
            let fonts: Vec<Option<layout::Font>> = decode(&args["fonts"])?;
            let spaces: Vec<(usize, place::Space)> = decode(&args["spaces"])?;
            encode(place::place(
                &blocks,
                &spaces,
                decode(&args["floor"])?,
                &fonts,
            )?)
        }
        "ink" => {
            let layout: layout::Layout = decode(&args["layout"])?;
            let font: layout::Font = decode(&args["font"])?;
            encode(
                layout
                    .lines
                    .iter()
                    .map(|l| font.ink(l, layout.size))
                    .collect::<Vec<_>>(),
            )
        }
        "adopt" | "cells" | "read" | "scan" => analyze::dispatch(op, args),
        _ => plan::dispatch(op, args),
    }
}

mod colors;

pub fn samples(raw: &[u8], metadata: &str) -> Result<Vec<u8>, String> {
    colors::sample(raw, metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_sheet_heights_align_at_top() -> Result<(), String> {
        assert_eq!(
            dispatch("sheet", &json!([90, 120, 75, 130]))?,
            json!([165., 130., 10., 90., 0.])
        );
        Ok(())
    }

    #[test]
    fn malformed_indices_and_fonts_are_rejected() {
        let bad = json!({"page":1,"objects":[],"formChars":[],"owners":[],"cells":{},
            "jobs":[{"key":"block","role":"text","owners":[100],"original":"body","translated":true}]});
        assert!(dispatch("read", &bad).is_err());
        assert!(dispatch("metrics", &json!({"bytes":"AA==","text":"a"})).is_err());
        let floor = json!({"floor":-1e30,"blocks":[],"fonts":[],"spaces":[]});
        assert!(dispatch("place", &floor).is_err());
    }

    #[test]
    fn ocr_translation_prioritizes_kept_pages_over_script_rejection() -> Result<(), String> {
        let unit = json!({"key":"text","blockId":"text","page":1,"original":"abc","translation":"\u{627}",
            "role":"text","pages":[1],"bold":false});
        let kept = json!({"page":1,"parts":[],"kept":{"reason":"ocr-unavailable"}});
        let result = dispatch("prepare", &json!({"readings":[kept],"units":[unit]}))?;
        assert_eq!(result["untranslated"][0]["reason"], "page-kept");
        let result = dispatch("prepare", &json!({"readings":[],"units":[unit]}))?;
        assert_eq!(result["untranslated"][0]["reason"], "script-unsupported");
        Ok(())
    }
}
