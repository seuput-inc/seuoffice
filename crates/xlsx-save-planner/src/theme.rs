//! Rewrite the workbook's theme palette and Latin font scheme.
use super::{
    package::PackageEditor,
    xml::{JsonExt, escape_quot, regex, splice},
};
use serde_json::Value;
use std::collections::HashSet;

const COLOR_SLOTS: [(&str, usize); 12] = [
    ("dk1", 1),
    ("lt1", 0),
    ("dk2", 3),
    ("lt2", 2),
    ("accent1", 4),
    ("accent2", 5),
    ("accent3", 6),
    ("accent4", 7),
    ("accent5", 8),
    ("accent6", 9),
    ("hlink", 10),
    ("folHlink", 11),
];
fn replace(
    xml: &str,
    pattern: &str,
    replacement: &str,
    captured: bool,
) -> Result<Option<String>, String> {
    let Some(found) = regex(pattern)?.try_exec(xml).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let value = if captured {
        format!(
            "{}{replacement}{}",
            found.get(1).unwrap_or(""),
            found.get(2).unwrap_or("")
        )
    } else {
        replacement.to_owned()
    };
    Ok(Some(splice(xml, found.start(), found.end(), &value)))
}
fn apply(xml: &str, state: &Value) -> Result<String, String> {
    let mut result = xml.to_owned();
    if let Some(colors) = state.get("colors") {
        let values = colors
            .arr_f("values")
            .filter(|v| v.len() == 12)
            .ok_or("A theme palette needs 12 colors.")?;
        for (slot, index) in COLOR_SLOTS {
            let raw = values[index].as_str().unwrap_or("");
            let value = raw.strip_prefix('#').unwrap_or(raw);
            if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("Theme color {slot} is not a valid #RRGGBB value."));
            }
            let element = format!(
                "<a:{slot}><a:srgbClr val=\"{}\"/></a:{slot}>",
                value.to_ascii_uppercase()
            );
            result = replace(
                &result,
                &format!(r"<a:{slot}>[\s\S]*?</a:{slot}>"),
                &element,
                false,
            )?
            .ok_or_else(|| format!("The theme has no {slot} color scheme slot."))?;
        }
        let name = escape_quot(colors.str_or("name"));
        result =
            replace(&result, r#"(<a:clrScheme name=")[^"]*(")"#, &name, true)?.unwrap_or(result);
    }
    if let Some(fonts) = state.get("fonts") {
        for (field, tag) in [("major", "majorFont"), ("minor", "minorFont")] {
            let val = escape_quot(fonts.str_or(field));
            result = replace(
                &result,
                &format!(r#"(<a:{tag}>[\s\S]*?<a:latin[^>]*typeface=")[^"]*(")"#),
                &val,
                true,
            )?
            .ok_or("The theme has no font scheme to rewrite.")?;
        }
        let name = escape_quot(fonts.str_or("name"));
        result =
            replace(&result, r#"(<a:fontScheme name=")[^"]*(")"#, &name, true)?.unwrap_or(result);
    }
    Ok(result)
}
pub(super) fn write(
    pkg: &mut PackageEditor<'_>,
    request: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(state) = request.non_null("themeState") else {
        return Ok(());
    };
    let path = "xl/theme/theme1.xml";
    let original = pkg
        .read_optional(path)?
        .ok_or("The workbook has no theme part — theme changes cannot be saved.")?;
    pkg.write_touched(path, apply(&original, state)?, touched)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_missing_font_scheme() {
        assert!(
            apply(
                "<a:theme/>",
                &serde_json::json!({"fonts":{"name":"x","major":"a","minor":"b"}})
            )
            .is_err()
        );
    }
    #[test]
    fn escapes_font_names() {
        let xml = "<a:fontScheme name=\"x\"><a:majorFont><a:latin typeface=\"a\"/></a:majorFont><a:minorFont><a:latin typeface=\"b\"/></a:minorFont></a:fontScheme>";
        let output = apply(
            xml,
            &serde_json::json!({"fonts":{"name":"N","major":"A&B","minor":"C"}}),
        )
        .unwrap();
        assert!(output.contains("typeface=\"A&amp;B\""));
    }
}
