//! Normalize a document-space length, including the sign and JS tie rule.
pub fn is_length(key: &str, parent: Option<&str>) -> bool {
    key.ends_with("Emu")
        || matches!(key, "x" | "y" | "cx" | "cy" | "dx" | "dy")
        || (matches!(key, "l" | "t" | "r" | "b") && matches!(parent, Some("insets" | "insetsEmu")))
}

pub fn parse(text: &str) -> Option<f64> {
    let text = jscompat::trim(text);
    let split = text.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, suffix) = text.split_at_checked(split)?;
    if suffix.len() > 3 {
        return None;
    }
    let factor = match suffix.to_ascii_lowercase().as_str() {
        "emu" => 1.,
        "in" => 914400.,
        "cm" => 360000.,
        "mm" => 36000.,
        "pt" => 12700.,
        "pc" => 152400.,
        "px" => 9525.,
        _ => return None,
    };
    let number = jscompat::trim(number);
    let unsigned = number.strip_prefix('-').unwrap_or(number);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !unsigned.split_once('.').map_or_else(
        || digits(unsigned),
        |(whole, part)| digits(whole) && digits(part),
    ) {
        return None;
    }
    let emu = jscompat::math_round(jscompat::to_number(number) * factor);
    emu.is_finite().then_some(emu)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_invalid_decimals() {
        assert_eq!(parse(" 2.54 CM\u{feff}"), Some(914400.));
        assert_eq!(parse("-1.5emu"), Some(-1.));
        for invalid in ["+.1cm", ".3cm", "1.cm", "1e2pt", "1.emu", "2\u{85}px"] {
            assert!(parse(invalid).is_none());
        }
    }
}
