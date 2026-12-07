use super::package::PackageEditor;
use super::state::{PlannerState, resolve_rel_target};
use super::xml::{
    JsonExt, ensure_root_xmlns_r, escape, find_cap, find_span, insert_at, is_match, max_u64_cap,
    parse_rels, regex, splice,
};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
pub(super) mod formula;
mod model;
mod records;
mod relayout;
mod table;
mod validation;

pub(super) use super::xml::escape as escape_attribute;

pub(super) fn allocate_part_path(
    pkg: &mut PackageEditor<'_>,
    prefix: &str,
    suffix: &str,
) -> Result<String, String> {
    let mut max = 0_u64;
    for path in pkg.paths()?.into_iter().chain(pkg.removed_paths()) {
        if let Some(number) = path
            .strip_prefix(prefix)
            .and_then(|p| p.strip_suffix(suffix))
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
            && let Ok(value) = number.parse::<u64>()
        {
            max = max.max(value);
        }
    }
    let next = max.checked_add(1).ok_or("Part number overflow.")?;
    Ok(format!("{prefix}{next}{suffix}"))
}

pub(super) fn rels_path_for(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/_rels/{name}.rels"),
        None => format!("/_rels/{path}.rels"),
    }
}

pub(super) fn relative_target(from: &str, to: &str) -> String {
    let mut from_parts: Vec<_> = from.split('/').collect();
    from_parts.pop();
    let to_parts: Vec<_> = to.split('/').collect();
    let mut common = 0;
    while common < from_parts.len()
        && common + 1 < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    format!(
        "{}{}",
        "../".repeat(from_parts.len() - common),
        to_parts[common..].join("/")
    )
}

pub(super) fn append_relationship(
    pkg: &mut PackageEditor<'_>,
    path: &str,
    kind: &str,
    target: &str,
    external: bool,
) -> Result<String, String> {
    let existing = pkg.read_optional(path)?;
    let exists = existing.is_some();
    let xml = existing.as_deref().map_or(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"></Relationships>",
        String::as_str,
    );
    let mut used = HashSet::new();
    for found in regex(r#"\bId\s*=\s*(["'])rId(\d+)\1"#)?.try_find_iter(xml) {
        if let Some(number) = found.map_err(|e| e.to_string())?.get(2) {
            used.insert(format!("rId{number}"));
        }
    }
    let mut n = 1_u64;
    while used.contains(&format!("rId{n}")) {
        n = n.checked_add(1).ok_or("Relationship id overflow.")?;
    }
    let id = format!("rId{n}");
    let index = xml
        .rfind("</Relationships>")
        .ok_or_else(|| format!("{path} is not a relationships part."))?;
    let element = format!(
        "<Relationship Id=\"{id}\" Type=\"{}\" Target=\"{}\"{}/>",
        escape(kind),
        escape(target),
        if external {
            " TargetMode=\"External\""
        } else {
            ""
        }
    );
    let patched = insert_at(xml, index, &element);
    if exists {
        pkg.write(path, patched)?;
    } else {
        pkg.add(path, patched);
    }
    Ok(id)
}

pub(super) fn register_content_type_override(
    pkg: &mut PackageEditor<'_>,
    part_path: &str,
    content_type: &str,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    const PATH: &str = "[Content_Types].xml";
    let xml = pkg.read_text(PATH)?;
    let part_name = format!("/{part_path}");
    if xml.contains(&format!("PartName=\"{part_name}\"")) {
        return Ok(());
    }
    let index = xml
        .rfind("</Types>")
        .ok_or("[Content_Types].xml is malformed.")?;
    let element = format!(
        "<Override PartName=\"{}\" ContentType=\"{}\"/>",
        escape(&part_name),
        escape(content_type)
    );
    pkg.write_touched(PATH, insert_at(&xml, index, &element), touched)
}

const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PIVOT_TABLE_CONTENT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const PIVOT_CACHE_CONTENT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const PIVOT_RECORDS_CONTENT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";

fn add_workbook_cache(xml: &str, cache_id: u64, rel_id: &str) -> Result<String, String> {
    let mut xml = ensure_root_xmlns_r(xml, OFFICE_REL)?;
    let entry = format!("<pivotCache cacheId=\"{cache_id}\" r:id=\"{rel_id}\"/>");
    if let Some(index) = xml.find("</pivotCaches>") {
        xml.insert_str(index, &entry);
        return Ok(xml);
    }
    let index = find_span(&xml, r#"<extLst\b"#)?
        .map(|m| m.0)
        .or_else(|| xml.rfind("</workbook>"))
        .ok_or("xl/workbook.xml is malformed.")?;
    xml.insert_str(index, &format!("<pivotCaches>{entry}</pivotCaches>"));
    Ok(xml)
}

/// Installs already-built pivot parts and returns the updated workbook XML.
/// Cache XML must be built after its records relationship id is allocated.
#[allow(clippy::too_many_arguments)]
pub(super) fn install_pivot_parts<F>(
    pkg: &mut PackageEditor<'_>,
    worksheet_path: &str,
    workbook_xml: &str,
    cache_id: u64,
    records_xml: String,
    table_xml: String,
    cache_xml: F,
    touched: &mut HashSet<String>,
) -> Result<String, String>
where
    F: FnOnce(&str) -> Result<String, String>,
{
    let link = |pkg: &mut PackageEditor<'_>,
                from: &str,
                kind: &str,
                to: &str,
                touched: &mut HashSet<String>|
     -> Result<String, String> {
        let rels = rels_path_for(from);
        let id = append_relationship(
            pkg,
            &rels,
            &format!("{OFFICE_REL}/{kind}"),
            &relative_target(from, to),
            false,
        )?;
        touched.insert(rels);
        Ok(id)
    };
    let records_path = allocate_part_path(pkg, "xl/pivotCache/pivotCacheRecords", ".xml")?;
    pkg.add_touched(&records_path, records_xml, touched);
    register_content_type_override(pkg, &records_path, PIVOT_RECORDS_CONTENT, touched)?;

    let cache_path = allocate_part_path(pkg, "xl/pivotCache/pivotCacheDefinition", ".xml")?;
    let records_id = link(
        pkg,
        &cache_path,
        "pivotCacheRecords",
        &records_path,
        touched,
    )?;
    pkg.add_touched(&cache_path, cache_xml(&records_id)?, touched);
    register_content_type_override(pkg, &cache_path, PIVOT_CACHE_CONTENT, touched)?;

    let table_path = allocate_part_path(pkg, "xl/pivotTables/pivotTable", ".xml")?;
    link(
        pkg,
        &table_path,
        "pivotCacheDefinition",
        &cache_path,
        touched,
    )?;
    pkg.add_touched(&table_path, table_xml, touched);
    register_content_type_override(pkg, &table_path, PIVOT_TABLE_CONTENT, touched)?;

    link(pkg, worksheet_path, "pivotTable", &table_path, touched)?;
    let id = link(
        pkg,
        "xl/workbook.xml",
        "pivotCacheDefinition",
        &cache_path,
        touched,
    )?;
    add_workbook_cache(workbook_xml, cache_id, &id)
}

pub(super) struct CacheField<'a> {
    pub name: &'a str,
    /// None means a value field; Some is the dimension's shared item list.
    pub items: Option<&'a [String]>,
}

pub(super) struct CalculatedCacheField<'a> {
    pub name: &'a str,
    /// Formula already parsed and normalized against the source fields.
    pub formula: &'a str,
}

pub(super) fn build_cache_definition(
    records_id: &str,
    source_ref: &str,
    source_sheet: &str,
    fields: &[CacheField<'_>],
    calculated: &[CalculatedCacheField<'_>],
    record_count: usize,
) -> String {
    let mut body = String::new();
    for field in fields {
        let items = match field.items {
            Some(items) if !items.is_empty() => {
                let children: String = items
                    .iter()
                    .map(|i| format!("<s v=\"{}\"/>", escape(i)))
                    .collect();
                format!(
                    "<sharedItems count=\"{}\">{children}</sharedItems>",
                    items.len()
                )
            }
            _ => "<sharedItems/>".to_owned(),
        };
        body.push_str(&format!(
            "<cacheField name=\"{}\" numFmtId=\"0\">{items}</cacheField>",
            escape(field.name)
        ));
    }
    for field in calculated {
        body.push_str(&format!(
            "<cacheField name=\"{}\" formula=\"{}\" databaseField=\"0\" numFmtId=\"0\"/>",
            escape(field.name),
            escape(field.formula)
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotCacheDefinition xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"{OFFICE_REL}\" r:id=\"{records_id}\" refreshedBy=\"seuoffice\" createdVersion=\"8\" refreshedVersion=\"8\" minRefreshableVersion=\"3\" recordCount=\"{record_count}\"><cacheSource type=\"worksheet\"><worksheetSource ref=\"{source_ref}\" sheet=\"{}\"/></cacheSource><cacheFields count=\"{}\">{body}</cacheFields></pivotCacheDefinition>",
        escape(source_sheet),
        fields.len() + calculated.len()
    )
}

pub(super) enum PivotFilter<'a> {
    Label {
        field: f64,
        op: LabelOp,
        value: &'a str,
    },
    Top {
        field: f64,
        data_field: f64,
        count: f64,
    },
    Greater {
        field: f64,
        data_field: f64,
        from: f64,
    },
    Between {
        field: f64,
        data_field: f64,
        from: f64,
        to: f64,
    },
}

pub(super) enum LabelOp {
    Equal,
    Contains,
    BeginsWith,
}

pub(super) fn build_pivot_filters(filters: &[PivotFilter<'_>]) -> String {
    if filters.is_empty() {
        return String::new();
    }
    let num = jscompat::number_to_string;
    let entries: String = filters
        .iter()
        .enumerate()
        .map(|(i, filter)| {
            let id = i + 1;
            match filter {
                PivotFilter::Label { field, op, value } => {
                    let (kind, wc) = match op {
                        LabelOp::Equal => ("captionEqual", (*value).to_owned()),
                        LabelOp::Contains => ("captionContains", format!("*{value}*")),
                        LabelOp::BeginsWith => ("captionBeginsWith", format!("{value}*")),
                    };
                    format!("<filter fld=\"{}\" type=\"{kind}\" evalOrder=\"-1\" id=\"{id}\" stringValue1=\"{}\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters><customFilter val=\"{}\"/></customFilters></filterColumn></autoFilter></filter>", num(*field), escape(value), escape(&wc))
                }
                PivotFilter::Top { field, data_field, count } => format!(
                    "<filter fld=\"{}\" type=\"count\" evalOrder=\"-1\" id=\"{id}\" iMeasureFld=\"{}\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><top10 val=\"{}\"/></filterColumn></autoFilter></filter>",
                    num(*field), num(*data_field), num(*count)
                ),
                PivotFilter::Greater { field, data_field, from } => format!(
                    "<filter fld=\"{}\" type=\"valueGreaterThan\" evalOrder=\"-1\" id=\"{id}\" iMeasureFld=\"{}\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters><customFilter operator=\"greaterThan\" val=\"{}\"/></customFilters></filterColumn></autoFilter></filter>",
                    num(*field), num(*data_field), num(*from)
                ),
                PivotFilter::Between { field, data_field, from, to } => format!(
                    "<filter fld=\"{}\" type=\"valueBetween\" evalOrder=\"-1\" id=\"{id}\" iMeasureFld=\"{}\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"{}\"/><customFilter operator=\"lessThanOrEqual\" val=\"{}\"/></customFilters></filterColumn></autoFilter></filter>",
                    num(*field), num(*data_field), num(*from), num(*to)
                ),
            }
        })
        .collect();
    format!("<filters count=\"{}\">{entries}</filters>", filters.len())
}

pub(super) struct AxisLine {
    pub kind: String,
    pub members: Vec<usize>,
}

pub(super) fn build_axis_items(lines: &[AxisLine], levels: usize, tag: &str) -> String {
    let (mut carried, mut children): (Vec<Option<usize>>, String) =
        (vec![None; levels], String::new());
    for line in lines {
        let mut repeat = 0;
        while repeat + 1 < line.members.len()
            && carried.get(repeat).copied().flatten() == Some(line.members[repeat])
        {
            repeat += 1;
        }
        let repeat_attr = if repeat == 0 {
            String::new()
        } else {
            format!(" r=\"{repeat}\"")
        };
        let kind_attr = if line.kind == "data" {
            String::new()
        } else {
            format!(" t=\"{}\"", line.kind)
        };
        children.push_str(&format!("<i{repeat_attr}{kind_attr}>"));
        for &member in &line.members[repeat..] {
            if member == 0 {
                children.push_str("<x/>");
            } else {
                children.push_str(&format!("<x v=\"{member}\"/>"));
            }
        }
        children.push_str("</i>");
        carried.clear();
        carried.extend(line.members.iter().copied().map(Some));
        carried.resize(levels, None);
    }
    format!(
        "<{tag} count=\"{}\">{children}<i t=\"grand\"><x/></i></{tag}>",
        lines.len() + 1
    )
}

pub(super) fn build_axis_pivot_field(
    axis: &str,
    item_count: usize,
    tabular: bool,
    hidden: &HashSet<usize>,
) -> String {
    let items: String = (0..item_count)
        .map(|i| {
            format!(
                "<item x=\"{i}\"{}/>",
                if hidden.contains(&i) { " h=\"1\"" } else { "" }
            )
        })
        .collect();
    let shape = if tabular {
        " compact=\"0\" outline=\"0\""
    } else {
        ""
    };
    format!(
        "<pivotField axis=\"{axis}\" showAll=\"0\"{shape}><items count=\"{}\">{items}<item t=\"default\"/></items></pivotField>",
        item_count + 1
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    col: i64,
    row: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    start: Cell,
    end: Cell,
}

fn parse_cell(input: &str) -> Result<Cell, String> {
    let value = input.trim().to_ascii_uppercase();
    let split = value.bytes().take_while(u8::is_ascii_uppercase).count();
    let (letters, digits) = value.split_at(split);
    if letters.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Cannot parse cell address \"{input}\"."));
    }
    let mut col = 0_i64;
    for b in letters.bytes() {
        col = col
            .checked_mul(26)
            .and_then(|n| n.checked_add(i64::from(b - b'A' + 1)))
            .ok_or_else(|| format!("Cannot parse cell address \"{input}\"."))?;
    }
    let row = digits
        .parse::<i64>()
        .map_err(|_| format!("Cannot parse cell address \"{input}\"."))?;
    Ok(Cell {
        col: col - 1,
        row: row - 1,
    })
}

fn parse_area(input: &str) -> Result<Area, String> {
    let value = input.trim().to_ascii_uppercase();
    let mut parts = value.split(':');
    let (first, Some(second)) = (parts.next().unwrap_or(""), parts.next()) else {
        return Err(format!("Cannot parse area ref \"{input}\"."));
    };
    if parts.next().is_some() {
        return Err(format!("Cannot parse area ref \"{input}\"."));
    }
    Ok(Area {
        start: parse_cell(first)?,
        end: parse_cell(second)?,
    })
}

fn cell_label(cell: Cell) -> String {
    let (mut col, mut letters) = (cell.col + 1, Vec::new());
    while col > 0 {
        col -= 1;
        letters.push((b'A' + (col % 26) as u8) as char);
        col /= 26;
    }
    format!(
        "{}{}",
        letters.iter().rev().collect::<String>(),
        cell.row + 1
    )
}
fn area_label(area: Area) -> String {
    format!("{}:{}", cell_label(area.start), cell_label(area.end))
}

fn added_areas(old: Area, new: Area) -> Vec<Area> {
    let mut result = Vec::new();
    if old.end.row < new.end.row {
        result.push(Area {
            start: Cell {
                col: new.start.col,
                row: old.end.row + 1,
            },
            end: new.end,
        });
    }
    if old.end.col < new.end.col {
        result.push(Area {
            start: Cell {
                col: old.end.col + 1,
                row: new.start.row,
            },
            end: Cell {
                col: new.end.col,
                row: old.end.row.min(new.end.row),
            },
        });
    }
    result
}

fn has_content(xml: &str, area: Area) -> Result<bool, String> {
    let rows = regex(r#"<row\b([^>]*?)>([\s\S]*?)</row>"#)?;
    let cells = regex(r#"<c\b([^>]*?)(?:/>|>[\s\S]*?</c>)"#)?;
    for row in rows.try_find_iter(xml) {
        let row = row.map_err(|e| e.to_string())?;
        let Some(index) = find_cap(row.get(1).unwrap_or(""), r#"\br="(\d+)""#, 1)?
            .and_then(|v| v.parse::<i64>().ok())
        else {
            continue;
        };
        if index - 1 < area.start.row || index - 1 > area.end.row {
            continue;
        }
        for cell in cells.try_find_iter(row.get(2).unwrap_or("")) {
            let cell = cell.map_err(|e| e.to_string())?;
            let Some(reference) = find_cap(cell.get(1).unwrap_or(""), r#"\br="([A-Z]+\d+)""#, 1)?
            else {
                continue;
            };
            let parsed = parse_cell(&reference)?;
            if parsed.col < area.start.col
                || parsed.col > area.end.col
                || cell.as_str().ends_with("/>")
            {
                continue;
            }
            if is_match(cell.as_str(), r#"<v[^>]*>|<is>"#)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Validates the newly occupied cells before updating a pivot's location.
/// The caller resolves the pivot and worksheet and handles any relayout separately.
pub(super) fn validate_pivot_growth(
    current_ref: &str,
    new_ref: &str,
    worksheet_xml: Option<&str>,
) -> Result<(), String> {
    let (old, new) = (parse_area(current_ref)?, parse_area(new_ref)?);
    if old.start != new.start {
        return Err(format!(
            "Pivot \"{new_ref}\" cannot change its top-left cell during refresh."
        ));
    }
    if new.end.row > old.end.row || new.end.col > old.end.col {
        let xml = worksheet_xml.ok_or("Pivot expansion needs a resolved worksheet path.")?;
        for area in added_areas(old, new) {
            if has_content(xml, area)? {
                return Err(format!(
                    "Pivot expansion into {} conflicts with existing worksheet content. Clear the area first or move the pivot.",
                    area_label(area)
                ));
            }
        }
    }
    Ok(())
}

/// Replaces only the location reference, preserving the rest of the pivot part.
pub(super) fn update_pivot_location(xml: &str, new_ref: &str) -> Result<String, String> {
    let Some(found) = regex(r#"<location\b([^>]*)\bref="[^"]*"([^>]*)>"#)?
        .try_find_iter(xml)
        .next()
        .transpose()
        .map_err(|e| e.to_string())?
    else {
        return Ok(xml.to_owned());
    };
    Ok(splice(
        xml,
        found.start(),
        found.end(),
        &format!(
            "<location{}ref=\"{new_ref}\"{}>",
            found.get(1).unwrap_or(""),
            found.get(2).unwrap_or("")
        ),
    ))
}

fn pivot_table_for_cache(
    pkg: &mut PackageEditor<'_>,
    cache_path: &str,
) -> Result<Option<String>, String> {
    for rels_path in pkg.paths()? {
        let Some(filename) = rels_path
            .strip_prefix("xl/pivotTables/_rels/")
            .and_then(|f| f.strip_suffix(".rels"))
        else {
            continue;
        };
        if filename.contains('/') {
            continue;
        }
        let table_path = format!("xl/pivotTables/{filename}");
        for rel in parse_rels(&pkg.read_text(&rels_path)?)? {
            if rel.kind.contains("pivotCacheDefinition")
                && !rel.target.is_empty()
                && resolve_rel_target(&table_path, &rel.target)? == cache_path
            {
                return Ok(Some(table_path));
            }
        }
    }
    Ok(None)
}

pub(super) fn apply_refresh_phase(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(updates) = resolved.arr_f("pivotRefreshUpdates") else {
        return Ok(());
    };
    let mut paths = Vec::with_capacity(updates.len());
    for update in updates {
        let path = if let Some(path) = update.str_f("worksheetPath") {
            Some(path.to_owned())
        } else if let Some(name) = update.str_f("sheetName") {
            Some(state.path_for(pkg, name)?)
        } else {
            None
        };
        paths.push(path);
    }
    for (update, worksheet) in updates.iter().zip(paths) {
        let cache = update.req_str("cachePath", "Pivot refresh is missing cachePath.")?;
        let new_ref = update.req_str("newOutputRef", "Pivot refresh is missing newOutputRef.")?;
        let Some(path) = pivot_table_for_cache(pkg, cache)? else {
            continue;
        };
        let xml = pkg.read_text(&path)?;
        let Some(current_ref) = find_cap(&xml, r#"<location\b[^>]*\bref="([^"]+)""#, 1)? else {
            continue;
        };
        let (old, new) = (parse_area(&current_ref)?, parse_area(new_ref)?);
        let relayout = update.non_null("relayout");
        if old == new && relayout.is_none() {
            continue;
        }
        if old.start != new.start {
            return Err(format!(
                "Pivot \"{new_ref}\" cannot change its top-left cell during refresh."
            ));
        }
        let worksheet_xml = if new.end.row > old.end.row || new.end.col > old.end.col {
            let ws = worksheet
                .as_deref()
                .ok_or("Pivot expansion needs a resolved worksheet path.")?;
            Some(pkg.read_text(ws)?)
        } else {
            None
        };
        validate_pivot_growth(
            &current_ref,
            new_ref,
            worksheet_xml.as_deref().map(String::as_str),
        )?;
        if let Some(layout) = relayout {
            let mut addition = layout.clone();
            let object = addition.as_object_mut().ok_or("Invalid pivot relayout.")?;
            object.insert(
                "location".into(),
                serde_json::json!({ "startRow": new.start.row, "startColumn": new.start.col, "endRow": new.end.row, "endColumn": new.end.col }),
            );
            if let Some(p) = worksheet.as_deref() {
                object.insert("worksheetPath".into(), p.into());
            }
            let short_date = pkg.short_date_pattern()?;
            relayout::apply_parts(
                pkg,
                &path,
                &xml,
                cache,
                touched,
                |name, cache_id| {
                    let mut addition = addition.clone();
                    addition["name"] = name.into();
                    model::Model::parse_unchecked(&addition)?.table_xml(cache_id, &short_date)
                },
                |records_id| model::Model::parse_unchecked(&addition)?.cache_xml(records_id, 0),
            )?;
        } else {
            pkg.write_touched(&path, update_pivot_location(&xml, new_ref)?, touched)?;
        }
    }
    Ok(())
}

fn refresh_on_load(xml: &str) -> Result<String, String> {
    let (a, b) = find_span(xml, r#"<pivotCacheDefinition\b[^>]*>"#)?
        .ok_or("pivotCacheDefinition part has no root element.")?;
    let tag = &xml[a..b];
    let updated = if tag.contains(" refreshOnLoad=\"") {
        match find_span(tag, r#" refreshOnLoad="[^"]*""#)? {
            Some((x, y)) => splice(tag, x, y, " refreshOnLoad=\"1\""),
            None => tag.to_owned(),
        }
    } else {
        tag.replacen(
            "<pivotCacheDefinition",
            "<pivotCacheDefinition refreshOnLoad=\"1\"",
            1,
        )
    };
    Ok(splice(xml, a, b, &updated))
}

pub(super) fn refresh_caches(
    pkg: &mut PackageEditor<'_>,
    paths: &[String],
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for path in paths {
        let xml = pkg.read_text(path)?;
        pkg.write_touched(path, refresh_on_load(&xml)?, touched)?;
    }
    Ok(())
}

pub(super) fn apply_additions_phase(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let Some(additions) = resolved.arr_f("pivotAdditions").filter(|a| !a.is_empty()) else {
        return Ok(());
    };
    let mut worksheet_paths = Vec::with_capacity(additions.len());
    for addition in additions {
        worksheet_paths.push(state.path_for(
            pkg,
            addition.req_str("sheetName", "Pivot is missing sheetName.")?,
        )?);
    }
    let mut names = HashSet::new();
    for path in pkg.xml_parts_in("xl/pivotTables/")? {
        if let Some(name) = find_cap(
            &pkg.read_text(&path)?,
            r#"<pivotTableDefinition\b[^>]*\bname="([^"]+)""#,
            1,
        )? {
            names.insert(name.to_lowercase());
        }
    }
    let mut cache_id = max_u64_cap(
        &state.workbook_xml,
        r#"<pivotCache\b[^>]*\bcacheId="(\d+)""#,
        0,
    )?;
    let short_date = pkg.short_date_pattern()?;
    let mut workbook = state.workbook_xml.as_str().to_owned();
    for (addition, worksheet_path) in additions.iter().zip(&worksheet_paths) {
        let model = model::Model::parse(addition)?;
        let name = addition.req_str("name", "Pivot is missing name.")?;
        if !names.insert(name.to_lowercase()) {
            return Err(format!(
                "Pivot name \"{name}\" is already taken in this workbook."
            ));
        }
        cache_id = cache_id.checked_add(1).ok_or("Pivot cache id overflow.")?;
        let source_path = state.path_for(pkg, model.source_sheet()?)?;
        let source_xml = pkg.read_text(&source_path)?;
        let strings = match pkg.read_optional("xl/sharedStrings.xml")? {
            Some(xml) => records::shared_strings(&xml)?,
            None => Vec::new(),
        };
        let (r1, c1, r2, c2) = model.source_area()?;
        let source_rows = records::source_rows(&source_xml, &strings, r1, c1, r2, c2)?;
        let records = records::build_records(&source_rows, &model)?;
        let table = model.table_xml(cache_id, &short_date)?;
        workbook = install_pivot_parts(
            pkg,
            worksheet_path,
            &workbook,
            cache_id,
            records,
            table,
            |records_id| model.cache_xml(records_id, source_rows.len()),
            touched,
        )?;
    }
    state.workbook_xml = Arc::new(workbook);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::package::{MemSource, PackageEditor};
    use super::{refresh_on_load, update_pivot_location, validate_pivot_growth};
    use std::collections::HashSet;

    #[test]
    fn additions_and_refresh_mutate_linked_pivot_parts() {
        let workbook =
            r#"<workbook><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let mut source = MemSource::new([
            ("[Content_Types].xml", "<Types></Types>"),
            ("xl/workbook.xml", workbook),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData><row r="2"><c r="A2" t="inlineStr"><is><t>Paris</t></is></c><c r="B2"><v>4</v></c></row></sheetData></worksheet>"#,
            ),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut state = super::super::state::PlannerState::new(&mut pkg).unwrap();
        let mut touched = HashSet::new();
        let request = serde_json::json!({"pivotAdditions":[{
            "sheetName":"Data", "sourceSheetName":"Data", "name":"Sales",
            "sourceArea":{"startRow":0,"startColumn":0,"endRow":1,"endColumn":1},
            "location":{"startRow":0,"startColumn":3,"endRow":2,"endColumn":4},
            "fieldNames":["City","Amount"], "rowFieldIndices":[0], "rowItems":["Paris"],
            "values":[{"fieldIndex":1,"agg":"sum"}]
        }]});
        super::apply_additions_phase(&mut pkg, &mut state, &request, &mut touched).unwrap();
        assert!(
            pkg.read_text("xl/pivotCache/pivotCacheRecords1.xml")
                .unwrap()
                .contains(r#"<r><x v="0"/><n v="4"/></r>"#)
        );
        assert!(
            pkg.read_text("xl/pivotTables/pivotTable1.xml")
                .unwrap()
                .contains(r#"<location ref="D1:E3""#)
        );
        assert!(
            state
                .workbook_xml
                .contains(r#"<pivotCache cacheId="1" r:id="rId2"/>"#)
        );
        let refresh = serde_json::json!({"pivotRefreshUpdates":[{"cachePath":"xl/pivotCache/pivotCacheDefinition1.xml","sheetName":"Data","newOutputRef":"D1:E4"}]});
        super::apply_refresh_phase(&mut pkg, &mut state, &refresh, &mut touched).unwrap();
        assert!(
            pkg.read_text("xl/pivotTables/pivotTable1.xml")
                .unwrap()
                .contains(r#"<location ref="D1:E4""#)
        );
        let layout = request["pivotAdditions"][0].clone();
        let refresh = serde_json::json!({"pivotRefreshUpdates":[{"cachePath":"xl/pivotCache/pivotCacheDefinition1.xml","sheetName":"Data","newOutputRef":"D1:F4","relayout":layout}]});
        super::apply_refresh_phase(&mut pkg, &mut state, &refresh, &mut touched).unwrap();
        let table = pkg.read_text("xl/pivotTables/pivotTable1.xml").unwrap();
        assert!(table.contains(r#"name="Sales" cacheId="1""#));
        assert!(table.contains(r#"<location ref="D1:F4""#));
        let records = pkg
            .read_text("xl/pivotCache/pivotCacheRecords1.xml")
            .unwrap();
        assert!(records.contains(r#"count="0"/>"#));
        assert!(
            pkg.read_text("xl/pivotCache/pivotCacheDefinition1.xml")
                .unwrap()
                .contains(r#"r:id="rId1""#)
        );
    }

    #[test]
    fn multilevel_axis_compresses_only_the_shared_prefix() {
        let lines = vec![
            super::AxisLine {
                kind: "data".into(),
                members: vec![0, 0],
            },
            super::AxisLine {
                kind: "data".into(),
                members: vec![0, 1],
            },
            super::AxisLine {
                kind: "default".into(),
                members: vec![0],
            },
            super::AxisLine {
                kind: "data".into(),
                members: vec![1, 0],
            },
        ];
        assert_eq!(
            super::build_axis_items(&lines, 2, "rowItems"),
            r#"<rowItems count="5"><i><x/><x/></i><i r="1"><x v="1"/></i><i t="default"><x/></i><i><x v="1"/><x/></i><i t="grand"><x/></i></rowItems>"#
        );
    }

    #[test]
    fn pivot_install_wires_parts_and_keeps_existing_relationship_ids() {
        let mut source = MemSource::new([
            ("[Content_Types].xml", "<Types></Types>"),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id='rId1'/><Relationship Id="rId3"/></Relationships>"#,
            ),
        ]);
        let mut pkg = PackageEditor::new(&mut source);
        let mut touched = HashSet::new();
        let workbook = super::install_pivot_parts(
            &mut pkg,
            "xl/worksheets/sheet1.xml",
            "<workbook><sheets/></workbook>",
            7,
            "<records/>".into(),
            "<pivot/>".into(),
            |id| Ok(format!("<cache r:id=\"{id}\"/>")),
            &mut touched,
        )
        .unwrap();
        assert!(workbook.contains(r#"<pivotCache cacheId="7" r:id="rId2"/>"#));
        let plan = pkg.into_plan(touched);
        let lookup = |path: &str| {
            plan.added
                .iter()
                .chain(plan.replaced.iter())
                .find(|(name, _)| name == path)
                .map(|(_, xml)| xml.as_str())
                .unwrap()
        };
        assert!(
            lookup("xl/worksheets/_rels/sheet1.xml.rels")
                .contains(r#"Target="../pivotTables/pivotTable1.xml""#)
        );
        assert!(
            lookup("xl/pivotTables/_rels/pivotTable1.xml.rels")
                .contains(r#"Target="../pivotCache/pivotCacheDefinition1.xml""#)
        );
        assert!(lookup("xl/pivotCache/pivotCacheDefinition1.xml").contains(r#"r:id="rId1""#));
        assert!(
            lookup("[Content_Types].xml")
                .contains(r#"PartName="/xl/pivotCache/pivotCacheRecords1.xml""#)
        );
    }

    #[test]
    fn pivot_filters_escape_labels() {
        let filters = [super::PivotFilter::Label {
            field: 0.0,
            op: super::LabelOp::Contains,
            value: "A&B",
        }];
        let xml = super::build_pivot_filters(&filters);
        assert!(xml.contains(r#"type="captionContains""#));
        assert!(xml.contains(r#"<customFilter val="*A&amp;B*"/>"#));
    }

    #[test]
    fn expansion_detects_new_content_but_not_old_or_empty_cells() {
        let xml = r#"<worksheet><sheetData><row r="2"><c r="B2"><v>old</v></c><c r="D2"/><c r="E2"><v>other</v></c></row><row r="4"><c r="C4" t="inlineStr"><is><t>occupied</t></is></c></row></sheetData></worksheet>"#;
        assert!(validate_pivot_growth("B2:C3", "B2:D3", Some(xml)).is_ok());
        assert_eq!(
            validate_pivot_growth("B2:C3", "B2:D4", Some(xml)).unwrap_err(),
            "Pivot expansion into B4:D4 conflicts with existing worksheet content. Clear the area first or move the pivot."
        );
    }

    #[test]
    fn location_update_preserves_other_pivot_content() {
        let xml = r#"<pivotTableDefinition name="Sales"><location firstHeaderRow="1" ref="A1:B3" firstDataRow="2"/><pivotFields count="0"/></pivotTableDefinition>"#;
        assert_eq!(
            update_pivot_location(xml, "A1:C5").unwrap(),
            r#"<pivotTableDefinition name="Sales"><location firstHeaderRow="1" ref="A1:C5" firstDataRow="2"/><pivotFields count="0"/></pivotTableDefinition>"#
        );
    }

    #[test]
    fn refresh_flag_changes_only_the_cache_root() {
        let xml = r#"<?xml version="1.0"?><pivotCacheDefinition recordCount="3" refreshOnLoad="0"><cacheFields/></pivotCacheDefinition>"#;
        assert_eq!(
            refresh_on_load(xml).unwrap(),
            r#"<?xml version="1.0"?><pivotCacheDefinition recordCount="3" refreshOnLoad="1"><cacheFields/></pivotCacheDefinition>"#
        );
        assert_eq!(
            refresh_on_load("<other/>").unwrap_err(),
            "pivotCacheDefinition part has no root element."
        );
    }

    #[test]
    fn moved_origin_and_missing_sheet_are_rejected() {
        assert_eq!(
            validate_pivot_growth("A1:B2", "B1:C2", None).unwrap_err(),
            "Pivot \"B1:C2\" cannot change its top-left cell during refresh."
        );
        assert_eq!(
            validate_pivot_growth("A1:B2", "A1:C2", None).unwrap_err(),
            "Pivot expansion needs a resolved worksheet path."
        );
        assert!(validate_pivot_growth("A1:B2", "A1:A1", None).is_ok());
    }
}
