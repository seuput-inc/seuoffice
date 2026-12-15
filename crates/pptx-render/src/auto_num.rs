//! ST_TextAutonumberScheme bullet labels.
use crate::wire::{Host, arg};
use jscompat::number_to_string;
use serde_json::Value;

fn roman(mut n: f64) -> String {
    if n > 3999. {
        return number_to_string(n.trunc());
    }
    let mut out = String::new();
    for (v, glyph) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while n >= v as f64 {
            out.push_str(glyph);
            n -= v as f64;
        }
    }
    out
}

fn alpha(mut n: f64) -> String {
    if n > 1_000_000. {
        return number_to_string(n.trunc());
    }
    let mut out = String::new();
    while n > 0. {
        n -= 1.;
        out.insert(0, char::from((97. + n % 26.) as u8));
        n = (n / 26.).floor();
    }
    out
}

fn east_asian(n: f64) -> String {
    let digit = |d: f64| {
        if d.fract() == 0. {
            "\u{3007}\u{4e00}\u{4e8c}\u{4e09}\u{56db}\u{4e94}\u{516d}\u{4e03}\u{516b}\u{4e5d}"
                .chars()
                .nth(d as usize)
                .map(|c| c.to_string())
                .unwrap_or_default()
        } else {
            "undefined".into()
        }
    };
    if n < 10. {
        return digit(n);
    }
    if n >= 100. {
        return number_to_string(n);
    }
    let tens = if n < 20. {
        String::new()
    } else {
        digit((n / 10.).floor())
    };
    let ones = if n % 10. == 0. {
        String::new()
    } else {
        digit(n % 10.)
    };
    format!("{tens}\u{5341}{ones}")
}

pub fn format(n: f64, t: &str) -> Result<String, String> {
    let n = n.max(1.);
    if t.starts_with("circleNum") {
        if n > 20. {
            return Ok(number_to_string(n));
        }
        if n.fract() != 0. {
            return Err("Invalid code point".into());
        }
        let base = if t != "circleNumWdBlackPlain" {
            0x245f
        } else if n <= 10. {
            0x2775
        } else {
            0x24eb - 11
        };
        return char::from_u32(base + n as u32)
            .map(|c| c.to_string())
            .ok_or_else(|| "Invalid code point".into());
    }
    let mut body = if t.starts_with("alphaLc") || t.starts_with("alphaUc") {
        alpha(n)
    } else if t.starts_with("romanLc") || t.starts_with("romanUc") {
        roman(n)
    } else if t.starts_with("arabicDb") {
        number_to_string(n)
            .chars()
            .map(|d| {
                d.to_digit(10)
                    .and_then(|v| char::from_u32(0xff10 + v))
                    .ok_or("Invalid code point")
            })
            .collect::<Result<String, _>>()?
    } else if t.starts_with("ea1Chs") || t.starts_with("ea1Cht") {
        east_asian(n)
    } else {
        number_to_string(n)
    };
    if t.starts_with("alphaUc") || t.starts_with("romanUc") {
        body.make_ascii_uppercase()
    }
    if t.ends_with("ParenBoth") {
        body.insert(0, '(');
        body.push(')')
    } else if t.ends_with("ParenR") {
        body.push(')')
    } else if !t.ends_with("Plain") {
        body.push('.')
    }
    Ok(body)
}

pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    if name != "formatAutoNum" {
        return None;
    }
    let n = jscompat::js_f64(arg(args, 0)).unwrap_or(1.);
    Some(format(n, arg(args, 1).as_str().unwrap_or("arabicPeriod")).map(Value::String))
}
