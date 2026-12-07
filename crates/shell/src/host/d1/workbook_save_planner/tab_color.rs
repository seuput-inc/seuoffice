//! Worksheet tab color mutation, preserving other sheet properties.
use super::{
    state::PlannerState,
    xml::{JsonExt, find_cap, find_span, insert_at, is_match, replace_first, splice},
};
use serde_json::Value;

const SHEET_PR: &str = r"<sheetPr\b[^>]*\/>|<sheetPr\b[^>]*>[\s\S]*?<\/sheetPr>";
const TAB_COLOR: &str = r"<tabColor\b[^>]*\/>|<tabColor\b[^>]*>[\s\S]*?<\/tabColor>";

fn apply_color(xml: &str, color: Option<&str>) -> Result<String, String> {
    let rgb = color
        .map(|color| {
            let hex = color.trim_matches(jscompat::is_js_space);
            let hex = hex.strip_prefix('#').unwrap_or(hex);
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                Err(format!("Unsupported tab color \"{color}\"."))
            } else {
                Ok(format!("FF{}", hex.to_ascii_uppercase()))
            }
        })
        .transpose()?;
    let existing = find_span(xml, SHEET_PR)?;
    let Some(rgb) = rgb else {
        let Some((a, b)) = existing else {
            return Ok(xml.to_owned());
        };
        let stripped = replace_first(&xml[a..b], TAB_COLOR, "")?;
        let remove = find_cap(&stripped, r"^<sheetPr\b([^>]*)>\s*<\/sheetPr>$", 1)?
            .is_some_and(|attrs| attrs.trim_matches(jscompat::is_js_space).is_empty());
        return Ok(splice(xml, a, b, if remove { "" } else { &stripped }));
    };
    let element = format!("<tabColor rgb=\"{rgb}\"/>");
    let Some((a, b)) = existing else {
        return Ok(match find_span(xml, r"<worksheet\b[^>]*>")? {
            Some((_, end)) => insert_at(xml, end, &format!("<sheetPr>{element}</sheetPr>")),
            None => xml.to_owned(),
        });
    };
    let sheet = &xml[a..b];
    let next = if is_match(sheet, TAB_COLOR)? {
        replace_first(sheet, TAB_COLOR, &element)?
    } else if let Some(open) = sheet.strip_suffix("/>") {
        format!("{open}>{element}</sheetPr>")
    } else if let Some((_, end)) = find_span(sheet, r"<sheetPr\b[^>]*>")? {
        insert_at(sheet, end, &element)
    } else {
        return Ok(xml.to_owned());
    };
    Ok(splice(xml, a, b, &next))
}

pub(super) fn apply(state: &mut PlannerState, request: &Value) -> Result<(), String> {
    state.patch_sheets(request, "tabColorStates", None, |xml, item| {
        apply_color(xml, item.str_f("color"))
    })
}

#[cfg(test)]
mod tests {
    use super::apply_color;
    #[test]
    fn replaces_removes_and_inserts_tab_color() {
        assert_eq!(
            apply_color(
                "<worksheet><sheetPr><outlinePr/></sheetPr></worksheet>",
                Some("#aabbcc")
            )
            .unwrap(),
            "<worksheet><sheetPr><tabColor rgb=\"FFAABBCC\"/><outlinePr/></sheetPr></worksheet>"
        );
        assert_eq!(
            apply_color(
                "<worksheet><sheetPr><tabColor rgb=\"FF000000\"/></sheetPr></worksheet>",
                None
            )
            .unwrap(),
            "<worksheet></worksheet>"
        );
        assert_eq!(
            apply_color(
                "<worksheet><sheetPr codeName=\"x\"/></worksheet>",
                Some("112233")
            )
            .unwrap(),
            "<worksheet><sheetPr codeName=\"x\"><tabColor rgb=\"FF112233\"/></sheetPr></worksheet>"
        );
        assert!(apply_color("<worksheet/>", Some("blue")).is_err());
    }
}
