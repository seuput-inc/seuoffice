//! Declarative workbook defined names, retaining unmodelled entries.
use super::{
    formulas,
    xml::{self, JsonExt, append_defined_names, escape, escape_text, is_match, regex_flags},
};
use serde_json::Value;
use std::collections::HashSet;
fn valid(name: &str) -> Result<bool, String> {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || matches!(name.to_lowercase().as_str(), "true" | "false")
    {
        return Ok(false);
    }
    Ok(regex_flags(r"^[\p{L}_\\][\p{L}\p{N}_.\\]*$", "u")?
        .try_test(name)
        .map_err(|e| e.to_string())?
        && !is_match(name, r"^(?:[A-Za-z]{1,3}[0-9]+|[Rr][0-9]*[Cc][0-9]*)$")?)
}
pub(super) fn apply(workbook: &str, state: &Value) -> Result<String, String> {
    let preserve: HashSet<&str> = state
        .arr_or_empty("preserveNames")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let names = state.req_arr("names", "Defined names must be an array.")?;
    let existing = xml::root_elements(workbook, "definedName")?;
    let preserved: HashSet<_> = existing
        .iter()
        .filter_map(|el| {
            let name = el.attribute("name").filter(|n| preserve.contains(n))?;
            Some((
                name.to_owned(),
                el.attribute("localSheetId").unwrap_or("-1").to_owned(),
            ))
        })
        .collect();
    let (mut seen, mut additions) = (HashSet::new(), String::new());
    for entry in names {
        let name = entry.str_or("name");
        if !valid(name)? {
            return Err(format!("\"{name}\" is not a valid defined name."));
        }
        if name.starts_with("_xlnm") {
            return Err("Names starting with \"_xlnm\" are reserved by Excel.".into());
        }
        let index = entry.u64_f("sheetIndex");
        let key = (
            name.to_owned(),
            index.map_or_else(|| "-1".into(), |i| i.to_string()),
        );
        if preserved.contains(&key) {
            return Err(format!(
                "The name \"{name}\" also exists in a form the editor cannot model — saving would duplicate it."
            ));
        }
        if !seen.insert(key) {
            return Err(format!("The name \"{name}\" is defined twice."));
        }
        let formula = entry.str_or("formula");
        additions.push_str(&format!(
            "<definedName name=\"{}\"{}>{}</definedName>",
            escape(name),
            index
                .map(|i| format!(" localSheetId=\"{i}\""))
                .unwrap_or_default(),
            escape_text(&formulas::with_future_function_markers(
                formula.strip_prefix('=').unwrap_or(formula)
            ))
        ));
    }
    let mut out = workbook.to_owned();
    for e in existing.into_iter().rev() {
        let name = e.attribute("name").unwrap_or("");
        if !name.starts_with("_xlnm")
            && !matches!(e.attribute("hidden"), Some("1" | "true"))
            && !preserve.contains(name)
        {
            out.replace_range(e.start..e.end, "");
        }
    }
    append_defined_names(&out, &additions)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_builtins_and_refuses_duplicate() {
        let xml = "<workbook><sheets/><definedNames><definedName name=\"_xlnm.Print_Area\">a</definedName><definedName name=\"old\">b</definedName></definedNames></workbook>";
        let result = apply(
            xml,
            &serde_json::json!({"names":[{"name":"new_name","formula":"=1"}],"preserveNames":[]}),
        )
        .unwrap();
        assert!(
            result.contains("_xlnm.Print_Area")
                && result.contains("new_name")
                && !result.contains("name=\"old\"")
        );
        assert!(apply(xml,&serde_json::json!({"names":[{"name":"x","formula":"1"},{"name":"x","formula":"2"}],"preserveNames":[]})).is_err());
    }
}
