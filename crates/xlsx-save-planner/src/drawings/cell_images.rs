use super::super::{
    package::PackageEditor,
    pivots::{append_relationship, relative_target},
    state::PlannerState,
    xml::{
        JsonExt, REL_NS, XML_DECL, column_index, column_letters, find_all_spans, find_cap,
        find_caps, find_span, insert_at, regex, regex_flags, rels_path, splice,
    },
};
use super::add_media_image;
use serde_json::Value;
use std::collections::HashSet;

const RICH: &str = "http://schemas.microsoft.com/office/spreadsheetml/2017/richdata";
const METADATA: &str = "xl/metadata.xml";
const STRUCTURE: &str = "xl/richData/rdrichvaluestructure.xml";
const VALUES: &str = "xl/richData/rdrichvalue.xml";
const RICH_RELS: &str = "xl/richData/richValueRel.xml";
const META_TYPE: &str = "<metadataType name=\"XLRICHVALUE\" minSupportedVersion=\"120000\" copy=\"1\" pasteAll=\"1\" pasteValues=\"1\" merge=\"1\" splitFirst=\"1\" rowColShift=\"1\" clearFormats=\"1\" clearComments=\"1\" assign=\"1\" coerce=\"1\"/>";
const STRUCTURE_XML: &str = "<s t=\"_localImage\"><k n=\"_rvRel:LocalImageIdentifier\" t=\"i\"/><k n=\"CalcOrigin\" t=\"i\"/></s>";

fn count_part(pkg: &mut PackageEditor<'_>, path: &str, pattern: &str) -> Result<usize, String> {
    match pkg.read_optional(path)? {
        Some(xml) => Ok(find_all_spans(&xml, pattern)?.len()),
        None => Ok(0),
    }
}
fn bump_tag(tag: &str, delta: usize) -> Result<String, String> {
    if let Some(hit) = regex(r#"\bcount="(\d+)""#)?
        .try_find_iter(tag)
        .next()
        .transpose()
        .map_err(|e| e.to_string())?
    {
        let n = hit
            .get(1)
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or("Invalid count.")?;
        Ok(splice(
            tag,
            hit.start(),
            hit.end(),
            &format!("count=\"{}\"", n + delta),
        ))
    } else {
        Ok(insert_at(
            tag,
            tag.len() - 1,
            &format!(" count=\"{delta}\""),
        ))
    }
}
fn append_counted(
    xml: &str,
    tag: &str,
    records: &str,
    delta: usize,
    message: &str,
) -> Result<String, String> {
    let (a, b) = find_span(xml, &format!(r"<{tag}\b[^>]*>"))?.ok_or_else(|| message.to_owned())?;
    let mut out = splice(xml, a, b, &bump_tag(&xml[a..b], delta)?);
    let at = out
        .find(&format!("</{tag}>"))
        .ok_or_else(|| message.to_owned())?;
    out.insert_str(at, records);
    Ok(out)
}
fn value_bk(index: usize) -> String {
    format!(
        "<bk><extLst><ext uri=\"{{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}}\"><xlrd:rvb i=\"{index}\"/></ext></extLst></bk>"
    )
}
fn metadata_new(indexes: &[usize]) -> String {
    let future: String = indexes.iter().map(|i| value_bk(*i)).collect();
    let values: String = (0..indexes.len())
        .map(|i| format!("<bk><rc t=\"1\" v=\"{i}\"/></bk>"))
        .collect();
    format!(
        "{XML_DECL}<metadata xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:xlrd=\"{RICH}\"><metadataTypes count=\"1\">{META_TYPE}</metadataTypes><futureMetadata name=\"XLRICHVALUE\" count=\"{}\">{future}</futureMetadata><valueMetadata count=\"{}\">{values}</valueMetadata></metadata>",
        indexes.len(),
        indexes.len()
    )
}
fn metadata_append(xml: &str, indexes: &[usize]) -> Result<(String, Vec<usize>), String> {
    const ERR: &str = "xl/metadata.xml is malformed.";
    let mut xml = xml.to_owned();
    let (a, b) = find_span(&xml, r"<metadata\b[^>]*>")?.ok_or(ERR)?;
    if !xml[a..b].contains("xmlns:xlrd=") {
        xml = insert_at(&xml, b - 1, &format!(" xmlns:xlrd=\"{RICH}\""));
    }
    let (a, b) = find_span(&xml, r"<metadataTypes\b[^>]*>[\s\S]*?</metadataTypes>")?.ok_or(ERR)?;
    let block = &xml[a..b];
    let names = find_caps(block, r#"<metadataType\b[^>]*\bname="([^"]*)""#, 1)?;
    let type_index = if let Some(i) = names.iter().position(|s| s == "XLRICHVALUE") {
        i + 1
    } else {
        let updated = append_counted(block, "metadataTypes", META_TYPE, 1, ERR)?;
        xml = splice(&xml, a, b, &updated);
        names.len() + 1
    };
    let records: String = indexes.iter().map(|i| value_bk(*i)).collect();
    let future_base = if let Some((a, b)) = find_span(
        &xml,
        r#"<futureMetadata\b[^>]*\bname="XLRICHVALUE"[^>]*>[\s\S]*?</futureMetadata>"#,
    )? {
        let n = find_all_spans(&xml[a..b], r"<bk\b")?.len();
        let updated = append_counted(&xml[a..b], "futureMetadata", &records, indexes.len(), ERR)?;
        xml = splice(&xml, a, b, &updated);
        n
    } else {
        let at = ["<cellMetadata", "<valueMetadata", "</metadata>"]
            .iter()
            .filter_map(|m| xml.find(m))
            .min()
            .ok_or(ERR)?;
        xml = insert_at(
            &xml,
            at,
            &format!(
                "<futureMetadata name=\"XLRICHVALUE\" count=\"{}\">{records}</futureMetadata>",
                indexes.len()
            ),
        );
        0
    };
    let records: String = (0..indexes.len())
        .map(|i| {
            format!(
                "<bk><rc t=\"{type_index}\" v=\"{}\"/></bk>",
                future_base + i
            )
        })
        .collect();
    let base = if let Some((a, b)) =
        find_span(&xml, r"<valueMetadata\b[^>]*>[\s\S]*?</valueMetadata>")?
    {
        let n = find_all_spans(&xml[a..b], r"<bk\b")?.len();
        let updated = append_counted(&xml[a..b], "valueMetadata", &records, indexes.len(), ERR)?;
        xml = splice(&xml, a, b, &updated);
        n
    } else {
        let at = xml.find("</metadata>").ok_or(ERR)?;
        xml = insert_at(
            &xml,
            at,
            &format!(
                "<valueMetadata count=\"{}\">{records}</valueMetadata>",
                indexes.len()
            ),
        );
        0
    };
    Ok((xml, (1..=indexes.len()).map(|i| base + i).collect()))
}

fn cell_address(row: u64, col: u64) -> String {
    format!("{}{}", column_letters(col as i64), row + 1)
}
fn column(address: &str) -> u64 {
    let n = address.bytes().take_while(u8::is_ascii_uppercase).count();
    column_index(&address[..n]).unwrap_or(0) as u64
}
fn patch_cell(xml: &str, row: u64, col: u64, vm: usize) -> Result<String, String> {
    let address = cell_address(row, col);
    let found = regex(&format!(
        r#"<c\b([^>]*?)\br="{address}"([^>]*?)(?:/>|>([\s\S]*?)</c>)"#
    ))?
    .try_find_iter(xml)
    .next()
    .transpose()
    .map_err(|e| e.to_string())?;
    let style = match &found {
        Some(m) => find_cap(
            &format!("{} {}", m.get(1).unwrap_or(""), m.get(2).unwrap_or("")),
            r#"\bs="([^"]*)""#,
            1,
        )?
        .map(|s| format!(" s=\"{s}\""))
        .unwrap_or_default(),
        None => String::new(),
    };
    let cell = format!("<c r=\"{address}\"{style} t=\"e\" vm=\"{vm}\"><v>#VALUE!</v></c>");
    if let Some(m) = found {
        return Ok(splice(xml, m.start(), m.end(), &cell));
    }
    let row_number = row + 1;
    if let Some(m) = regex(&format!(
        r#"<row\b([^>]*?\br="{row_number}"[^>]*?)(/>|>([\s\S]*?)</row>)"#
    ))?
    .try_find_iter(xml)
    .next()
    .transpose()
    .map_err(|e| e.to_string())?
    {
        let (attrs, body) = (m.get(1).unwrap_or(""), m.get(3).unwrap_or(""));
        let mut at = body.len();
        for sibling in
            regex_flags(r#"<c\b[^>]*?\br="([A-Z]{1,3})[1-9][0-9]*""#, "g")?.try_find_iter(body)
        {
            let sibling = sibling.map_err(|e| e.to_string())?;
            if column(sibling.get(1).unwrap_or("")) > col {
                at = sibling.start();
                break;
            }
        }
        return Ok(splice(
            xml,
            m.start(),
            m.end(),
            &format!("<row{attrs}>{}</row>", insert_at(body, at, &cell)),
        ));
    }
    let new_row = format!("<row r=\"{row_number}\">{cell}</row>");
    for m in regex_flags(r#"<row\b[^>]*?\br="([1-9][0-9]*)""#, "g")?.try_find_iter(xml) {
        let m = m.map_err(|e| e.to_string())?;
        if m.get(1)
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n > row_number)
        {
            return Ok(insert_at(xml, m.start(), &new_row));
        }
    }
    if let Some(at) = xml.find("</sheetData>") {
        return Ok(insert_at(xml, at, &new_row));
    }
    if let Some((a, b)) = find_span(xml, r"<sheetData\s*/>")? {
        return Ok(splice(
            xml,
            a,
            b,
            &format!("<sheetData>{new_row}</sheetData>"),
        ));
    }
    Err("Worksheet has no sheetData element.".into())
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    additions: &[Value],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if additions.is_empty() {
        return Ok(());
    }
    let mut paths = Vec::with_capacity(additions.len());
    for image in additions {
        paths.push(add_media_image(
            pkg,
            image,
            touched,
            "Cell image has no media type.",
            "Cell image has no bytes.",
        )?);
    }
    let value_base = count_part(pkg, VALUES, r"<rv\b")?;
    let rel_base = count_part(pkg, RICH_RELS, r"<rel\b")?;
    let structure_index = if let Some(xml) = pkg.read_optional(STRUCTURE)? {
        let structures = find_caps(&xml, r"(<s\b[^>]*>)", 1)?;
        if let Some(i) = structures
            .iter()
            .position(|s| s.contains("t=\"_localImage\""))
        {
            i
        } else {
            let next = append_counted(
                &xml,
                "rvStructures",
                STRUCTURE_XML,
                1,
                "rdrichvaluestructure.xml is malformed.",
            )?;
            pkg.write_touched(STRUCTURE, next, touched)?;
            structures.len()
        }
    } else {
        pkg.add_touched(
            STRUCTURE,
            format!(
                "{XML_DECL}<rvStructures xmlns=\"{RICH}\" count=\"1\">{STRUCTURE_XML}</rvStructures>"
            ),
            touched,
        );
        0
    };
    let indexes: Vec<_> = (0..additions.len()).map(|i| value_base + i).collect();
    let values: String = (0..indexes.len())
        .map(|i| {
            format!(
                "<rv s=\"{structure_index}\"><v>{}</v><v>5</v></rv>",
                rel_base + i
            )
        })
        .collect();
    if let Some(xml) = pkg.read_optional(VALUES)? {
        let next = append_counted(
            &xml,
            "rvData",
            &values,
            additions.len(),
            "rdrichvalue.xml is malformed.",
        )?;
        pkg.write_touched(VALUES, next, touched)?;
    } else {
        pkg.add_touched(
            VALUES,
            format!(
                "{XML_DECL}<rvData xmlns=\"{RICH}\" count=\"{}\">{values}</rvData>",
                additions.len()
            ),
            touched,
        );
    }
    let rels = rels_path(RICH_RELS);
    let mut elements = String::new();
    for path in &paths {
        let id = append_relationship(
            pkg,
            &rels,
            &format!("{REL_NS}/image"),
            &relative_target(RICH_RELS, path),
            false,
        )?;
        elements.push_str(&format!("<rel r:id=\"{id}\"/>"));
    }
    touched.insert(rels);
    if let Some(xml) = pkg.read_optional(RICH_RELS)? {
        let at = xml
            .find("</richValueRels>")
            .ok_or("richValueRel.xml is malformed.")?;
        pkg.write_touched(RICH_RELS, insert_at(&xml, at, &elements), touched)?;
    } else {
        pkg.add_touched(RICH_RELS, format!("{XML_DECL}<richValueRels xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2022/richvaluerel\" xmlns:r=\"{REL_NS}\">{elements}</richValueRels>"), touched);
    }
    let vm = if let Some(xml) = pkg.read_optional(METADATA)? {
        let (next, vm) = metadata_append(&xml, &indexes)?;
        pkg.write_touched(METADATA, next, touched)?;
        vm
    } else {
        pkg.add_touched(METADATA, metadata_new(&indexes), touched);
        (1..=indexes.len()).collect()
    };
    let workbook_rels = "xl/_rels/workbook.xml.rels";
    let original_rels = pkg.read_text(workbook_rels)?;
    const MS_REL: &str = "http://schemas.microsoft.com/office/";
    const MS_CT: &str = "application/vnd.ms-excel.";
    let mut overrides = Vec::with_capacity(4);
    for (kind, target, path, content) in [
        (
            format!("{REL_NS}/sheetMetadata"),
            "metadata.xml",
            METADATA,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml".into(),
        ),
        (
            format!("{MS_REL}2022/10/relationships/richValueRel"),
            "richData/richValueRel.xml",
            RICH_RELS,
            format!("{MS_CT}richvaluerel+xml"),
        ),
        (
            format!("{MS_REL}2017/06/relationships/rdRichValue"),
            "richData/rdrichvalue.xml",
            VALUES,
            format!("{MS_CT}rdrichvalue+xml"),
        ),
        (
            format!("{MS_REL}2017/06/relationships/rdRichValueStructure"),
            "richData/rdrichvaluestructure.xml",
            STRUCTURE,
            format!("{MS_CT}rdrichvaluestructure+xml"),
        ),
    ] {
        if !original_rels.contains(&format!("Type=\"{kind}\"")) {
            append_relationship(pkg, workbook_rels, &kind, target, false)?;
            touched.insert(workbook_rels.into());
        }
        overrides.push((path, content));
    }
    // the content types in the gateway's order: metadata, structure, values, relationships
    for index in [0, 3, 2, 1] {
        let (path, content) = &overrides[index];
        pkg.ensure_override(path, content, touched)?;
    }
    for (index, image) in additions.iter().enumerate() {
        let path = state.path_for(
            pkg,
            image.req_str("sheetName", "Cell image has no sheet name.")?,
        )?;
        let row = image.req_u64("row", "Cell image has no row.")?;
        let col = image.req_u64("column", "Cell image has no column.")?;
        let xml = pkg.read_text(&path)?;
        pkg.write_touched(&path, patch_cell(&xml, row, col, vm[index])?, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_extension_preserves_existing_indexes() {
        let old = metadata_new(&[0, 1]);
        let (updated, vm) = metadata_append(&old, &[2, 3]).unwrap();
        assert_eq!(vm, vec![3, 4]);
        assert!(updated.contains("<futureMetadata name=\"XLRICHVALUE\" count=\"4\">"));
        assert!(updated.contains("<bk><rc t=\"1\" v=\"2\"/></bk>"));
        assert!(updated.contains("<xlrd:rvb i=\"3\"/>"));
    }
    #[test]
    fn cell_image_preserves_style_and_inserts_in_order() {
        let sheet = "<worksheet><sheetData><row r=\"2\"><c r=\"B2\" s=\"4\"><v>9</v></c><c r=\"D2\"><v>1</v></c></row></sheetData></worksheet>";
        let sheet = patch_cell(sheet, 1, 1, 7).unwrap();
        assert!(sheet.contains("<c r=\"B2\" s=\"4\" t=\"e\" vm=\"7\"><v>#VALUE!</v></c>"));
        let sheet = patch_cell(&sheet, 1, 2, 8).unwrap();
        assert!(sheet.find("r=\"C2\"").unwrap() < sheet.find("r=\"D2\"").unwrap());
        let sheet = patch_cell(&sheet, 0, 26, 9).unwrap();
        assert!(sheet.find("r=\"AA1\"").unwrap() < sheet.find("r=\"B2\"").unwrap());
    }
    #[test]
    fn a_cell_image_registers_its_rich_data_types_in_the_gateways_order() {
        let mut source = crate::package::MemSource::new([
            ("[Content_Types].xml", "<Types></Types>"),
            (
                "xl/workbook.xml",
                "<workbook xmlns:r=\"r\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData/></worksheet>",
            ),
        ]);
        let request = serde_json::json!({ "cellImageAdditions": [
            { "sheetName": "S", "row": 0, "column": 0, "mediaType": "image/png", "base64": "AAAA" }
        ] });
        let plan = crate::plan(&mut source, &request).unwrap();
        let (_, types) = plan
            .replaced
            .iter()
            .find(|(path, _)| path == "[Content_Types].xml")
            .unwrap();
        let at = |part: &str| types.find(part).unwrap();
        assert!(at("/xl/metadata.xml") < at("/xl/richData/rdrichvaluestructure.xml"));
        assert!(at("/xl/richData/rdrichvaluestructure.xml") < at("/xl/richData/rdrichvalue.xml"));
        assert!(at("/xl/richData/rdrichvalue.xml") < at("/xl/richData/richValueRel.xml"));
    }
}
