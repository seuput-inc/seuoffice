//! The bridge between the engine's reader types and the model types: both
//! write the same JSON, so a value crosses as JSON, key order included (the
//! model types that are path-ordered read their keys in the order given).

use std::sync::Arc;

use jscompat::{JsNum, JsObject};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::model::{self, Run, SharedStr};
use crate::package::Thrown;
use crate::resolve;

/// `value` as the JSON the TypeScript object would be.
pub fn json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// A number as `JSON.stringify` writes it (NaN and the infinities are null).
pub fn num(value: f64) -> Value {
    json(&JsNum(value))
}

/// `value` read as a model type.
pub fn bridge<T: Serialize, U: DeserializeOwned>(value: &T) -> Result<U, Thrown> {
    serde_json::from_value(json(value)).map_err(|error| error.to_string())
}

/// A JSON value read as a model type.
pub fn model_of<U: DeserializeOwned>(value: Value) -> Result<U, Thrown> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// The data URLs of a run's picture and of its layers. A JSON value would copy
/// each string, so a run that takes a trip through JSON leaves them out and has
/// them put back.
pub struct PictureUrls {
    pub image: SharedStr,
    pub layers: Vec<SharedStr>,
}

/// The picture URLs of `run`, which stand empty in the run afterwards.
pub fn take_picture_urls(run: &mut Run) -> Option<PictureUrls> {
    let image = run.image.as_mut()?;
    Some(PictureUrls {
        image: std::mem::take(&mut image.data_url),
        layers: image
            .layers
            .iter_mut()
            .flatten()
            .map(|layer| std::mem::take(&mut layer.data_url))
            .collect(),
    })
}

/// Puts the URLs `take_picture_urls` took back into the picture of `run`.
pub fn put_picture_urls(run: &mut Run, urls: PictureUrls) {
    let Some(image) = run.image.as_mut() else {
        return;
    };
    image.data_url = urls.image;
    for (layer, url) in image.layers.iter_mut().flatten().zip(urls.layers) {
        layer.data_url = url;
    }
}

/// The object of a JSON value (an empty one where it is none).
pub fn into_map(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `Object.assign(target, source)` for JSON objects: a key set again keeps its place.
pub fn assign(target: &mut Map<String, Value>, source: Map<String, Value>) {
    for (key, value) in source {
        target.insert(key, value);
    }
}

fn prop_source_to_model(src: resolve::PropSource) -> model::PropSource {
    match src {
        resolve::PropSource::Direct => model::PropSource::Direct,
        resolve::PropSource::Numbering => model::PropSource::Numbering,
        resolve::PropSource::ParaStyle => model::PropSource::ParaStyle,
        resolve::PropSource::CharStyle => model::PropSource::CharStyle,
        resolve::PropSource::TableStyle => model::PropSource::TableStyle,
        resolve::PropSource::DocDefaults => model::PropSource::DocDefaults,
        resolve::PropSource::Builtin => model::PropSource::Builtin,
    }
}

fn source_map_to_model(source: &JsObject<resolve::PropSource>) -> JsObject<model::PropSource> {
    let mut out = JsObject::new();
    for (k, &v) in source.entries() {
        out.set(k, prop_source_to_model(v));
    }
    out
}

pub(crate) fn run_bdr_to_model(bdr: &crate::styles::RunBorder) -> model::RunBdr {
    model::RunBdr {
        val: bdr.val.clone(),
        sz: bdr.sz,
        color: bdr.color.clone(),
        space: bdr.space,
    }
}

pub(crate) fn tab_stop_to_model(st: &crate::props::TabStop) -> model::TabStop {
    let val = match st.val.as_str() {
        "left" => model::TabStopVal::Left,
        "center" => model::TabStopVal::Center,
        "right" => model::TabStopVal::Right,
        "decimal" => model::TabStopVal::Decimal,
        "bar" => model::TabStopVal::Bar,
        "clear" => model::TabStopVal::Clear,
        other => model::TabStopVal::Unlisted(Arc::new(other.to_owned())),
    };
    let rel = st.rel.map(|r| match r {
        "margin" => model::TabStopRel::Margin,
        other => model::TabStopRel::Unlisted(Arc::new(other.to_owned())),
    });
    let leader = st.leader.as_deref().map(|l| match l {
        "none" => model::TabStopLeader::None,
        "dot" => model::TabStopLeader::Dot,
        "hyphen" => model::TabStopLeader::Hyphen,
        "underscore" => model::TabStopLeader::Underscore,
        "heavy" => model::TabStopLeader::Heavy,
        "middleDot" => model::TabStopLeader::MiddleDot,
        other => model::TabStopLeader::Unlisted(Arc::new(other.to_owned())),
    });
    model::TabStop {
        pos: st.pos,
        val,
        rel,
        leader,
        inherited: None,
    }
}

fn char_indents_to_model(c: &crate::props::CharIndents) -> model::CharIndents {
    model::CharIndents {
        left: *c.left,
        right: *c.right,
        first_line: *c.first_line,
        hanging: *c.hanging,
    }
}

fn para_align_to_model(align: &str) -> model::ParaAlign {
    match align {
        "left" => model::ParaAlign::Left,
        "center" => model::ParaAlign::Center,
        "right" => model::ParaAlign::Right,
        "justify" => model::ParaAlign::Justify,
        "distribute" => model::ParaAlign::Distribute,
        other => model::ParaAlign::Unlisted(Arc::new(other.to_owned())),
    }
}

/// The resolved paragraph as the model type (direct struct mapping without JSON round-trip).
pub fn eff_to_model(eff: &resolve::EffectivePPr) -> Result<model::EffectivePPr, Thrown> {
    let line = eff.spacing.line.as_ref().map(|l| model::LineSpacing {
        rule: match l.rule.as_str() {
            "auto" => model::LineSpacingRule::Auto,
            "atLeast" => model::LineSpacingRule::AtLeast,
            "exact" => model::LineSpacingRule::Exact,
            other => model::LineSpacingRule::Unlisted(Arc::new(other.to_owned())),
        },
        raw: l.raw,
    });
    let borders = match &eff.borders {
        Some(b) => Some(bridge(b)?),
        None => None,
    };
    let list = match &eff.list {
        Some(l) => Some(model::EffectivePPrList {
            num_id: l.num_id.clone(),
            ilvl: l.ilvl,
            level: match &l.level {
                Some(lvl) => Some(bridge(lvl)?),
                None => None,
            },
        }),
        None => None,
    };
    Ok(model::EffectivePPr {
        style_id: eff.style_id.clone(),
        align: eff.align.map(para_align_to_model),
        bidi: eff.bidi,
        indent: model::EffectivePPrIndent {
            left: eff.indent.left,
            right: eff.indent.right,
            first_line: eff.indent.first_line,
            chars: eff.indent.chars.as_ref().map(char_indents_to_model),
        },
        spacing: model::EffectivePPrSpacing {
            before: eff.spacing.before,
            after: eff.spacing.after,
            before_auto: eff.spacing.before_auto,
            after_auto: eff.spacing.after_auto,
            line,
        },
        keep_next: eff.keep_next,
        keep_lines: eff.keep_lines,
        page_break_before: eff.page_break_before,
        widow_control: eff.widow_control,
        contextual_spacing: eff.contextual_spacing,
        suppress_line_numbers: eff.suppress_line_numbers,
        snap_to_grid: eff.snap_to_grid,
        auto_space_d_e: eff.auto_space_d_e,
        auto_space_d_n: eff.auto_space_d_n,
        word_wrap: eff.word_wrap,
        overflow_punct: eff.overflow_punct,
        tab_stops: eff.tab_stops.iter().map(tab_stop_to_model).collect(),
        borders,
        shading: eff.shading.clone(),
        east_asia_lang: eff.east_asia_lang.clone(),
        list,
        mark: run_eff_to_model(&eff.mark)?,
        hidden: eff.hidden,
        source: source_map_to_model(&eff.source),
    })
}

/// The resolved run as the model type (direct struct mapping without JSON round-trip).
pub fn run_eff_to_model(eff: &resolve::EffectiveRPr) -> Result<model::EffectiveRPr, Thrown> {
    let caps = match eff.caps {
        "none" => model::EffectiveRPrCaps::None,
        "all" => model::EffectiveRPrCaps::All,
        "small" => model::EffectiveRPrCaps::Small,
        other => model::EffectiveRPrCaps::Unlisted(Arc::new(other.to_owned())),
    };
    let vert_align = eff.vert_align.map(|va| match va {
        "superscript" => model::EffectiveRPrVertAlign::Superscript,
        "subscript" => model::EffectiveRPrVertAlign::Subscript,
        other => model::EffectiveRPrVertAlign::Unlisted(Arc::new(other.to_owned())),
    });
    let style_xor = eff.style_xor.as_ref().map(|items| {
        items
            .iter()
            .map(|&item| match item {
                "bold" => model::EffectiveRPrStyleXorItem::Bold,
                "italic" => model::EffectiveRPrStyleXorItem::Italic,
                "strike" => model::EffectiveRPrStyleXorItem::Strike,
                "vanish" => model::EffectiveRPrStyleXorItem::Vanish,
                other => model::EffectiveRPrStyleXorItem::Unlisted(Arc::new(other.to_owned())),
            })
            .collect()
    });
    Ok(model::EffectiveRPr {
        style_id: eff.style_id.clone(),
        cs: eff.cs,
        bold: eff.bold,
        italic: eff.italic,
        size_half_points: eff.size_half_points,
        fonts: model::EffectiveRPrFonts {
            ascii: eff.fonts.ascii.clone(),
            east_asia: eff.fonts.east_asia.clone(),
            cs: eff.fonts.cs.clone(),
            ea_slot_empty: eff.fonts.ea_slot_empty,
        },
        color: eff.color.clone(),
        underline: eff.underline,
        strike: eff.strike,
        caps,
        vanish: eff.vanish,
        char_spacing_twips: eff.char_spacing_twips,
        kern_half_points: eff.kern_half_points,
        vert_align,
        bdr: eff.bdr.as_ref().map(run_bdr_to_model),
        shading: eff.shading.clone(),
        east_asia_lang: eff.east_asia_lang.clone(),
        style_xor,
        source: source_map_to_model(&eff.source),
    })
}
