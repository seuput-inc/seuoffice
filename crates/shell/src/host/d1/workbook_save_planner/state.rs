//! Shared workbook and worksheet state for interleaved save stages.
use super::package::PackageEditor;
use super::xml::{JsonExt, is_match, root_elements, sheet_rel_id};
use serde_json::Value;
use std::sync::Arc;

pub(super) struct SheetAllocation {
    pub name: String,
    pub path: String,
    pub sheet_id: u64,
    pub relationship_id: String,
}

pub(super) struct Worksheet {
    pub name: String,
    pub path: String,
    pub xml: Arc<String>,
}
pub(super) struct PlannerState {
    /// Added sheets in allocation order, with their workbook identities.
    pub additions: Vec<SheetAllocation>,
    /// Sheets participating in mutation, in first-use order.
    pub worksheets: Vec<Worksheet>,
    pub workbook_original: Arc<String>,
    pub workbook_xml: Arc<String>,
}
impl PlannerState {
    pub fn new(pkg: &mut PackageEditor<'_>) -> Result<Self, String> {
        let original = pkg.read_text("xl/workbook.xml")?;
        Ok(Self {
            additions: Vec::new(),
            worksheets: Vec::new(),
            workbook_original: original.clone(),
            workbook_xml: original,
        })
    }
    pub fn worksheet(&self, name: &str) -> Option<&Worksheet> {
        self.worksheets.iter().find(|sheet| sheet.name == name)
    }
    pub fn worksheet_mut(&mut self, name: &str) -> Option<&mut Worksheet> {
        self.worksheets.iter_mut().find(|sheet| sheet.name == name)
    }
    pub fn path_for(&self, pkg: &mut PackageEditor<'_>, name: &str) -> Result<String, String> {
        if let Some(sheet) = self.additions.iter().find(|sheet| sheet.name == name) {
            return Ok(sheet.path.clone());
        }
        resolve_worksheet_path(pkg, name)
    }
    pub fn load_sheet(&mut self, pkg: &mut PackageEditor<'_>, name: &str) -> Result<(), String> {
        if self.worksheet(name).is_some() {
            return Ok(());
        }
        let path = self.path_for(pkg, name)?;
        let xml = pkg.read_text(&path)?;
        if !xml.contains("<sheetData") {
            return Err(format!(
                "{path} (sheet \"{name}\") has no sheetData element — {} characters read.",
                xml.encode_utf16().count()
            ));
        }
        pkg.release_source_text(&path);
        self.worksheets.push(Worksheet {
            name: name.to_owned(),
            path,
            xml,
        });
        Ok(())
    }
    /// Apply a worksheet XML rewrite for each entry of `request[key]`.
    pub fn patch_sheets(
        &mut self,
        request: &Value,
        key: &str,
        missing_err: Option<&str>,
        mut edit: impl FnMut(&str, &Value) -> Result<String, String>,
    ) -> Result<(), String> {
        for item in request.arr_or_empty(key) {
            let name = match (item.str_f("sheetName"), missing_err) {
                (Some(name), _) => name,
                (None, Some(err)) => return Err(err.to_owned()),
                (None, None) => continue,
            };
            if let Some(sheet) = self.worksheet_mut(name) {
                sheet.xml = Arc::new(edit(&sheet.xml, item)?);
            }
        }
        Ok(())
    }
    /// Load every sheet that the later worksheet stages mutate, in gateway order.
    pub fn load_referenced_sheets(
        &mut self,
        pkg: &mut PackageEditor<'_>,
        request: &Value,
    ) -> Result<(), String> {
        const FIELDS: &str = "edits formulaValues bulkConstantFills structuralOps filterStates hyperlinkEdits cfStates dvStates sheetProtections tabColorStates pageSetupStates protectedRangeStates";
        for field in FIELDS.split_ascii_whitespace() {
            for value in request.opt_arr(field)? {
                let name = value
                    .str_f("sheetName")
                    .ok_or_else(|| format!("{field} has no sheetName"))?;
                self.load_sheet(pkg, name)?;
            }
        }
        Ok(())
    }
    /// Commit the in-memory worksheet mutations in their original loading order.
    pub fn flush_worksheets(
        &mut self,
        pkg: &mut PackageEditor<'_>,
        touched: &mut std::collections::HashSet<String>,
    ) -> Result<(), String> {
        for sheet in std::mem::take(&mut self.worksheets) {
            if self
                .additions
                .iter()
                .any(|addition| addition.name == sheet.name)
            {
                pkg.add_shared(&sheet.path, sheet.xml);
            } else {
                pkg.write_shared(&sheet.path, sheet.xml)?;
            }
            touched.insert(sheet.path);
        }
        Ok(())
    }
}
pub(in crate::host::d1) fn resolve_rel_target(
    from_part: &str,
    target: &str,
) -> Result<String, String> {
    let raw = target
        .trim_matches(jscompat::is_js_space)
        .split('#')
        .next()
        .unwrap_or("");
    let bytes = raw.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return Err("Invalid OPC relationship target.".into());
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    let decoded = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| "Invalid OPC relationship target.")?;
    if decoded.is_empty()
        || decoded.contains('\0')
        || decoded.starts_with("//")
        || decoded.starts_with('\\')
        || is_match(&decoded, r"^[A-Za-z][A-Za-z0-9+.-]*:")?
    {
        return Err("Invalid OPC relationship target.".into());
    }
    let base = from_part.replace('\\', "/");
    let mut base_parts: Vec<&str> = base.split('/').collect();
    base_parts.pop();
    let mut parts: Vec<String> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        base_parts
            .into_iter()
            .filter(|part| !part.is_empty() && *part != ".")
            .map(str::to_owned)
            .collect()
    };
    for part in decoded.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err("Invalid OPC relationship target.".into());
                }
            }
            part => parts.push(part.to_owned()),
        }
    }
    if parts.is_empty() {
        Err("Invalid OPC relationship target.".into())
    } else {
        Ok(parts.join("/"))
    }
}
/// The entries a relationship target may name, read the way a part name
/// must be written (OPC part names): a target with a backslash, an empty
/// segment, a segment ending in a dot, a last segment that is `.` or `..` (a
/// folder, not a part), a percent-encoded slash, a fragment or query, or
/// whitespace is refused, as is everything `resolve_rel_target` refuses. A
/// percent-encoded name is looked up first as written, then decoded as
/// `resolve_rel_target` reads it. Callers that must not take a malformed
/// target for a missing part use this.
pub(in crate::host::d1) fn resolve_part_name_targets(
    from_part: &str,
    target: &str,
) -> Result<Vec<String>, String> {
    let invalid = || Err("Invalid OPC relationship target.".to_string());
    let lower = target.to_ascii_lowercase();
    if target.is_empty()
        || target
            .chars()
            .any(|c| matches!(c, '\\' | '#' | '?') || c.is_whitespace() || c.is_control())
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return invalid();
    }
    let decoded = resolve_rel_target(from_part, target)?;
    // an absolute target starts with one empty segment before its first slash
    let path = target.strip_prefix('/').unwrap_or(target);
    let segments: Vec<&str> = path.split('/').collect();
    if matches!(segments.last(), Some(&"." | &".."))
        || segments.iter().any(|segment| {
            segment.is_empty() || (segment.ends_with('.') && *segment != "." && *segment != "..")
        })
    {
        return invalid();
    }
    let mut written: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        let mut base: Vec<&str> = from_part
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .collect();
        base.pop();
        base
    };
    for segment in segments {
        match segment {
            "." => {}
            ".." => {
                written.pop();
            }
            segment => written.push(segment),
        }
    }
    let written = written.join("/");
    Ok(if written == decoded {
        vec![decoded]
    } else {
        vec![written, decoded]
    })
}
/// Resolve the original name through workbook.xml and its relationship part.
pub(super) fn resolve_worksheet_path(
    pkg: &mut PackageEditor<'_>,
    sheet_name: &str,
) -> Result<String, String> {
    let workbook = pkg.read_text("xl/workbook.xml")?;
    let relationship = root_elements(&workbook, "sheet")?
        .into_iter()
        .find(|el| el.attribute("name") == Some(sheet_name))
        .and_then(|el| sheet_rel_id(&el))
        .ok_or_else(|| format!("Sheet \"{sheet_name}\" was not found in workbook.xml."))?;
    let rels = pkg.read_text("xl/_rels/workbook.xml.rels")?;
    for rel in root_elements(&rels, "Relationship")? {
        if rel.attribute("Id") != Some(relationship.as_str()) {
            continue;
        }
        let target = rel
            .attribute("Target")
            .filter(|t| !t.is_empty())
            .ok_or_else(|| format!("Relationship {relationship} was not found."))?;
        let target = target
            .strip_prefix("/xl/")
            .or_else(|| target.strip_prefix("xl/"))
            .unwrap_or(target);
        return resolve_rel_target("xl/workbook.xml", target);
    }
    Err(format!("Relationship {relationship} was not found."))
}

#[cfg(test)]
mod tests {
    use super::super::package::MemSource;
    use super::*;
    #[test]
    fn resolves_decoded_sheet_name_and_unordered_relationship() {
        let mut source = MemSource::new([
            (
                "xl/workbook.xml",
                "<workbook><sheets><sheet name=\"A&gt;B\" q:id=\"rId7\"/></sheets></workbook>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Target=\"worksheets/sheet%201.xml\" Id=\"rId7\"/></Relationships>",
            ),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        assert_eq!(
            resolve_worksheet_path(&mut pkg, "A>B").unwrap(),
            "xl/worksheets/sheet 1.xml"
        );
    }
    #[test]
    fn relationship_target_blocks_escape_and_decodes_segments() {
        assert_eq!(
            resolve_rel_target("xl/workbook.xml", "worksheets/sheet%201.xml").unwrap(),
            "xl/worksheets/sheet 1.xml"
        );
        assert!(resolve_rel_target("xl/workbook.xml", "../../outside.xml").is_err());
        assert!(resolve_rel_target("xl/workbook.xml", "https://example.test/x").is_err());
        assert!(resolve_rel_target("xl/workbook.xml", "bad%zz").is_err());
    }
}
