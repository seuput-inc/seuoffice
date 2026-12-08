//! Drop stale calculation chains after worksheet or sheet-set changes.
use super::{
    package::PackageEditor,
    xml::{JsonExt, is_match, regex, replace_first, splice},
};
use serde_json::Value;
use std::collections::HashSet;

fn strip_first(xml: &str, pattern: &str) -> Result<String, String> {
    replace_first(xml, pattern, "")
}
/// Gateway stage 1841–1869, after worksheet parts are written.
pub(super) fn remove_stale_chain(
    pkg: &mut PackageEditor<'_>,
    request: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let changed_sheets = request.non_null("sheetPlan").is_some_and(|plan| {
        !plan.arr_or_empty("additions").is_empty()
            || !plan.arr_or_empty("removals").is_empty()
            || plan.is_true("orderChanged")
    });
    if !(changed_sheets || touched.iter().any(|p| p.starts_with("xl/worksheets/")))
        || !pkg.has("xl/calcChain.xml")?
    {
        return Ok(());
    }
    pkg.remove("xl/calcChain.xml");
    for (path, pat) in [
        (
            "[Content_Types].xml",
            r#"<Override\b[^>]*PartName="/xl/calcChain\.xml"[^>]*/>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationship\b[^>]*Target="calcChain\.xml"[^>]*/>"#,
        ),
    ] {
        let xml = pkg.read_text(path)?;
        let stripped = strip_first(&xml, pat)?;
        pkg.write_if_changed(path, &xml, stripped, touched)?;
    }
    Ok(())
}
/// Force Excel to recalculate cached formulas when opening the saved workbook.
pub(super) fn ensure_full_calc(xml: &str) -> Result<String, String> {
    if is_match(xml, r#"<calcPr\b[^>]*\bfullCalcOnLoad="1""#)? {
        return Ok(xml.to_owned());
    }
    if let Some(found) = regex(r"<calcPr\b([^>]*?)(\/?>)")?
        .try_exec(xml)
        .map_err(|e| e.to_string())?
    {
        let attributes = strip_first(found.get(1).unwrap_or(""), r#"\s*fullCalcOnLoad="[^"]*""#)?;
        return Ok(splice(
            xml,
            found.start(),
            found.end(),
            &format!(
                "<calcPr{attributes} fullCalcOnLoad=\"1\"{}",
                found.get(2).unwrap_or("")
            ),
        ));
    }
    if is_match(xml, r"<calcPr\b")? {
        return Ok(xml.to_owned());
    }
    let anchor = if xml.contains("</definedNames>") {
        "</definedNames>"
    } else {
        "</sheets>"
    };
    Ok(xml.replacen(
        anchor,
        &format!("{anchor}<calcPr fullCalcOnLoad=\"1\"/>"),
        1,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_only_first_calculation_chain_declaration() {
        let input = r#"<Types><Override PartName="/xl/calcChain.xml"/><Override PartName="/other"/></Types>"#;
        assert_eq!(
            strip_first(
                input,
                r#"<Override\b[^>]*PartName="/xl/calcChain\.xml"[^>]*/>"#
            )
            .unwrap(),
            r#"<Types><Override PartName="/other"/></Types>"#
        );
    }
}
