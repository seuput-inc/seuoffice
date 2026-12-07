use super::super::package::PackageEditor;
use super::super::state::resolve_rel_target;
use super::super::xml::{decode_basic, find_cap, find_str, parse_rels, regex};
use std::collections::HashSet;

fn attributes(name: &str) -> Option<&'static str> {
    Some(match name {
        "pivotTableDefinition" => {
            "name cacheId applyNumberFormats applyBorderFormats applyFontFormats applyPatternFormats applyAlignmentFormats applyWidthHeightFormats dataCaption updatedVersion createdVersion minRefreshableVersion useAutoFormatting itemPrintTitles compact compactData outline outlineData multipleFieldFilters"
        }
        "location" => "ref firstHeaderRow firstDataRow firstDataCol rowPageCount colPageCount",
        "pivotFields" | "items" | "rowFields" | "colFields" | "rowItems" | "colItems"
        | "pageFields" | "dataFields" | "filters" | "cacheFields" | "sharedItems" => "count",
        "pivotField" => "axis showAll compact outline dataField",
        "item" => "x h t",
        "field" => "x",
        "i" => "r t i",
        "x" | "s" => "v",
        "pageField" => "fld item hier",
        "dataField" => "name fld subtotal showDataAs baseField baseItem numFmtId",
        "pivotTableStyleInfo" => {
            "name showRowHeaders showColHeaders showRowStripes showColStripes showLastColumn"
        }
        "filter" => "fld type evalOrder id stringValue1 iMeasureFld",
        "autoFilter" => "ref",
        "filterColumn" => "colId",
        "customFilters" => "and",
        "customFilter" => "operator val",
        "top10" => "val",
        "extLst" => "",
        "ext" => "uri",
        "aio:aioPivotGroupings" => "v",
        "pivotCacheDefinition" => {
            "r:id refreshedBy createdVersion refreshedVersion minRefreshableVersion recordCount refreshOnLoad"
        }
        "cacheSource" => "type",
        "worksheetSource" => "ref sheet",
        "cacheField" => "name numFmtId formula databaseField",
        _ => return None,
    })
}

fn attr_value(raw: &str, name: &str) -> Result<Option<String>, String> {
    find_cap(raw, &format!(r#"\b{name}="([^"]*)""#), 1)
}

pub(super) fn assert_modelled(xml: &str, part: &str) -> Result<(), String> {
    let tags = regex(r#"<(\/?)([A-Za-z_][\w.:-]*)((?:"[^"]*"|'[^']*'|[^>"'])*?)(\/?)>"#)?;
    let attrs = regex(r#"([A-Za-z_][\w.:-]*)\s*="#)?;
    let unmodelled = |detail: String| {
        format!(
            "The pivot {part} has {detail}, which a layout edit cannot preserve. Re-create the pivot after changing its layout."
        )
    };
    for tag in tags.try_find_iter(xml) {
        let tag = tag.map_err(|e| e.to_string())?;
        if tag.get(1) == Some("/") {
            continue;
        }
        let (name, raw) = (tag.get(2).unwrap_or(""), tag.get(3).unwrap_or(""));
        let Some(allowed) = attributes(name) else {
            return Err(unmodelled(format!("an unmodelled <{name}> section")));
        };
        for attribute in attrs.try_find_iter(raw) {
            let key = attribute.map_err(|e| e.to_string())?.get(1).unwrap_or("");
            if key != "xmlns"
                && !key.starts_with("xmlns:")
                && !allowed.split(' ').any(|item| item == key)
            {
                return Err(unmodelled(format!(
                    "an unmodelled <{name} {key}=\"…\"> attribute"
                )));
            }
        }
        if name == "pivotTableStyleInfo"
            && let Some(style) = attr_value(raw, "name")?
            && style != "PivotStyleLight16"
        {
            return Err(unmodelled(format!("the pivot table style \"{style}\"")));
        }
        if name == "dataField" {
            let mode = attr_value(raw, "showDataAs")?;
            let base_modes = [
                "percent",
                "percentOfParent",
                "difference",
                "percentDiff",
                "runTotal",
                "percentOfRunningTotal",
                "rankAscending",
                "rankDescending",
            ];
            for (key, allowed) in [
                ("baseField", &base_modes[..]),
                ("baseItem", &["percent", "difference", "percentDiff"][..]),
            ] {
                if let Some(value) = attr_value(raw, key)?
                    && value != "0"
                    && !mode.as_deref().is_some_and(|m| allowed.contains(&m))
                {
                    return Err(unmodelled(format!("a dataField {key}")));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn apply_parts<Table, Cache>(
    pkg: &mut PackageEditor<'_>,
    table_path: &str,
    table_xml: &str,
    cache_path: &str,
    touched: &mut HashSet<String>,
    table_builder: Table,
    cache_builder: Cache,
) -> Result<(), String>
where
    Table: FnOnce(&str, u64) -> Result<String, String>,
    Cache: FnOnce(&str) -> Result<String, String>,
{
    let cache_xml = pkg.read_text(cache_path)?;
    assert_modelled(table_xml, "table")?;
    assert_modelled(&cache_xml, "cache")?;
    let root = find_str(table_xml, r#"<pivotTableDefinition\b[^>]*>"#)?.unwrap_or("");
    let name = decode_basic(&attr_value(root, "name")?.unwrap_or_default());
    let cache_id = attr_value(root, "cacheId")?.and_then(|v| v.parse::<u64>().ok());
    let Some(cache_id) = cache_id.filter(|_| !name.is_empty()) else {
        return Err("The pivot table definition is missing its name or cacheId.".into());
    };
    pkg.write_touched(table_path, table_builder(&name, cache_id)?, touched)?;
    let root = find_str(&cache_xml, r#"<pivotCacheDefinition\b[^>]*>"#)?.unwrap_or("");
    let records_id = attr_value(root, "r:id")?
        .ok_or("The pivot cache definition is missing its records relationship.")?;
    pkg.write_touched(cache_path, cache_builder(&records_id)?, touched)?;
    if let Some(xml) = pkg.read_optional(&super::rels_path_for(cache_path))? {
        for rel in parse_rels(&xml)? {
            if rel.kind.contains("pivotCacheRecords") && !rel.target.is_empty() {
                let path = resolve_rel_target(cache_path, &rel.target)?;
                pkg.write_touched(&path, "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotCacheRecords xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" count=\"0\"/>".to_owned(), touched)?;
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::assert_modelled;
    #[test]
    fn rejects_unmodelled_content_before_rebuilding() {
        assert!(
            assert_modelled(
                r#"<pivotTableDefinition name="P"><pivotFields count="0"/></pivotTableDefinition>"#,
                "table"
            )
            .is_ok()
        );
        assert_eq!(assert_modelled(r#"<pivotTableDefinition name="P"><pivotTableStyleInfo name="Custom"/></pivotTableDefinition>"#, "table").unwrap_err(), "The pivot table has the pivot table style \"Custom\", which a layout edit cannot preserve. Re-create the pivot after changing its layout.");
    }
}
