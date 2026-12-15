//! `metrics.ts`: the font metrics a layout reads, behind
//! [`FontMetricsProvider`]. The host implements the provider over its own
//! fonts (opentype.js and HarfBuzz in the slides app); [`HeuristicMetrics`]
//! is the deterministic fallback every caller gets when it passes none.
//!
//! The contract below is fixed for every module of the crate: layout code
//! calls `metrics`, `measure`, `display_family` and `substituted` exactly
//! where the TypeScript calls the methods of the same names, in the same
//! order and with the same arguments (a host provider answers each call
//! through a callback, so the number and order of calls is observable).

use jscompat::JsNum;
use serde::{Deserialize, Serialize};

/// `RunStyle`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunStyle {
    pub font_family: String,
    pub font_size_px: JsNum,
    pub bold: bool,
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kerning: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subst_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latin_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redact: Option<String>,
}

/// `FontMetrics`
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontMetrics {
    pub ascent: JsNum,
    pub descent: JsNum,
    pub line_height: JsNum,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_leading: Option<JsNum>,
}

/// `FontMetricsProvider`. The two optional methods of the TypeScript
/// interface answer `None` where the provider does not implement them, which
/// is what the TypeScript's `provider.displayFamily ? ... : ...` tests.
pub trait FontMetricsProvider {
    /// `metrics(style)`
    fn metrics(&self, style: &RunStyle) -> FontMetrics;
    /// `measure(text, style)`
    fn measure(&self, text: &str, style: &RunStyle) -> f64;
    /// Whether `displayFamily` is implemented.
    fn has_display_family(&self) -> bool {
        false
    }
    /// `displayFamily?(style, text)`: `None` when the provider answered
    /// `undefined` (or does not implement it).
    fn display_family(&self, _style: &RunStyle, _text: Option<&str>) -> Option<String> {
        None
    }
    /// Whether `substituted` is implemented.
    fn has_substituted(&self) -> bool {
        false
    }
    /// `substituted?(style)`; `false` when the provider does not implement it.
    fn substituted(&self, _style: &RunStyle) -> bool {
        false
    }
}

use crate::wire::{Host, answer, arg};
use serde_json::{Value, json};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn wide(code: u32) -> bool {
    matches!(code,0x1100..=0x115f | 0x2e80..=0x303e | 0x3041..=0x33ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xa000..=0xa4cf | 0xa960..=0xa97f | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1b000..=0x1b2ff | 0x20000..=0x3fffd)
}
pub fn width(text: &str, size: f64, bold: bool) -> f64 {
    fn joined(ch: char) -> bool {
        matches!(ch as u32, 0x200d | 0xfe0f | 0x1f1e6..=0x1f1ff | 0x1f3fb..=0x1f3ff)
    }
    fn advance(ch: char) -> f64 {
        let code = ch as u32;
        if wide(code)
            || matches!(code, 0x25a0..=0x27bf | 0x203b | 0x2460..=0x24ff)
            || code >= 0x1f000
        {
            1.0
        } else if char::from_u32(code & 0xffff).is_some_and(|value| "iIlj.,:;'!|".contains(value)) {
            0.28
        } else if char::from_u32(code & 0xffff).is_some_and(|value| " ftr".contains(value)) {
            0.32
        } else if char::from_u32(code & 0xffff).is_some_and(|value| "mwMW".contains(value)) {
            0.82
        } else {
            0.52
        }
    }
    let mut em = 0.0;
    for cluster in text.graphemes(true) {
        if cluster.encode_utf16().count() > 1 && cluster.chars().any(joined) {
            em += 1.0;
            continue;
        }
        let mut advance_em = 0.;
        for ch in cluster.chars() {
            if !matches!(
                ch.general_category(),
                GeneralCategory::NonspacingMark
                    | GeneralCategory::EnclosingMark
                    | GeneralCategory::Format
            ) {
                advance_em += advance(ch);
            }
        }
        em += advance_em;
    }
    em * size * if bold { 1.04 } else { 1.0 }
}

pub struct HeuristicMetrics;
impl FontMetricsProvider for HeuristicMetrics {
    fn metrics(&self, style: &RunStyle) -> FontMetrics {
        let size = style.font_size_px.0;
        FontMetrics {
            ascent: JsNum(size * 0.8),
            descent: JsNum(size * 0.2),
            line_height: JsNum(size * 1.2),
            external_leading: None,
        }
    }
    fn measure(&self, text: &str, style: &RunStyle) -> f64 {
        width(text, style.font_size_px.0, style.bold)
    }
}
pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    let a = arg(args, 0);
    let text = a.as_str().unwrap_or_default();
    Some(match name {
        "isWideChar" => Ok(json!(wide(
            a.as_u64()
                .and_then(|x| u32::try_from(x).ok())
                .unwrap_or_default()
        ))),
        "graphemes" => {
            if text.len() > 1_048_576 {
                Err("grapheme input exceeds 1 MiB".to_string())
            } else {
                answer(text.graphemes(true).collect::<Vec<_>>())
            }
        }
        "heuristicMeasure" | "heuristicMetrics" => {
            let style = arg(args, usize::from(name == "heuristicMeasure"));
            let size = style["fontSizePx"].as_f64().unwrap_or_default();
            if name == "heuristicMeasure" {
                answer(width(text, size, style["bold"] == true))
            } else {
                answer(FontMetrics {
                    ascent: JsNum(size * 0.8),
                    descent: JsNum(size * 0.2),
                    line_height: JsNum(size * 1.2),
                    external_leading: None,
                })
            }
        }
        _ => return None,
    })
}
