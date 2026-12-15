use super::*;
use jscompat::{math_round, number_to_string, try_js_regex};

fn slot(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "lt1" | "bg1" | "background1" => Some(0),
        "dk1" | "tx1" | "text1" => Some(1),
        "lt2" | "bg2" | "background2" => Some(2),
        "dk2" | "tx2" | "text2" => Some(3),
        "hlink" | "hyperlink" => Some(10),
        "folhlink" | "followedhyperlink" => Some(11),
        s => s
            .strip_prefix("accent")
            .filter(|v| v.len() == 1)?
            .parse::<u8>()
            .ok()
            .filter(|v| (1..=6).contains(v))
            .map(|v| v + 3),
    }
}

fn valid(s: &str) -> bool {
    s.len() == 7
        && s.strip_prefix('#')
            .is_some_and(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn normalize(value: &Value) -> Reply {
    let (theme, tint) = if let Some(input) = value.as_str() {
        let s = trim(input);
        if valid(s) {
            return Ok(Value::String(s.to_ascii_uppercase()));
        }
        let invalid = || format!("Unknown color \"{input}\"");
        let m = try_js_regex!(r"^([A-Za-z0-9]+)(?:\s*([+-])\s*(\d{1,3})%)?$")
            .try_exec(s)
            .map_err(|e| e.to_string())?
            .ok_or_else(invalid)?;
        let theme = m.get(1).and_then(slot).ok_or_else(invalid)?;
        let tint = m.get(3).map_or(0., to_number) / 100.;
        (theme, if m.get(2) == Some("-") { -tint } else { tint })
    } else {
        let theme = &value["theme"];
        let n = theme.as_str().and_then(slot).or_else(|| {
            js_number(theme)
                .filter(|n| n.fract() == 0. && (0.0..=11.).contains(n))
                .map(|n| n as u8)
        });
        (
            n.ok_or_else(|| {
                format!(
                    "Unknown theme color \"{}\"",
                    Cell::from_json(theme).js_string()
                )
            })?,
            js_number(&value["tint"]).unwrap_or_default(),
        )
    };
    if tint == 0. {
        return Ok(json!({"theme":theme}));
    }
    if !(-1.0..=1.0).contains(&tint) {
        return Err(format!("Tint {} is outside -1..1", number_to_string(tint)));
    }
    Ok(json!({"theme":theme,"tint":num(math_round(tint*1e6)/1e6)}))
}

// ECMA-376 tint changes HLS luminance. Excel truncates the RGB channels.
pub(super) fn tint(hex: &str, t: f64) -> String {
    if !valid(hex) {
        return "#000000".into();
    }
    if t == 0. {
        return hex.to_ascii_uppercase();
    }
    let rgb = hex
        .strip_prefix('#')
        .and_then(|v| u32::from_str_radix(v, 16).ok())
        .unwrap_or_default();
    let [r, g, b] = [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 255u32) / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.;
    let d = max - min;
    let s = if d == 0. {
        0.
    } else if l > 0.5 {
        d / (2. - max - min)
    } else {
        d / (max + min)
    };
    let h = if d == 0. {
        0.
    } else if max == r {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    } / 6.;
    let lum = if t < 0. {
        l * (1. + t)
    } else {
        l * (1. - t) + t
    }
    .clamp(0., 1.);
    let channel = |mut x: f64| {
        let q = if lum < 0.5 {
            lum * (1. + s)
        } else {
            lum + s - lum * s
        };
        let p = 2. * lum - q;
        if x < 0. {
            x += 1.
        }
        if x > 1. {
            x -= 1.
        }
        let v = if s == 0. {
            lum
        } else if x < 1. / 6. {
            p + (q - p) * 6. * x
        } else if x < 0.5 {
            q
        } else if x < 2. / 3. {
            p + (q - p) * (2. / 3. - x) * 6.
        } else {
            p
        };
        (v * 255. + 1e-9).floor() as u8
    };
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(h + 1. / 3.),
        channel(h),
        channel(h - 1. / 3.)
    )
}
