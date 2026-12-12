//! Allocate added sheet identities and seed blank or safely cloned parts.
use super::{
    package::PackageEditor,
    state::{PlannerState, SheetAllocation, resolve_worksheet_path},
    xml::{self, JsonExt, is_match, regex, rels_path, replace_matches},
};
use serde_json::Value;
use std::collections::HashSet;

const BLANK: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><dimension ref=\"A1\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetData/></worksheet>";
const SHEET_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
fn replace_with_group(xml: &str, pattern: &str) -> Result<String, String> {
    replace_matches(xml, pattern, |_, g| Ok(g[0].unwrap_or("").to_owned()))
}
fn clone_rels(rels: &str, name: &str) -> Result<(Option<String>, bool), String> {
    let mut dropped = false;
    let result = replace_matches(
        rels,
        r#"<Relationship\b[^>]*?\bType="([^"]+)"[^>]*?/>\s*"#,
        |whole, g| {
            let kind = g[0].unwrap_or("");
            if !kind.ends_with("/hyperlink") && !kind.ends_with("/printerSettings") {
                return Err(format!(
                    "Sheet \"{name}\" carries charts, images, tables, or comments — duplicating it is not supported yet."
                ));
            }
            if kind.ends_with("/printerSettings") {
                dropped = true;
                Ok(String::new())
            } else {
                Ok(whole.to_owned())
            }
        },
    )?;
    Ok((
        is_match(&result, r"<Relationship\b")?.then_some(result),
        dropped,
    ))
}
fn check_scoped_names(workbook: &str, name: &str) -> Result<(), String> {
    let index = xml::root_elements(workbook, "sheet")?
        .iter()
        .filter(|sheet| sheet.attribute("name").is_some())
        .position(|sheet| sheet.attribute("name") == Some(name))
        .ok_or_else(|| format!("Sheet \"{name}\" was not found in the workbook."))?;
    // Excel's filter name repeats the range already copied with autoFilter.
    // Other local names could change how formulas on the copy resolve.
    if xml::root_elements(workbook, "definedName")?
        .iter()
        .any(|defined| {
            defined
                .attribute("localSheetId")
                .and_then(|id| id.parse::<usize>().ok())
                == Some(index)
                && defined.attribute("name") != Some("_xlnm._FilterDatabase")
        })
    {
        return Err(format!(
            "Sheet \"{name}\" has sheet-scoped defined names — duplicating it is not supported yet."
        ));
    }
    Ok(())
}
/// Gateway stages 1238–1273. Allocations are stored in original addition order.
pub(super) fn allocate(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    request: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(plan) = request.non_null("sheetPlan") else {
        return Ok(());
    };
    let additions = plan.req_arr("additions", "sheetPlan.additions must be an array")?;
    if additions.is_empty() {
        return Ok(());
    }
    let workbook = pkg.read_text("xl/workbook.xml")?;
    let rels = pkg.read_text("xl/_rels/workbook.xml.rels")?;
    let bump = |s: &str, err: &str| {
        s.parse::<u64>()
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| err.to_owned())
    };
    let mut next_part = 1u64;
    for path in pkg.paths()? {
        if let Some(num) = path
            .strip_prefix("xl/worksheets/sheet")
            .and_then(|s| s.strip_suffix(".xml"))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            next_part = next_part.max(bump(num, "Worksheet part number overflow.")?);
        }
    }
    let mut next_id = 1u64;
    for found in regex(r#"<sheet\b(?:"[^"]*"|'[^']*'|[^>"'])*?\bsheetId="([0-9]+)""#)?
        .try_find_iter(&workbook)
    {
        let num = found.map_err(|e| e.to_string())?.get(1).unwrap_or("");
        next_id = next_id.max(bump(num, "Sheet ID overflow.")?);
    }
    let mut used = HashSet::new();
    for found in regex(r#"\bId\s*=\s*(["'])rId(\d+)\1"#)?.try_find_iter(&rels) {
        if let Some(number) = found.map_err(|e| e.to_string())?.get(2) {
            used.insert(format!("rId{number}"));
        }
    }
    let (mut candidate, mut updated) = (1u64, rels.as_ref().clone());
    for addition in additions {
        let name = addition.req_str("name", "Added sheet has no name.")?;
        while used.contains(&format!("rId{candidate}")) {
            candidate = candidate
                .checked_add(1)
                .ok_or("Relationship ID overflow.")?;
        }
        let relationship_id = format!("rId{candidate}");
        used.insert(relationship_id.clone());
        let path = format!("xl/worksheets/sheet{next_part}.xml");
        let addition_xml = format!(
            "<Relationship Id=\"{relationship_id}\" Type=\"{SHEET_REL}\" Target=\"{}\"/>",
            &path[3..]
        );
        if !updated.contains("</Relationships>") {
            return Err("The workbook has no relationships part.".into());
        }
        updated = updated.replacen(
            "</Relationships>",
            &format!("{addition_xml}</Relationships>"),
            1,
        );
        state.additions.push(SheetAllocation {
            name: name.into(),
            path,
            sheet_id: next_id,
            relationship_id,
        });
        next_part = next_part
            .checked_add(1)
            .ok_or("Worksheet part number overflow.")?;
        next_id = next_id.checked_add(1).ok_or("Sheet ID overflow.")?;
    }
    pkg.write_touched("xl/_rels/workbook.xml.rels", updated, touched)?;
    for (addition, allocation) in additions.iter().zip(&state.additions) {
        let Some(source) = addition.str_f("sourceSheetName") else {
            pkg.add(&allocation.path, BLANK.into());
            continue;
        };
        let source_path = resolve_worksheet_path(pkg, source)?;
        if !pkg.can_patch(&source_path)? {
            return Err(format!(
                "{source_path} is too large to load — duplicating \"{source}\" cannot be saved."
            ));
        }
        check_scoped_names(&workbook, source)?;
        let xml = pkg.read_text(&source_path)?;
        let mut clone = replace_with_group(&xml, r#"(<sheetView\b[^>]*?)\s+tabSelected="[^"]*""#)?;
        let source_rels_path = rels_path(&source_path);
        if let Some(source_rels) = pkg.read_optional(&source_rels_path)? {
            let (copy, printer) = clone_rels(&source_rels, source)?;
            if printer {
                clone = replace_with_group(&clone, r#"(<pageSetup\b[^>]*?)\s+r:id="[^"]*""#)?;
            }
            if let Some(copy) = copy {
                pkg.add(&rels_path(&allocation.path), copy);
            }
        }
        pkg.add(&allocation.path, clone);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::package::MemSource;
    use super::*;
    #[test]
    fn copies_auto_filter_criteria_with_a_filter_database_name() {
        let sheet = r#"<worksheet><sheetData/><autoFilter ref="A1:B8"><filterColumn colId="0"><filters><filter val="Open"/></filters></filterColumn></autoFilter></worksheet>"#;
        let mut source = MemSource::new([
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">Data!$A$1:$B$8</definedName></definedNames></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut state = PlannerState::new(&mut pkg).unwrap();
        allocate(
            &mut pkg,
            &mut state,
            &serde_json::json!({"sheetPlan":{"additions":[{"name":"Data (2)","sourceSheetName":"Data"}]}}),
            &mut HashSet::new(),
        )
        .unwrap();
        assert_eq!(
            pkg.read_text("xl/worksheets/sheet2.xml").unwrap().as_str(),
            sheet
        );
    }
    #[test]
    fn other_scoped_names_still_block_only_their_own_sheet() {
        let workbook = r#"<workbook><sheets><sheet name="Data"/><sheet name="Other"/></sheets>
            <definedNames>
                <definedName localSheetId="0" name="_xlnm._FilterDatabase">Data!$A$1:$B$8</definedName>
                <definedName localSheetId='0' name='Total'>Data!$B$8</definedName>
            </definedNames></workbook>"#;
        assert!(check_scoped_names(workbook, "Data").is_err());
        check_scoped_names(workbook, "Other").unwrap();
    }
    #[test]
    fn refuses_to_clone_relationships_that_cannot_be_shared() {
        let input = r#"<Relationships><Relationship Id="rId1" Type="http://x/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#;
        assert!(
            clone_rels(input, "A")
                .unwrap_err()
                .contains("duplicating it is not supported")
        );
    }
    #[test]
    fn clone_drops_printer_settings_and_preserves_hyperlinks() {
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/hyperlink" Target="https://example.test"/><Relationship Id="rId2" Type="http://x/printerSettings" Target="../printerSettings/a.bin"/></Relationships>"#;
        let mut source = MemSource::new([
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetViews><sheetView tabSelected="1"/></sheetViews><sheetData/><pageSetup r:id="rId2"/></worksheet>"#,
            ),
            ("xl/worksheets/_rels/sheet1.xml.rels", rels),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut state = PlannerState::new(&mut pkg).unwrap();
        let mut touched = HashSet::new();
        allocate(
            &mut pkg,
            &mut state,
            &serde_json::json!({"sheetPlan":{"additions":[{"name":"B","sourceSheetName":"A"}]}}),
            &mut touched,
        )
        .unwrap();
        assert_eq!(state.additions[0].path, "xl/worksheets/sheet2.xml");
        let cloned = pkg.read_text("xl/worksheets/sheet2.xml").unwrap();
        assert!(!cloned.contains("tabSelected"));
        assert!(!cloned.contains("r:id=\"rId2\""));
        let cloned_rels = pkg
            .read_text("xl/worksheets/_rels/sheet2.xml.rels")
            .unwrap();
        assert!(cloned_rels.contains("/hyperlink"));
        assert!(!cloned_rels.contains("/printerSettings"));
    }
}
