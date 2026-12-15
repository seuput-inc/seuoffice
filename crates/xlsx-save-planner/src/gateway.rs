//! Synchronous operations shared by the renderer reactor and office-wasm.
//! A host owns package I/O. Only the parts needed for a call cross this boundary.
mod parts;
mod workbook;
use crate::slicers::read as slicer;
use crate::{
    cells, conditional_format as cf, external_links, formulas, notes,
    package::{MemSource, PackageEditor},
    page_setup, redaction, sheets,
    structure::{self, Axis, Shift, Span},
    styles::StylesheetEditor,
    xml,
};
use serde_json::{Value, json};
use std::collections::HashSet;

pub fn gateway_call(name: &str, request: &str) -> Result<String, String> {
    if request.len() > 64 * 1024 * 1024 {
        return Err("Workbook request too large.".into());
    }
    let args: Vec<Value> = serde_json::from_str(request).map_err(|e| e.to_string())?;
    let output = run(name, &args)?;
    serde_json::to_string(&output).map_err(|e| e.to_string())
}

fn strings(v: &Value) -> Result<Vec<String>, String> {
    array(v)?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Expected a string.".into())
        })
        .collect()
}
fn array(v: &Value) -> Result<&[Value], String> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "Expected an array.".into())
}
fn shift(v: &Value) -> Result<Shift, String> {
    let number = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_i64)
            .filter(|x| x.unsigned_abs() <= 9_007_199_254_740_991)
            .ok_or("Invalid structural shift.")
    };
    let span = |v: &Value| {
        Ok::<_, String>(Span {
            start: number(v, "start")?,
            end: number(v, "end")?,
        })
    };
    if let Some(s) = v.get("swap") {
        Ok(Shift::Swap {
            first: span(&s["first"])?,
            second: span(&s["second"])?,
        })
    } else if let Some(s) = v.get("deleted").filter(|s| !s.is_null()) {
        Ok(Shift::Delete { deleted: span(s)? })
    } else {
        Ok(Shift::Insert {
            boundary: number(v, "boundary")?,
            count: number(v, "delta")?,
        })
    }
}

fn run(name: &str, args: &[Value]) -> Result<Value, String> {
    let arg = |i: usize| args.get(i).ok_or("Missing gateway argument.");
    let text = |i| arg(i)?.as_str().ok_or("Expected text.");
    let first = arg(0)?;
    Ok(match name {
        "reads" => {
            let reads = file_parse::xlsx_formula_reads::formula_reads(text(0)?)
                .map_err(|e| e.to_string())?;
            json!({"reads":reads.reads,"names":reads.names,"unknown":reads.reason})
        }
        "derived" => {
            let sheets: Vec<file_parse::xlsx_formula_reads::ReadsSheet> =
                serde_json::from_value(first.clone()).map_err(|e| e.to_string())?;
            let names: Vec<file_parse::xlsx_formula_reads::NameDefinition> =
                serde_json::from_value(arg(1)?.clone()).map_err(|e| e.to_string())?;
            json!(
                file_parse::xlsx_formula_reads::cells_derived_from_withheld(
                    &sheets,
                    &names,
                    arg(2)?.as_f64().unwrap_or(f64::INFINITY)
                )
                .map_err(|e| e.to_string())?
            )
        }
        name if name.starts_with("connections.") => crate::connections::call(name, args)?,
        "dates" => workbook::date_styles(text(0)?)?,
        "dateFormat" => Value::Bool(workbook::date_format(text(0)?)?),
        "serial" => Value::String(workbook::serial(
            first.as_f64().ok_or("Invalid serial.")?,
            arg(1)?.as_bool() == Some(true),
        )),
        "rows" => workbook::rows(
            text(0)?,
            array(arg(1)?)?,
            array(arg(2)?)?,
            arg(3)?.as_bool() == Some(true),
        )?,
        "shared" => workbook::shared(text(0)?)?,
        "snapshot" => workbook::snapshot(text(0)?, array(arg(1)?)?)?,
        "editCell" => workbook::edit(text(0)?, text(1)?, args.get(2))?,
        "partLinks" => parts::links(text(0)?, text(1)?, arg(2)?.as_str(), array(arg(3)?)?)?,
        "sheetList" => parts::sheet_list(text(0)?)?,
        "sheetPath" => Value::String(parts::worksheet_path(text(0)?, text(1)?)?),
        "rename" => Value::String(parts::rename(text(0)?, text(1)?, text(2)?)?),
        "styles" => parts::styles(text(0)?, array(arg(1)?)?)?,
        "removeRelationship" => {
            Value::String(parts::remove(text(0)?, "Relationship", "Id", text(1)?)?)
        }
        "removeOverride" => Value::String(parts::remove(
            text(0)?,
            "Override",
            "PartName",
            &format!("/{}", text(1)?),
        )?),
        "relationships" => {
            let elements = xml::root_elements(text(0)?, "Relationship")?;
            Value::Array(elements.into_iter().filter_map(|e| {
                let target=e.attribute("Target")?;
                let kind=e.attribute("Type")?;
                let external=e.attribute("TargetMode")==Some("External");
                Some(json!({"type":kind,"target":target,"id":e.attribute("Id"),"external":external}))
            }).collect())
        }
        "legacyHash" => Value::String(legacy_hash(text(0)?)),
        "elementText" => Value::String(sheets::element_text(text(0)?)),
        "attrs" => json!(xml::attrs(text(0)?)?),
        "elements" => element_positions(text(0)?, text(1)?, arg(2)?.as_bool() == Some(true))?,
        "canonical" => Value::String(crate::normalize::canonical_xml_spelling(text(0)?)?),
        "decodeXml" => Value::String(file_parse::xlsx::workbook_decode_xml_entities(text(0)?)),
        "decodeEscapes" => Value::String(xml::decode_xlsx_escapes(text(0)?)),
        "encodeEscapes" => Value::String(xml::encode_xlsx_escapes(text(0)?)),
        "styleEntries" => json!(crate::style_entries::resolved(text(0)?, text(1)?)),
        "iconOrder" => Value::Bool(first.as_array().is_some_and(|a| cf::icon_order(a).is_ok())),
        "tableName" => json!(xml::first_element(text(0)?, "table")?.and_then(|e| {
            e.attribute("displayName")
                .or_else(|| e.attribute("name"))
                .map(str::to_owned)
        })),
        "pageSetup" => Value::String(page_setup::apply_sheet(text(0)?, arg(1)?)?),
        "pivotSourceExternal" => {
            let xml = text(0)?;
            let Some(source) = xml::elements(xml, "worksheetSource", false)?
                .into_iter()
                .next()
            else {
                return Ok(Value::Bool(false));
            };
            let tag = xml
                .get(source.start..source.open_end)
                .ok_or("Invalid source tag.")?;
            let prefix = xml.get(..source.start).ok_or("Invalid source offset.")?;
            Value::Bool(
                file_parse::xlsx_formula_redaction::relationship_id_of(tag, prefix)
                    .map_err(|e| e.to_string())?
                    .is_some(),
            )
        }
        "relationshipId" => json!(
            file_parse::xlsx_formula_redaction::relationship_id_of(text(0)?, text(1)?)
                .map_err(|e| e.to_string())?
        ),
        "slicerBindings" => slicer::bindings(text(0)?, text(1)?)?,
        "slicerHosts" => slicer::hosts(text(0)?, text(1)?)?,
        "slicerCache" => slicer::cache(text(0)?, text(1)?)?,
        "slicerDefinition" => slicer::definition(text(0)?)?,
        "slicerControls" => slicer::controls(text(0)?)?,
        "resolveTarget" => Value::String(crate::resolve_rel_target(text(0)?, text(1)?)?),
        "relsPath" => Value::String(xml::rels_path(text(0)?)),
        "normalize" => Value::String(crate::normalize_ooxml_part_prefix(text(0)?)?),
        "appendNames" => Value::String(xml::append_defined_names(text(0)?, text(1)?)?),
        "nextRel" => Value::String(sheets::next_free_relationship_id(text(0)?)),
        "validateSheet" => {
            sheets::validate_sheet_name(text(0)?)?;
            Value::Null
        }
        "addresses" => Value::String(cells::infer_addresses(text(0)?)?),
        "shiftArea" => redaction::moved_mark(first, array(arg(1)?)?)?.unwrap_or(Value::Null),
        "shiftFormula" => Value::String(structure::shift_formula_text(
            text(0)?,
            text(1)?,
            shift(arg(2)?)?,
            if text(3)? == "column" {
                Axis::Column
            } else {
                Axis::Row
            },
            arg(4)?.as_bool() == Some(true),
        )?),
        "qualifier" => Value::Bool(sheets::qualifier_matches(text(0)?, text(1)?)),
        "spills" => Value::Bool(formulas::spills_dynamic_array(text(0)?)),
        "markers" => Value::String(formulas::with_future_function_markers(text(0)?)),
        "readMarks" => file_parse::xlsx::workbook_redaction_part(text(0)?)?,
        "readMirror" => {
            file_parse::xlsx::workbook_redaction_mirror_in_order(text(0)?, &strings(arg(1)?)?)?
        }
        "writeMirror" => Value::String(redaction::apply_mirror(
            text(0)?,
            array(arg(1)?)?,
            &strings(arg(2)?)?,
        )?),
        "writeMarks" => Value::String(redaction::serialize(array(first)?)?),
        "moveMarks" => Value::Array(redaction::rekey(
            array(first)?,
            Some(arg(1)?),
            array(arg(2)?)?,
        )?),
        "markPlan" => {
            let mut source = MemSource::new(
                arg(1)?
                    .as_object()
                    .ok_or("Invalid package.")?
                    .iter()
                    .map(|(k, v)| (k, v.as_str().unwrap_or_default())),
            );
            let mut pkg = PackageEditor::new(&mut source);
            let mut touched = HashSet::new();
            redaction::apply_part(&mut pkg, &mut touched, array(first)?)?;
            let plan = pkg.into_plan(touched);
            json!({"write":plan.replaced,"add":plan.added,"remove":plan.removed_entries,"touched":plan.touched_entries})
        }
        "legacyComments" => notes::read_legacy(text(0)?)?,
        "personId" => Value::String(person_id(text(0)?)),
        "dxf" => Value::String(cf::dxf(Some(first))),
        "cfReason" => {
            let mut styles = StylesheetEditor::new(
                r#"<styleSheet><fonts count="1"><font/></fonts><fills count="1"><fill/></fills><cellXfs count="1"><xf/></cellXfs></styleSheet>"#,
                "m/d/yy",
            )?;
            let wire = json!({"rule":first,"ranges":[{"startRow":0,"endRow":0,"startColumn":0,"endColumn":0}]});
            json!(cf::serialize_rule(&wire, 1, &mut styles).err())
        }
        "linkSheet" | "linkBook" | "linkChart" => {
            let broken = array(arg(1)?)?
                .iter()
                .map(|n| {
                    n.as_u64()
                        .and_then(|i| usize::try_from(i).ok())
                        .ok_or("Invalid link index.")
                })
                .collect::<Result<HashSet<_>, _>>()?;
            let transform = match name {
                "linkSheet" => external_links::sheet,
                "linkBook" => external_links::workbook,
                _ => external_links::chart,
            };
            Value::String(transform(text(0)?, &broken)?)
        }
        _ => return Err(format!("Unknown workbook operation {name}")),
    })
}

fn person_id(name: &str) -> String {
    let [a, b, c, d] = [0u32, 1, 2, 3].map(|seed| {
        let hash = 0x811c9dc5 ^ seed.wrapping_mul(0x9e3779b9);
        seed.to_string()
            .chars()
            .chain([':'])
            .chain(name.chars())
            .fold(hash, |h, ch| (h ^ ch as u32).wrapping_mul(0x01000193))
    });
    format!(
        "{{{a:08X}-{:04X}-{:04X}-{:04X}-{:04X}{d:08X}}}",
        b >> 16,
        b & 65535,
        c >> 16,
        c & 65535
    )
}

// Rust byte positions become UTF-16 offsets for String.slice. Nested elements
// can finish out of order, so visit all boundaries in a single forward pass.
fn element_positions(text: &str, local: &str, root_only: bool) -> Result<Value, String> {
    let elements = xml::elements(text, local, root_only)?;
    if elements.len() > 200_000 {
        return Err("Too many XML elements.".into());
    }
    let mut positions = std::collections::BTreeMap::new();
    for e in &elements {
        for offset in [e.start, e.open_end, e.close_start, e.end] {
            positions.insert(offset, 0);
        }
    }
    let (mut last, mut units) = (0, 0);
    for (&offset, value) in &mut positions {
        units += text
            .get(last..offset)
            .ok_or("Invalid XML offset.")?
            .encode_utf16()
            .count();
        *value = units;
        last = offset;
    }
    let offset = |i| positions.get(&i).copied().ok_or("Invalid XML boundary.");
    let mut out = Vec::with_capacity(elements.len());
    for e in elements {
        out.push(json!({"name":e.name,"start":offset(e.start)?,"openEnd":offset(e.open_end)?,"closeStart":offset(e.close_start)?,"end":offset(e.end)?,"attributes":e.attributes}));
    }
    Ok(Value::Array(out))
}

// The high and low UTF-16 units are folded separately, in reverse order.
fn legacy_hash(password: &str) -> String {
    let rotate = |n: u32| ((n >> 14) & 1) | ((n << 1) & 0x7fff);
    let mut hash = 0u32;
    let mut length = 0u32;
    for ch in password.chars().rev() {
        for &unit in ch.encode_utf16(&mut [0; 2]).iter().rev() {
            hash = rotate(hash) ^ u32::from(unit);
            length += 1;
        }
    }
    format!("{:04X}", rotate(hash) ^ length ^ 0xce4b)
}
