mod shift;
pub(super) use shift::{TableColumnInsertion, shift_table_part};

use super::{
    package::PackageEditor,
    pivots::append_relationship,
    state::{PlannerState, resolve_rel_target},
    xml::{
        self, JsonExt, XML_DECL, column_letters, ensure_root_xmlns_r, escape, first_element,
        insert_at, open_tag, parse_a1, parse_rels, rels_path, remove_rel_by_id, set_el_attr,
        set_kv_attr, splice,
    },
};
use serde_json::Value;
use std::collections::HashSet;

const TABLE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/table";
const CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";

#[derive(Clone, Copy, Debug)]
pub(super) struct Area {
    pub r1: i64,
    pub c1: i64,
    pub r2: i64,
    pub c2: i64,
}
impl Area {
    pub fn from_value(v: &Value) -> Result<Self, String> {
        let n = |k| v.i64_f(k).ok_or_else(|| format!("Table range needs {k}."));
        Ok(Self {
            r1: n("startRow")?,
            c1: n("startColumn")?,
            r2: n("endRow")?,
            c2: n("endColumn")?,
        })
    }
    pub fn reference(self) -> String {
        format!(
            "{}{}:{}{}",
            column_letters(self.c1),
            self.r1 + 1,
            column_letters(self.c2),
            self.r2 + 1
        )
    }
    pub fn overlaps(self, other: Self) -> bool {
        self.r1 <= other.r2 && other.r1 <= self.r2 && self.c1 <= other.c2 && other.c1 <= self.c2
    }
    pub fn contains(self, other: Self) -> bool {
        self.r1 <= other.r1 && self.r2 >= other.r2 && self.c1 <= other.c1 && self.c2 >= other.c2
    }
}
pub(super) fn parse_ref(s: &str) -> Result<Area, String> {
    let clean = s.replace('$', "");
    let mut parts = clean.split(':');
    let a = parts.next().and_then(parse_a1);
    let b = parts.next().map(parse_a1).unwrap_or(a);
    match (a, b, parts.next()) {
        (Some((r1, c1)), Some((r2, c2)), None) => Ok(Area { r1, c1, r2, c2 }),
        _ => Err(format!(
            "Unsupported range reference \"{s}\" in the workbook."
        )),
    }
}
fn root_tail(text: &str, name: &str) -> Result<usize, String> {
    let root =
        first_element(text, name)?.ok_or_else(|| format!("The {name} part is malformed."))?;
    let tail = xml::root_elements(text, "extLst")?
        .into_iter()
        .find(|e| e.end <= root.close_start && text[e.end..root.close_start].trim().is_empty());
    Ok(tail.map_or(root.close_start, |e| e.start))
}
#[derive(Clone)]
pub(super) struct LocatedTable {
    pub path: String,
    pub rel_id: String,
    pub xml: String,
}
pub(super) fn sheet_tables(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
) -> Result<Vec<LocatedTable>, String> {
    let Some(rels) = pkg.read_optional(&rels_path(worksheet))? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for rel in parse_rels(&rels)? {
        if rel.kind != TABLE_REL || rel.id.is_empty() || rel.target.is_empty() {
            continue;
        }
        let path = resolve_rel_target(worksheet, &rel.target)?;
        if let Some(text) = pkg.read_optional(&path)? {
            out.push(LocatedTable {
                path,
                rel_id: rel.id,
                xml: text.as_ref().clone(),
            });
        }
    }
    Ok(out)
}
fn names(xml_text: &str) -> Result<Vec<String>, String> {
    let Some(t) = first_element(xml_text, "table")? else {
        return Ok(Vec::new());
    };
    Ok(["name", "displayName"]
        .iter()
        .filter_map(|k| t.attribute(k).map(str::to_owned))
        .collect())
}
fn name_allowed(pkg: &mut PackageEditor<'_>, name: &str, own: Option<&str>) -> Result<(), String> {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '\\')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\'));
    let upper = name.to_ascii_uppercase();
    let looks_a1 = upper.find(|c: char| c.is_ascii_digit()).is_some_and(|i| {
        (1..=3).contains(&i)
            && upper[..i].bytes().all(|c| c.is_ascii_uppercase())
            && upper[i..].bytes().all(|c| c.is_ascii_digit())
    });
    let looks_r1c1 = upper
        .strip_prefix('R')
        .and_then(|s| s.split_once('C'))
        .is_some_and(|(r, c)| {
            r.bytes().all(|b| b.is_ascii_digit()) && c.bytes().all(|b| b.is_ascii_digit())
        });
    let looks_cell = looks_a1 || looks_r1c1;
    if !valid || name.encode_utf16().count() > 255 || looks_cell {
        return Err(format!("\"{name}\" is not a valid table name."));
    }
    let lower = name.to_lowercase();
    for path in pkg.xml_parts_in("xl/tables/")? {
        if Some(path.as_str()) == own {
            continue;
        }
        if names(&pkg.read_text(&path)?)?
            .iter()
            .any(|n| n.to_lowercase() == lower)
        {
            return Err(format!(
                "Table name \"{name}\" is already taken in this workbook."
            ));
        }
    }
    let wb = pkg.read_text("xl/workbook.xml")?;
    if xml::root_elements(&wb, "definedName")?.iter().any(|e| {
        e.attribute("name")
            .is_some_and(|n| n.to_lowercase() == lower)
    }) {
        return Err(format!(
            "Table name \"{name}\" collides with a defined name in the workbook."
        ));
    }
    Ok(())
}
fn check_columns(name: &str, area: Area, columns: &[Value]) -> Result<Vec<String>, String> {
    let width = area.c2 - area.c1 + 1;
    if width < 0 || columns.len() as i64 != width {
        return Err(format!(
            "Table \"{name}\" spans {width} columns but has {} column names.",
            columns.len()
        ));
    }
    let mut seen = HashSet::new();
    let mut result = Vec::with_capacity(columns.len());
    for v in columns {
        let s = v.as_str().ok_or("Table column name must be a string.")?;
        let key = s.trim().to_lowercase();
        if key.is_empty() {
            return Err(format!("Table \"{name}\" has a blank column name."));
        }
        if !seen.insert(key) {
            return Err(format!(
                "Table \"{name}\" has duplicate column name \"{s}\"."
            ));
        }
        result.push(s.to_owned());
    }
    Ok(result)
}
fn check_overlap(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
    name: &str,
    area: Area,
    own: Option<&str>,
    addition: bool,
) -> Result<(), String> {
    for table in sheet_tables(pkg, worksheet)? {
        if Some(table.path.as_str()) == own {
            continue;
        }
        if let Some(t) = first_element(&table.xml, "table")?
            && let Some(r) = t.attribute("ref")
            && area.overlaps(parse_ref(r)?)
        {
            return Err(if addition {
                format!("Table \"{name}\" overlaps an existing table ({r}).")
            } else {
                format!("Table \"{name}\" would overlap table {r}.")
            });
        }
    }
    let sheet = pkg.read_text(worksheet)?;
    if addition
        && let Some(f) = first_element(&sheet, "autoFilter")?
        && let Some(r) = f.attribute("ref")
        && area.overlaps(parse_ref(r)?)
    {
        return Err(format!(
            "Table \"{name}\" overlaps the sheet auto-filter ({r}) — clear it first."
        ));
    }
    for m in xml::root_elements(&sheet, "mergeCell")? {
        if let Some(r) = m.attribute("ref")
            && area.overlaps(parse_ref(r)?)
        {
            return Err(format!(
                "Table \"{name}\" {} merged cells ({r}) — unmerge them first.",
                if addition {
                    "overlaps"
                } else {
                    "would overlap"
                }
            ));
        }
    }
    Ok(())
}
fn filter_ref(mut area: Area, totals: i64) -> String {
    area.r2 -= totals;
    area.reference()
}
fn add(
    pkg: &mut PackageEditor<'_>,
    state: &PlannerState,
    v: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let sheet = v.req_str("sheetName", "Table needs sheetName.")?;
    let worksheet = state.path_for(pkg, sheet)?;
    let name = v.req_str("name", "Table needs a name.")?;
    let area = Area::from_value(v.get("area").ok_or("Table needs an area.")?)?;
    name_allowed(pkg, name, None)?;
    if area.r1 < 0
        || area.c1 < 0
        || area.r2 < area.r1
        || area.c2 < area.c1
        || area.r2 >= 1_048_576
        || area.c2 >= 16_384
    {
        return Err(format!("Table \"{name}\" lies outside the worksheet grid."));
    }
    let opts = v.get("options").unwrap_or(&Value::Null);
    let header = !opts.is_false("headerRow");
    let totals = opts.is_true("totalsRow");
    if area.r2 - area.r1 < i64::from(header) + i64::from(totals) {
        return Err(format!(
            "Table \"{name}\" needs a header row plus at least one data row."
        ));
    }
    let columns = check_columns(
        name,
        area,
        v.req_arr("columnNames", "Table needs columnNames.")?,
    )?;
    check_overlap(pkg, &worksheet, name, area, None, true)?;
    let mut max_id = 0u64;
    for p in pkg.xml_parts_in("xl/tables/")? {
        if let Some(t) = first_element(&pkg.read_text(&p)?, "table")? {
            max_id = max_id.max(t.attribute("id").and_then(|v| v.parse().ok()).unwrap_or(0));
        }
    }
    let removed: HashSet<_> = pkg.removed_paths().into_iter().collect();
    let mut n = 1u64;
    let path = loop {
        let p = format!("xl/tables/table{n}.xml");
        if !removed.contains(&p) && !pkg.has(&p)? {
            break p;
        }
        n += 1;
    };
    let flag = |key: &str| u8::from(opts.is_true(key));
    let cols: String = columns
        .iter()
        .enumerate()
        .map(|(i, n)| format!("<tableColumn id=\"{}\" name=\"{}\"/>", i + 1, escape(n)))
        .collect();
    let filter = if header && !opts.is_false("filterButton") {
        format!(
            "<autoFilter ref=\"{}\"/>",
            filter_ref(area, i64::from(totals))
        )
    } else {
        String::new()
    };
    let style = escape(v.str_f("style").unwrap_or("TableStyleMedium2"));
    let table = format!(
        "{XML_DECL}<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"{}\" name=\"{}\" displayName=\"{}\" ref=\"{}\"{}{}>{filter}<tableColumns count=\"{}\">{cols}</tableColumns><tableStyleInfo name=\"{style}\" showFirstColumn=\"{}\" showLastColumn=\"{}\" showRowStripes=\"{}\" showColumnStripes=\"{}\"/></table>",
        max_id + 1,
        escape(name),
        escape(name),
        area.reference(),
        if header { "" } else { " headerRowCount=\"0\"" },
        if totals {
            " totalsRowCount=\"1\" totalsRowShown=\"1\""
        } else {
            " totalsRowShown=\"0\""
        },
        columns.len(),
        flag("firstColumn"),
        flag("lastColumn"),
        u8::from(v.is_true("bandedRows")),
        flag("bandedColumns")
    );
    pkg.add_touched(&path, table, touched);
    pkg.ensure_override(&path, CONTENT_TYPE, touched)?;
    let relpath = rels_path(&worksheet);
    let relative = format!("../tables/{}", path.rsplit('/').next().unwrap_or(""));
    let rel_id = append_relationship(pkg, &relpath, TABLE_REL, &relative, false)?;
    touched.insert(relpath);
    let sheet = pkg.read_text(&worksheet)?;
    let mut sheet = ensure_root_xmlns_r(&sheet, xml::REL_NS)?;
    let child = format!("<tablePart r:id=\"{rel_id}\"/>");
    sheet = if let Some(container) = first_element(&sheet, "tableParts")? {
        let count = xml::root_elements(&sheet, "tablePart")?.len() + 1;
        let content = if container.close_start == container.end {
            ""
        } else {
            &sheet[container.open_end..container.close_start]
        };
        splice(
            &sheet,
            container.start,
            container.end,
            &format!("<tableParts count=\"{count}\">{content}{child}</tableParts>"),
        )
    } else {
        let at = root_tail(&sheet, "worksheet")?;
        insert_at(
            &sheet,
            at,
            &format!("<tableParts count=\"1\">{child}</tableParts>"),
        )
    };
    pkg.write_touched(&worksheet, sheet, touched)
}

fn remove(
    pkg: &mut PackageEditor<'_>,
    worksheet: &str,
    table: &LocatedTable,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let relpath = rels_path(worksheet);
    let rels = pkg.read_text(&relpath)?;
    pkg.write_touched(&relpath, remove_rel_by_id(&rels, &table.rel_id)?, touched)?;
    let sheet = pkg.read_text(worksheet)?;
    let matching: Vec<_> = xml::root_elements(&sheet, "tablePart")?
        .into_iter()
        .filter(|p| p.attribute("r:id") == Some(table.rel_id.as_str()))
        .collect();
    let mut sheet = xml::remove_elements(&sheet, &matching);
    let remaining = xml::root_elements(&sheet, "tablePart")?.len();
    if let Some(parent) = first_element(&sheet, "tableParts")? {
        if remaining == 0 {
            sheet = splice(&sheet, parent.start, parent.end, "");
        } else if parent.attribute("count").is_some() {
            sheet = set_el_attr(&sheet, &parent, "count", Some(remaining.to_string()));
        }
    }
    pkg.write_touched(worksheet, sheet, touched)?;
    pkg.remove_part_with_override(&table.path, true, touched)
}

fn edit(
    pkg: &mut PackageEditor<'_>,
    state: &PlannerState,
    v: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let sheet = v.req_str("sheetName", "Table edit needs sheetName.")?;
    let worksheet = state.path_for(pkg, sheet)?;
    let name = v.req_str("tableName", "Table edit needs tableName.")?;
    let mut located = None;
    for t in sheet_tables(pkg, &worksheet)? {
        if names(&t.xml)?
            .iter()
            .any(|n| n.to_lowercase() == name.to_lowercase())
        {
            located = Some(t);
            break;
        }
    }
    let table =
        located.ok_or_else(|| format!("Table \"{name}\" was not found on its worksheet."))?;
    if v.is_true("remove") {
        return remove(pkg, &worksheet, &table, touched);
    }
    let mut text = table.xml.clone();
    let root = first_element(&text, "table")?
        .ok_or_else(|| format!("Table part {} is malformed.", table.path))?;
    let mut attrs = root.attributes.clone();
    let current = root
        .attribute("ref")
        .ok_or_else(|| format!("Table part {} has no ref.", table.path))?;
    let previous = parse_ref(current)?;
    let area = match v.non_null("area") {
        Some(a) => Area::from_value(a)?,
        None => previous,
    };
    if let Some(new) = v.str_f("name") {
        name_allowed(pkg, new, Some(&table.path))?;
        set_kv_attr(&mut attrs, "name", Some(new.into()));
        set_kv_attr(&mut attrs, "displayName", Some(new.into()));
    }
    let count_attr = |field: &str, attr_key: &str, default: i64| {
        v.bool_f(field).map(i64::from).unwrap_or_else(|| {
            root.attribute(attr_key)
                .and_then(|n| n.parse().ok())
                .unwrap_or(default)
        })
    };
    let header = count_attr("headerRow", "headerRowCount", 1);
    let totals = count_attr("totalsRow", "totalsRowCount", 0);
    if area.r2 - area.r1 < header + totals {
        return Err(format!(
            "Table \"{name}\" needs at least one data row beside its header and totals rows."
        ));
    }
    if v.non_null("area").is_some() {
        check_overlap(pkg, &worksheet, name, area, Some(&table.path), false)?;
        set_kv_attr(&mut attrs, "ref", Some(area.reference()));
    }
    set_kv_attr(
        &mut attrs,
        "headerRowCount",
        (header == 0).then(|| "0".into()),
    );
    if totals > 0 {
        set_kv_attr(&mut attrs, "totalsRowCount", Some(totals.to_string()));
        set_kv_attr(&mut attrs, "totalsRowShown", Some("1".into()));
    } else {
        set_kv_attr(&mut attrs, "totalsRowCount", None);
        if v.is_false("totalsRow") {
            set_kv_attr(&mut attrs, "totalsRowShown", Some("0".into()));
        }
    }
    text = splice(
        &text,
        root.start,
        root.open_end,
        &open_tag(&root.name, &attrs, false),
    );
    let block = first_element(&text, "tableColumns")?
        .ok_or_else(|| format!("Table \"{name}\" has no tableColumns."))?;
    let existing: Vec<_> = xml::root_elements(&text, "tableColumn")?
        .into_iter()
        .filter(|c| c.start >= block.open_end && c.end <= block.close_start)
        .collect();
    let width = area.c2 - area.c1 + 1;
    if let Some(columns) = v.arr_f("columnNames") {
        let columns = check_columns(name, area, columns)?;
        let mut max = existing
            .iter()
            .filter_map(|c| c.attribute("id").and_then(|s| s.parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        let mut next = String::new();
        for (i, column) in columns.iter().enumerate() {
            let previous_index = area.c1 + i as i64 - previous.c1;
            if previous_index >= 0 && (previous_index as usize) < existing.len() {
                let e = &existing[previous_index as usize];
                let mut a = e.attributes.clone();
                set_kv_attr(&mut a, "name", Some(column.clone()));
                let opener = open_tag(&e.name, &a, e.open_end == e.end);
                next.push_str(&format!("{opener}{}", &text[e.open_end..e.end]));
            } else {
                max += 1;
                next.push_str(&format!(
                    "<tableColumn id=\"{max}\" name=\"{}\"/>",
                    escape(column)
                ));
            }
        }
        text = splice(
            &text,
            block.start,
            block.end,
            &format!(
                "<tableColumns count=\"{}\">{next}</tableColumns>",
                columns.len()
            ),
        );
    } else if existing.len() as i64 != width {
        return Err(format!(
            "Table \"{name}\" spans {width} columns but lists {} column names.",
            existing.len()
        ));
    }
    let existing_filter = first_element(&text, "autoFilter")?;
    let want = header > 0
        && v.bool_f("filterButton")
            .unwrap_or(v.is_true("headerRow") || existing_filter.is_some());
    if let Some(filter) = existing_filter {
        let replacement = if !want {
            String::new()
        } else if area.c1 != previous.c1 || area.c2 != previous.c2 || v.get("headerRow").is_some() {
            format!("<autoFilter ref=\"{}\"/>", filter_ref(area, totals))
        } else {
            let mut a = filter.attributes.clone();
            set_kv_attr(&mut a, "ref", Some(filter_ref(area, totals)));
            format!(
                "{}{}",
                open_tag(&filter.name, &a, filter.open_end == filter.end),
                &text[filter.open_end..filter.end]
            )
        };
        text = splice(&text, filter.start, filter.end, &replacement);
    } else if want {
        let root = first_element(&text, "table")?.ok_or("Malformed table.")?;
        text = insert_at(
            &text,
            root.open_end,
            &format!("<autoFilter ref=\"{}\"/>", filter_ref(area, totals)),
        );
    }
    let style = first_element(&text, "tableStyleInfo")?;
    let mut a = style
        .as_ref()
        .map(|s| s.attributes.clone())
        .unwrap_or_else(|| {
            vec![
                ("showFirstColumn".into(), "0".into()),
                ("showLastColumn".into(), "0".into()),
                ("showRowStripes".into(), "1".into()),
                ("showColumnStripes".into(), "0".into()),
            ]
        });
    if let Some(s) = v.str_f("style") {
        set_kv_attr(&mut a, "name", Some(s.into()));
    }
    for (key, attr) in [
        ("firstColumn", "showFirstColumn"),
        ("lastColumn", "showLastColumn"),
        ("bandedRows", "showRowStripes"),
        ("bandedColumns", "showColumnStripes"),
    ] {
        if let Some(b) = v.bool_f(key) {
            set_kv_attr(&mut a, attr, Some(u8::from(b).to_string()));
        }
    }
    let new_style = open_tag("tableStyleInfo", &a, true);
    text = if let Some(style) = style {
        splice(&text, style.start, style.end, &new_style)
    } else {
        let at = root_tail(&text, "table")?;
        insert_at(&text, at, &new_style)
    };
    pkg.write_touched(&table.path, text, touched)
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    for v in resolved.arr_or_empty("tableEdits") {
        edit(pkg, state, v, touched)?;
    }
    for v in resolved.arr_or_empty("tableAdditions") {
        add(pkg, state, v, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::package::MemSource;
    use super::*;
    use serde_json::json;
    const CONTENT: &str = "[Content_Types].xml";
    fn source() -> MemSource {
        MemSource::new([
            (
                "xl/workbook.xml",
                "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData/></worksheet>",
            ),
            (CONTENT, "<Types></Types>"),
        ])
    }
    fn sample_addition() -> Value {
        json!({"tableAdditions":[{"sheetName":"Sheet1","name":"Sales","area":{"startRow":0,"endRow":3,"startColumn":0,"endColumn":1},"columnNames":["Name","Value"],"bandedRows":true}]})
    }
    #[test]
    fn add_rename_and_remove_update_every_package_part() {
        let mut src = source();
        let mut pkg = PackageEditor::new(&mut src);
        let mut state = PlannerState::new(&mut pkg).unwrap();
        let mut touched = HashSet::new();
        apply(&mut pkg, &mut state, &sample_addition(), &mut touched).unwrap();
        assert!(
            pkg.read_text("xl/tables/table1.xml")
                .unwrap()
                .contains("ref=\"A1:B4\"")
        );
        assert!(
            pkg.read_text("xl/worksheets/sheet1.xml")
                .unwrap()
                .contains("<tablePart r:id=\"rId1\"/>")
        );
        assert!(
            pkg.read_text(CONTENT)
                .unwrap()
                .contains("/xl/tables/table1.xml")
        );
        let edit = json!({"tableEdits":[{"sheetName":"Sheet1","tableName":"Sales","name":"Revenue","style":"TableStyleLight1","columnNames":["Item","Value"]}]});
        apply(&mut pkg, &mut state, &edit, &mut touched).unwrap();
        let table = pkg.read_text("xl/tables/table1.xml").unwrap();
        assert!(table.contains("displayName=\"Revenue\""));
        assert!(table.contains("name=\"Item\""));
        assert!(table.contains("TableStyleLight1"));
        let rm = json!({"tableEdits":[{"sheetName":"Sheet1","tableName":"Revenue","remove":true}]});
        apply(&mut pkg, &mut state, &rm, &mut touched).unwrap();
        assert!(!pkg.has("xl/tables/table1.xml").unwrap());
        assert!(
            !pkg.read_text("xl/worksheets/sheet1.xml")
                .unwrap()
                .contains("tableParts")
        );
        assert!(
            !pkg.read_text(CONTENT)
                .unwrap()
                .contains("/xl/tables/table1.xml")
        );
    }
    #[test]
    fn rejects_overlapping_and_duplicate_columns() {
        let area = Area {
            r1: 0,
            c1: 0,
            r2: 3,
            c2: 1,
        };
        assert!(
            check_columns("T", area, &[json!("Name"), json!("name")])
                .unwrap_err()
                .contains("duplicate")
        );
        assert!(area.overlaps(parse_ref("B4:C5").unwrap()));
        assert!(!area.overlaps(parse_ref("C1:D2").unwrap()));
    }
    #[test]
    fn allocation_skips_removed_existing_part() {
        let mut src = source();
        src.entries.push((
            "xl/tables/table1.xml".into(),
            "<table id=\"1\" name=\"Old\" ref=\"A1:B4\"/>".into(),
        ));
        let mut pkg = PackageEditor::new(&mut src);
        pkg.remove("xl/tables/table1.xml");
        let mut state = PlannerState::new(&mut pkg).unwrap();
        apply(
            &mut pkg,
            &mut state,
            &sample_addition(),
            &mut HashSet::new(),
        )
        .unwrap();
        assert!(pkg.has("xl/tables/table2.xml").unwrap());
        assert!(!pkg.has("xl/tables/table1.xml").unwrap());
    }
}
