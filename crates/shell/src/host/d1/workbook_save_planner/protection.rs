//! Password-preserving worksheet and workbook protection writers.
use super::{
    state::PlannerState,
    xml::{JsonExt, escape_quot, find_span, insert_at, is_match, replace_first, splice},
};
use serde_json::Value;

const SHEET: &str = r"<sheetProtection\b[^>]*\/>|<sheetProtection\b[^>]*>\s*<\/sheetProtection>";
const WORKBOOK: &str =
    r"<workbookProtection\b[^>]*\/>|<workbookProtection\b[^>]*>\s*<\/workbookProtection>";
const RANGES: &str =
    r"<protectedRanges\b[^>]*\/>|<protectedRanges\b[^>]*>[\s\S]*?<\/protectedRanges>";
const PERMS: &str = "objects scenarios formatCells formatColumns formatRows insertColumns insertRows insertHyperlinks deleteColumns deleteRows selectLockedCells sort autoFilter pivotTables selectUnlockedCells";

fn password_attributes(value: Option<&Value>) -> String {
    let Some(p) = value.filter(|p| !p.is_null()) else {
        return String::new();
    };
    if p.get("legacy").is_some() {
        return format!(" password=\"{}\"", p.str_or("legacy"));
    }
    format!(
        " algorithmName=\"{}\" hashValue=\"{}\" saltValue=\"{}\" spinCount=\"{}\"",
        escape_quot(p.str_or("algorithmName")),
        escape_quot(p.str_or("hashValue")),
        escape_quot(p.str_or("saltValue")),
        p.get("spinCount").map(Value::to_string).unwrap_or_default()
    )
}
fn protection_element(write: &Value) -> String {
    let mut out = format!(
        "<sheetProtection{} sheet=\"1\"",
        password_attributes(write.get("password"))
    );
    let allow = write.get("allow");
    for name in PERMS.split_ascii_whitespace() {
        let default_allowed = matches!(
            name,
            "objects" | "scenarios" | "selectLockedCells" | "selectUnlockedCells"
        );
        let enabled = allow
            .and_then(|v| v.bool_f(name))
            .unwrap_or(matches!(name, "selectLockedCells" | "selectUnlockedCells"));
        if default_allowed && !enabled {
            out.push_str(&format!(" {name}=\"1\""));
        } else if !default_allowed && enabled {
            out.push_str(&format!(" {name}=\"0\""));
        }
    }
    out.push_str("/>");
    out
}
fn apply_sheet(xml: &str, write: &Value) -> Result<String, String> {
    let protected = write
        .as_bool()
        .unwrap_or_else(|| write.is_true("protected"));
    let existing = find_span(xml, SHEET)?;
    if !protected {
        let Some((a, b)) = existing else {
            return Ok(xml.into());
        };
        if !write.is_true("verified") && is_match(&xml[a..b], r#"\b(?:password|hashValue)=""#)? {
            return Err("This sheet is protected with a password — removing its protection is not supported.".into());
        }
        return Ok(splice(xml, a, b, ""));
    }
    let element = (write.get("allow").is_some() || write.get("password").is_some())
        .then(|| protection_element(write));
    if let Some((a, b)) = existing {
        let old = &xml[a..b];
        if let Some(new) = element {
            return Ok(splice(xml, a, b, &new));
        }
        if is_match(old, r#"\bsheet="(?:1|true)""#)? {
            return Ok(xml.into());
        }
        let next = match find_span(old, r#" sheet="[^"]*""#)? {
            Some((x, y)) => splice(old, x, y, " sheet=\"1\""),
            None => old.replacen("<sheetProtection", "<sheetProtection sheet=\"1\"", 1),
        };
        return Ok(splice(xml, a, b, &next));
    }
    let anchor = find_span(xml, r"<sheetCalcPr\b[^>]*\/?>")?
        .or(find_span(xml, r"<\/sheetData>|<sheetData\b[^>]*\/>")?)
        .ok_or("Worksheet has no sheetData element.")?;
    Ok(insert_at(
        xml,
        anchor.1,
        element
            .as_deref()
            .unwrap_or("<sheetProtection sheet=\"1\" objects=\"1\" scenarios=\"1\"/>"),
    ))
}
fn apply_ranges(xml: &str, ranges: &[Value]) -> Result<String, String> {
    let existing = find_span(xml, RANGES)?;
    if let Some((a, b)) = existing
        && is_match(
            &xml[a..b],
            r#"\b(?:password|hashValue)="|securityDescriptor"#,
        )?
    {
        return Err("This sheet has password- or permission-protected edit ranges — editing them is not supported.".into());
    }
    let stripped = existing.map_or_else(|| xml.to_owned(), |(a, b)| splice(xml, a, b, ""));
    if ranges.is_empty() {
        return Ok(stripped);
    }
    let mut element = String::from("<protectedRanges>");
    for range in ranges {
        element.push_str(&format!(
            "<protectedRange sqref=\"{}\" name=\"{}\"{}/>",
            escape_quot(range.str_or("sqref")),
            escape_quot(range.str_or("name")),
            password_attributes(range.get("password"))
        ));
    }
    element.push_str("</protectedRanges>");
    let anchor = find_span(&stripped, r"<sheetProtection\b[^>]*\/?>")?
        .or(find_span(&stripped, r"<sheetCalcPr\b[^>]*\/?>")?)
        .or(find_span(&stripped, r"<\/sheetData>|<sheetData\b[^>]*\/>")?)
        .ok_or("Worksheet has no sheetData element.")?;
    Ok(insert_at(&stripped, anchor.1, &element))
}
pub(super) fn sheets(state: &mut PlannerState, request: &Value) -> Result<(), String> {
    state.patch_sheets(request, "sheetProtections", None, apply_sheet)
}
pub(super) fn ranges(state: &mut PlannerState, request: &Value) -> Result<(), String> {
    state.patch_sheets(request, "protectedRangeStates", None, |xml, item| {
        apply_ranges(xml, item.arr_or_empty("ranges"))
    })
}
pub(super) fn workbook(xml: &str, lock: bool) -> Result<String, String> {
    let existing = find_span(xml, WORKBOOK)?;
    if !lock {
        let Some((a, b)) = existing else {
            return Ok(xml.into());
        };
        let old = &xml[a..b];
        if is_match(old, r#"\bworkbook(?:Password|HashValue)=""#)? {
            return Err("The workbook structure is protected with a password — removing its protection is not supported.".into());
        }
        let stripped = replace_first(old, r#"\s+lockStructure="[^"]*""#, "")?;
        let empty = is_match(
            &stripped,
            r"^<workbookProtection\s*(?:\/>|>\s*<\/workbookProtection>)$",
        )?;
        return Ok(splice(xml, a, b, if empty { "" } else { &stripped }));
    }
    if let Some((a, b)) = existing {
        let old = &xml[a..b];
        if is_match(old, r#"\blockStructure="(?:1|true)""#)? {
            return Ok(xml.into());
        }
        let next = match find_span(old, r#"\s+lockStructure="[^"]*""#)? {
            Some((x, y)) => splice(old, x, y, " lockStructure=\"1\""),
            None => old.replacen(
                "<workbookProtection",
                "<workbookProtection lockStructure=\"1\"",
                1,
            ),
        };
        return Ok(splice(xml, a, b, &next));
    }
    let anchor =
        find_span(xml, r"<bookViews\b|<sheets\b")?.ok_or("Workbook has no sheets element.")?;
    Ok(insert_at(
        xml,
        anchor.0,
        "<workbookProtection lockStructure=\"1\"/>",
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_removal_fails_closed() {
        assert!(
            apply_sheet(
                "<worksheet><sheetData/><sheetProtection password=\"ABCD\"/></worksheet>",
                &serde_json::json!({"protected":false})
            )
            .is_err()
        );
        assert!(apply_ranges("<worksheet><sheetData/><protectedRanges><protectedRange securityDescriptor=\"x\"/></protectedRanges></worksheet>",&[]).is_err());
        assert!(
            workbook(
                "<workbook><workbookProtection workbookPassword=\"ABCD\"/><sheets/></workbook>",
                false
            )
            .is_err()
        );
    }
    #[test]
    fn protection_is_inserted_after_data() {
        assert_eq!(
            apply_sheet(
                "<worksheet><sheetData/></worksheet>",
                &serde_json::json!({"protected":true})
            )
            .unwrap(),
            "<worksheet><sheetData/><sheetProtection sheet=\"1\" objects=\"1\" scenarios=\"1\"/></worksheet>"
        );
    }
    #[test]
    fn verified_unlock_and_permission_preservation() {
        let xml = "<worksheet><sheetData/><sheetProtection password=\"ABCD\" formatCells=\"0\"/></worksheet>";
        assert_eq!(
            apply_sheet(xml, &serde_json::json!({"protected":false,"verified":true})).unwrap(),
            "<worksheet><sheetData/></worksheet>"
        );
        let unchanged = apply_sheet(xml, &serde_json::json!({"protected":true})).unwrap();
        assert!(
            unchanged.contains("password=\"ABCD\"")
                && unchanged.contains("formatCells=\"0\"")
                && unchanged.contains("sheet=\"1\"")
        );
        let workbook_xml = "<workbook><workbookProtection lockWindows=\"1\" lockStructure=\"1\"/><sheets/></workbook>";
        assert_eq!(
            workbook(workbook_xml, false).unwrap(),
            "<workbook><workbookProtection lockWindows=\"1\"/><sheets/></workbook>"
        );
    }
}
