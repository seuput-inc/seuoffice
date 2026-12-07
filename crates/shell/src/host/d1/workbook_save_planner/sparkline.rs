//! Append x14 sparkline groups to worksheet extensions.
use super::{
    package::PackageEditor,
    state::PlannerState,
    xml::{JsonExt, column_index, escape_text, insert_at, regex, regex_flags},
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

fn valid_cell(cell: &str) -> Result<(), String> {
    let found = regex(r"^\$?([A-Z]+)\$?([1-9][0-9]*)$")?
        .try_exec(cell.trim_matches(jscompat::is_js_space))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Invalid cell address: {cell}"))?;
    let column = column_index(found.get(1).unwrap_or("")).map_or(u64::MAX, |c| c as u64 + 1);
    let row = found
        .get(2)
        .unwrap_or("")
        .parse::<u64>()
        .unwrap_or(u64::MAX);
    if row > 1_048_576 || column > 16_384 {
        return Err(format!("\"{cell}\" is outside the worksheet grid."));
    }
    Ok(())
}
fn group(item: &Value) -> Result<String, String> {
    let kind = item.str_or("type");
    let attr = if kind == "line" {
        String::new()
    } else {
        format!(" type=\"{kind}\"")
    };
    let color = if let Some(c) = item.str_f("color") {
        let hex = c.trim_matches(jscompat::is_js_space);
        if hex.len() != 7
            || !hex.starts_with('#')
            || !hex[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(format!("\"{c}\" is not a #RRGGBB color."));
        }
        format!("FF{}", hex[1..].to_ascii_uppercase())
    } else {
        "FF376092".into()
    };
    let mut body = String::new();
    for cell in item.req_arr("cells", "Sparkline group has no cells.")? {
        let host = cell.req_str("cell", "Sparkline cell has no address.")?;
        let source = cell.req_str("sourceRef", "Sparkline cell has no source.")?;
        valid_cell(host)?;
        body.push_str(&format!(
            "<x14:sparkline><xm:f>{}</xm:f><xm:sqref>{host}</xm:sqref></x14:sparkline>",
            escape_text(source)
        ));
    }
    Ok(format!(
        "<x14:sparklineGroup displayEmptyCellsAs=\"gap\"{attr}><x14:colorSeries rgb=\"{color}\"/><x14:colorNegative rgb=\"FFD00000\"/><x14:sparklines>{body}</x14:sparklines></x14:sparklineGroup>"
    ))
}
fn add(xml: &str, groups: &[&Value]) -> Result<String, String> {
    let mut seen = HashSet::new();
    for item in groups {
        for cell in item.req_arr("cells", "Sparkline group has no cells.")? {
            let cell = cell.req_str("cell", "Sparkline cell has no address.")?;
            if !seen.insert(cell) || xml.contains(&format!("<xm:sqref>{cell}</xm:sqref>")) {
                return Err(format!("{cell} already has a sparkline."));
            }
        }
    }
    let body = groups
        .iter()
        .map(|item| group(item))
        .collect::<Result<String, _>>()?;
    let wrap = |body: &str| {
        format!(
            "<x14:sparklineGroups xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\">{body}</x14:sparklineGroups>"
        )
    };
    let ext = regex_flags(
        r#"<ext\b[^>]*\buri="\{05C60535-1F16-4FD2-B633-F4F36F0B64E0\}"[^>]*>"#,
        "i",
    )?;
    if let Some(found) = ext
        .try_exec(xml)
        .map_err(|e| e.to_string())?
        .filter(|m| !m.as_str().ends_with("/>"))
    {
        let close = xml[found.start()..]
            .find("</ext>")
            .map(|at| found.start() + at)
            .ok_or("The sparkline ext element is malformed.")?;
        let block = &xml[found.start()..close];
        return Ok(if let Some(at) = block.rfind("</x14:sparklineGroups>") {
            insert_at(xml, found.start() + at, &body)
        } else {
            insert_at(xml, close, &wrap(&body))
        });
    }
    let extension = format!(
        "<ext uri=\"{{05C60535-1F16-4fd2-B633-F4F36F0B64E0}}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\">{}</ext>",
        wrap(&body)
    );
    if let Some(at) = xml.rfind("</extLst>")
        && xml.rfind("</sheetData>").is_none_or(|end| at > end)
    {
        return Ok(insert_at(xml, at, &extension));
    }
    let at = xml
        .rfind("</worksheet>")
        .ok_or("Worksheet has no closing element.")?;
    Ok(insert_at(xml, at, &format!("<extLst>{extension}</extLst>")))
}
pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    request: &Value,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    let (mut groups, mut indices): (Vec<(&str, Vec<&Value>)>, HashMap<_, _>) =
        (Vec::new(), HashMap::new());
    for item in request.arr_or_empty("sparklineAdditions") {
        let name = item.req_str("sheetName", "Sparkline group has no sheet name.")?;
        let index = *indices.entry(name).or_insert_with(|| {
            groups.push((name, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(item);
    }
    for (name, groups) in groups {
        let path = state.path_for(pkg, name)?;
        let xml = pkg.read_text(&path)?;
        pkg.write_touched(&path, add(&xml, &groups)?, touched)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adds_and_rejects_duplicate_hosts() {
        let group =
            serde_json::json!({"type":"line","cells":[{"cell":"A1","sourceRef":"Sheet1!B1:B2"}]});
        let xml = add("<worksheet><sheetData/></worksheet>", &[&group]).unwrap();
        assert!(xml.contains("<xm:sqref>A1</xm:sqref>"));
        assert!(add(&xml, &[&group]).is_err());
        assert!(valid_cell("XFE1").is_err());
    }
}
