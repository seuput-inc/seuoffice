//! Only classify numbers whose display can be reconstructed without losing identifiers.
use jscompat::{is_js_space, js_regex, trim};
use serde_json::{Value, json};

// Check each group once, including on very long malformed identifiers.
fn grouped_decimal(s: &str) -> bool {
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let integer = match unsigned.split_once('.') {
        Some((whole, fraction)) if digits(fraction) => whole,
        Some(_) => return false,
        None => unsigned,
    };
    let Some((first, rest)) = integer.split_once(',') else {
        return false;
    };
    first.len() <= 3
        && !first.starts_with('0')
        && digits(first)
        && rest.split(',').all(|part| part.len() == 3 && digits(part))
}

fn bare(s: &str) -> Option<f64> {
    let grouped = s.contains(',');
    if !(if grouped {
        grouped_decimal(s)
    } else {
        js_regex!(r"^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$").test(s)
    }) {
        return None;
    }
    if !s.contains(['.', 'e', 'E']) && s.bytes().filter(u8::is_ascii_digit).count() > 15 {
        return None;
    }
    s.replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}
fn currency(sym: char, s: &str, neg: bool) -> Option<(f64, String)> {
    if (neg && s.starts_with('-')) || s.contains(['e', 'E']) {
        return None;
    }
    let n = bare(s)?;
    let fmt = if s.contains('.') { "#,##0.00" } else { "#,##0" };
    let sym = if sym == '￥' { '¥' } else { sym };
    let fmt = if sym == '\u{5143}' {
        format!(r#"{fmt}"{sym}""#)
    } else {
        format!(r#""{sym}"{fmt}"#)
    };
    Some((if neg { -n } else { n }, fmt))
}
fn classify(s: &str) -> Option<(f64, String)> {
    if let Some(n) = bare(s) {
        let fmt = if s.contains(',') {
            if s.contains('.') { "#,##0.00" } else { "#,##0" }.to_owned()
        } else if let Some((_, frac)) = s
            .split_once('.')
            .filter(|(_, f)| f.ends_with('0') && !f.contains(['e', 'E']))
        {
            format!("0.{}", "0".repeat(frac.len()))
        } else {
            "General".into()
        };
        return Some((n, fmt));
    }
    if let Some(part) = s.strip_suffix('%') {
        let part = part.strip_suffix(is_js_space).unwrap_or(part);
        if part.contains(['e', 'E']) {
            return None;
        }
        let n = bare(part)? / 100.;
        let digits = part.split_once('.').map_or(0, |(_, f)| f.len());
        let precision = (digits + 2).min(100);
        let fmt = if digits == 0 {
            "0%".into()
        } else {
            format!("0.{}%", "0".repeat(digits))
        };
        return Some((format!("{n:.precision$}").parse().ok()?, fmt));
    }
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let sym = unsigned.chars().next()?;
    if "$¥￥€£".contains(sym) {
        let part = unsigned.strip_prefix(sym)?;
        return currency(
            sym,
            part.strip_prefix(is_js_space).unwrap_or(part),
            s.starts_with('-'),
        );
    }
    let sym = s.chars().next_back()?;
    if "\u{5143}€$".contains(sym) {
        let part = s.strip_suffix(sym)?;
        return currency(sym, part.strip_suffix(is_js_space).unwrap_or(part), false);
    }
    None
}
pub fn parse(s: &str) -> Value {
    match classify(trim(s)) {
        Some((n, fmt)) => json!({"kind":"number","value":n,"numFmt":fmt}),
        None => json!({"kind":"text","text":s}),
    }
}
