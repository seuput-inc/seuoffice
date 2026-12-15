//! PivotTable and cache definition reader. Layout repeats are expanded here
//! so the refresh engine sees complete member vectors. Unsupported source,
//! grouping, filter and value semantics are reported in document order.
use super::*;
use crate::js::at;
use crate::{engine, grouping};
use ooxml_xml::{XNode, parse_ordered};
use std::collections::HashMap;

const LIMIT: &str = "Pivot definition is too large.";

fn parse_part(xml: &str) -> Result<Vec<XNode>, String> {
    if xml.len() > 32 * 1024 * 1024 || xml.matches('<').count() > 500_000 {
        return Err(LIMIT.into());
    }
    parse_ordered(xml, 64).map_err(|e| e.to_string())
}

fn nodes<'a>(roots: &'a [XNode], name: &'static str) -> impl Iterator<Item = &'a XNode> {
    let mut pending = roots.iter().rev().collect::<Vec<_>>();
    std::iter::from_fn(move || {
        while let Some(node) = pending.pop() {
            if node
                .name()
                .is_some_and(|tag| tag.rsplit(':').next() == Some(name))
            {
                return Some(node);
            }
            pending.extend(node.children().iter().rev());
        }
        None
    })
}

fn children<'a>(
    roots: &'a [XNode],
    container: &'static str,
    name: &'static str,
) -> impl Iterator<Item = &'a XNode> {
    nodes(roots, container)
        .next()
        .into_iter()
        .flat_map(move |block| nodes(block.children(), name))
}

fn number(node: &XNode, key: &str) -> f64 {
    node.attr(key).map_or(0., to_number)
}
fn optional(node: &XNode, key: &str) -> Value {
    node.attr(key).map_or(Value::Null, |s| num(to_number(s)))
}

fn layout(block: Option<&XNode>, levels: usize) -> Reply {
    let Some(block) = block else {
        return Ok(json!([{"t":"data","members":[],"depth":0,"dataField":0}]));
    };
    if levels > 16_384 {
        return Err(LIMIT.into());
    }
    let mut members = vec![Value::Null; levels];
    let mut data_field = 0.;
    let mut budget = 1_000_000usize;
    let mut lines = Vec::new();
    for line in nodes(block.children(), "i") {
        let kind = line.attr("t").unwrap_or("data");
        let repeat = number(line, "r");
        if repeat.fract() != 0. || !(0.0..=16_384.).contains(&repeat) {
            return Err("Invalid pivot layout repeat.".into());
        }
        let mut depth = repeat as usize;
        for x in nodes(line.children(), "x") {
            if depth >= 16_384 {
                return Err(LIMIT.into());
            }
            if members.len() <= depth {
                members.resize(depth + 1, Value::Null)
            }
            *members.get_mut(depth).ok_or(LIMIT)? = num(number(x, "v"));
            depth += 1;
        }
        if kind != "data"
            && let Some(rest) = members.get_mut(depth..levels)
        {
            rest.fill(Value::Null)
        }
        if let Some(i) = line.attr("i") {
            data_field = to_number(i)
        }
        budget = budget.checked_sub(members.len() + 8).ok_or(LIMIT)?;
        lines.push(json!({"t":kind,"members":members,"depth":if kind=="grand"{0}else{depth},"dataField":num(data_field)}));
    }
    Ok(Value::Array(lines))
}

fn shared(field: &XNode) -> Value {
    let Some(items) = nodes(field.children(), "sharedItems").next() else {
        return json!([]);
    };
    Value::Array(
        items
            .children()
            .iter()
            .filter_map(|entry| {
                let value = entry.attr("v");
                match entry.name()?.rsplit(':').next()? {
                    "s" | "d" => Some(json!(value.unwrap_or_default())),
                    "n" => Some(num(value.map_or(0., to_number))),
                    "b" => Some(json!(matches!(value, Some("1" | "true")))),
                    "m" => Some(Value::Null),
                    "e" => Some(json!(value.unwrap_or("#ERROR"))),
                    _ => None,
                }
            })
            .collect(),
    )
}

fn groupings(roots: &[XNode], unsupported: &mut Vec<String>) -> HashMap<usize, Value> {
    let mut groups = HashMap::new();
    let Some(v) = nodes(roots, "aioPivotGroupings")
        .next()
        .and_then(|e| e.attr("v"))
    else {
        return groups;
    };
    let mut read = || -> Option<()> {
        if v.len() > 1_048_576 {
            return None;
        }
        for mut entry in serde_json::from_str::<Vec<Value>>(v).ok()? {
            let field = entry.as_object_mut()?.remove("fieldIndex")?.as_f64()?;
            if !grouping::is_valid_grouping(&entry) {
                return None;
            }
            if field >= 0. && field.fract() == 0. {
                groups.insert(field as usize, entry);
            }
        }
        Some(())
    };
    if read().is_none() {
        unsupported.push("grouped-field extension metadata cannot be parsed".into())
    }
    groups
}

fn cache_fields(
    cache: &[XNode],
    mut groups: HashMap<usize, Value>,
    unsupported: &mut Vec<String>,
) -> Result<Vec<Value>, String> {
    let mut fields = Vec::new();
    let mut names = Vec::new();
    let mut grouped = Vec::new();
    for (i, field) in children(cache, "cacheFields", "cacheField").enumerate() {
        if i >= 16_384 {
            return Err(LIMIT.into());
        }
        let name = field.attr("name").unwrap_or_default();
        let mut item = json!({"name":name,"sharedItems":shared(field)});
        if let Some(group) = groups.remove(&i) {
            item["grouping"] = group
        }
        if let Some(formula) = field.attr("formula") {
            item["formula"] = json!(
                jscompat::trim_start(formula)
                    .strip_prefix('=')
                    .unwrap_or(formula)
            );
        } else {
            names.push(name.to_owned())
        }
        if nodes(field.children(), "fieldGroup").next().is_some() {
            grouped.push(format!(
                "grouped field \"{name}\" does not support recompute"
            ));
        }
        fields.push(item);
    }
    let mut budget = 32 * 1024 * 1024usize;
    let cost = names.iter().map(|n| n.len() + 32).sum::<usize>();
    for (i, field) in fields.iter().enumerate() {
        let Some(formula) = field["formula"].as_str() else {
            continue;
        };
        let name = text(&field["name"]);
        if i < names.len() {
            unsupported.push(format!("calculated field \"{name}\" does not come after the source fields, recompute not supported"));
        } else {
            budget = budget.checked_sub(cost).ok_or(LIMIT)?;
            if let Err(e) = crate::formula::parse(formula, &names) {
                unsupported.push(format!(
                    "the formula of calculated field \"{name}\" does not support recompute ({})",
                    e.message()
                ));
            }
        }
    }
    unsupported.extend(grouped);
    Ok(fields)
}

fn filters(roots: &[XNode], unsupported: &mut Vec<String>) -> Vec<Value> {
    let mut filters = Vec::new();
    for filter in children(roots, "filters", "filter") {
        let kind = filter.attr("type").unwrap_or_default();
        let field = num(number(filter, "fld"));
        let measure = num(number(filter, "iMeasureFld"));
        let label = match kind {
            "captionEqual" => Some("equal"),
            "captionContains" => Some("contains"),
            "captionBeginsWith" => Some("beginsWith"),
            _ => None,
        };
        if let Some(op) = label {
            filters.push(json!({"kind":"label","field":field,"op":op,"value":filter.attr("stringValue1").unwrap_or_default()}));
            continue;
        }
        let mut values = nodes(filter.children(), "customFilter")
            .map(|c| c.attr("val").map_or(f64::NAN, to_number));
        let first = values.next().filter(|n| n.is_finite());
        let second = values.next().filter(|n| n.is_finite());
        let top = nodes(filter.children(), "top10")
            .next()
            .filter(|v| v.attr("top") != Some("0"))
            .map(|v| number(v, "val"))
            .filter(|n| n.is_finite() && *n >= 1.);
        match (kind,first,second,top){
            ("count",_,_,Some(n))=>filters.push(json!({"kind":"value","field":field,"dataField":measure,"op":"top","count":num(n)})),
            ("valueGreaterThan",Some(n),_,_)=>filters.push(json!({"kind":"value","field":field,"dataField":measure,"op":"greaterThan","from":num(n)})),
            ("valueBetween",Some(a),Some(b),_)=>filters.push(json!({"kind":"value","field":field,"dataField":measure,"op":"between","from":num(jscompat::math_min(a,b)),"to":num(jscompat::math_max(a,b))})),
            _=>unsupported.push(format!("value/label filter (pivotFilters) type \"{kind}\" does not support recompute"))
        }
    }
    filters
}

fn data_fields(
    table: &[XNode],
    fields: &[Value],
    items: &[Value],
    axes: &[bool],
    unsupported: &mut Vec<String>,
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut formula_budget = 8 * 1024 * 1024usize;
    for raw in children(table, "dataFields", "dataField") {
        if out.len() >= 16_384 {
            return Err(LIMIT.into());
        }
        let name = raw.attr("name").unwrap_or_default();
        let field = number(raw, "fld");
        let subtotal = raw.attr("subtotal").unwrap_or("sum");
        let mut data = json!({"name":name,"field":num(field),"subtotal":subtotal});
        let mode = match raw.attr("showDataAs") {
            Some("percent") => "percentOf",
            Some("normal") | None => "",
            Some(
                mode @ ("percentOfTotal" | "percentOfRow" | "percentOfCol" | "percentOfParentRow"
                | "percentOfParentCol" | "index"),
            ) => mode,
            Some(mode) if engine::needs_base_field(mode) => mode,
            Some(mode) => {
                unsupported.push(format!(
                    "\"show values as\" mode \"{mode}\" does not support recompute"
                ));
                ""
            }
        };
        if !mode.is_empty() {
            data["showDataAs"] = json!(mode)
        }
        if engine::needs_base_field(mode) {
            let base = raw
                .attr("baseField")
                .map(to_number)
                .filter(|v| at(axes, *v) == Some(&true));
            if let Some(base) = base {
                data["baseField"] = num(base);
                if engine::needs_base_item(mode) {
                    let index = raw.attr("baseItem").map(to_number);
                    match index{
                        Some(1048828.0|1048829.0)=>unsupported.push(format!("the \"(previous)\"/\"(next)\" base item of data field \"{name}\" does not support recompute")),
                        Some(i) if at(items,base).and_then(|v|at(array(v),i)).is_some()=>data["baseItem"]=num(i),
                        _=>unsupported.push(format!("the base item of data field \"{name}\" does not support recompute"))
                    }
                }
            } else {
                unsupported.push(format!(
                    "the base field of data field \"{name}\" does not support recompute"
                ));
            }
        }
        if let Some(formula) = at(fields, field).and_then(|v| v["formula"].as_str()) {
            formula_budget = formula_budget.checked_sub(formula.len()).ok_or(LIMIT)?;
            data["formula"] = json!(formula)
        }
        out.push(data);
    }
    for data in &out {
        let agg = text(&data["subtotal"]);
        if !matches!(
            agg,
            "sum"
                | "count"
                | "average"
                | "max"
                | "min"
                | "product"
                | "countNums"
                | "stdDev"
                | "stdDevp"
                | "var"
                | "varp"
        ) {
            unsupported.push(format!("aggregation \"{agg}\" does not support recompute"))
        }
    }
    if out.is_empty() {
        unsupported.push("this pivot table has no data fields".into())
    }
    Ok(out)
}

pub(super) fn parse(table: &str, cache: &str, external: bool) -> Reply {
    let table = parse_part(table)?;
    let location = nodes(&table, "location")
        .next()
        .ok_or("pivotTable part has no location element.")?;
    let output = location
        .attr("ref")
        .filter(|s| !s.is_empty())
        .ok_or("pivotTable location has no ref.")?;
    let mut unsupported = Vec::new();
    let cache = parse_part(cache)?;
    let source = nodes(&cache, "worksheetSource").next();
    let (sheet, reference) = match source {
        None => {
            unsupported.push(
                "the data source is not a worksheet range (external/consolidated source)".into(),
            );
            ("", "")
        }
        Some(_) if external => {
            unsupported.push("the data source is a range of another workbook".into());
            ("", "")
        }
        Some(source) => {
            let sheet = source.attr("sheet").unwrap_or_default();
            let reference = source.attr("ref").unwrap_or_default();
            if sheet.is_empty() || reference.is_empty() {
                unsupported.push(
                    "the data source uses a defined name, recompute not supported yet".into(),
                );
            }
            (sheet, reference)
        }
    };
    let groups = groupings(&table, &mut unsupported);
    let fields = cache_fields(&cache, groups, &mut unsupported)?;
    let items = children(&table, "pivotFields", "pivotField")
        .map(|field| {
            Value::Array(
                children(field.children(), "items", "item")
                    .filter(|node| node.attr("t").is_none())
                    .map(|node| json!({"x":optional(node,"x"),"hidden":node.attr("h")==Some("1")}))
                    .collect(),
            )
        })
        .collect::<Vec<_>>();
    let read_axis = |tag| {
        children(&table, tag, "field")
            .map(|e| num(number(e, "x")))
            .collect::<Vec<_>>()
    };
    let rows = read_axis("rowFields");
    let cols = read_axis("colFields");
    let mut axes = vec![false; fields.len()];
    for i in rows.iter().chain(&cols).filter_map(js_number) {
        if i >= 0.
            && i.fract() == 0.
            && let Some(flag) = axes.get_mut(i as usize)
        {
            *flag = true
        }
    }
    let data = data_fields(&table, &fields, &items, &axes, &mut unsupported)?;
    let pages = children(&table, "pageFields", "pageField")
        .map(|node| {
            let i = number(node, "fld");
            if i >= 0.
                && i.fract() == 0.
                && let Some(flag) = axes.get_mut(i as usize)
            {
                *flag = true
            }
            json!({"field":num(i),"item":optional(node,"item")})
        })
        .collect::<Vec<_>>();
    for (field, is_dimension) in fields.iter().zip(axes) {
        if is_dimension && field.get("formula").is_some() {
            unsupported.push(format!(
                "calculated field \"{}\" is used as a dimension, recompute not supported",
                text(&field["name"])
            ));
        }
    }
    let filters = filters(&table, &mut unsupported);
    let row_lines = layout(nodes(&table, "rowItems").next(), rows.len())?;
    let col_lines = layout(nodes(&table, "colItems").next(), cols.len())?;
    let mut out = json!({
        "outputRef":output,
        "firstDataRow":num(location.attr("firstDataRow").map_or(1.,to_number)),
        "firstDataCol":num(location.attr("firstDataCol").map_or(1.,to_number)),
        "sourceSheet":sheet,"sourceRef":reference,"unsupported":unsupported
    });
    let count = |key: &str| {
        location
            .attr(key)
            .map(to_number)
            .filter(|v| v.fract() == 0. && *v > 0.)
    };
    match (count("rowPageCount"), count("colPageCount")) {
        (Some(r), Some(c)) => {
            out["pageRows"] = num(r);
            out["pageColumns"] = num(c);
        }
        (None, None) if pages.is_empty() => {
            out["pageRows"] = json!(0);
            out["pageColumns"] = json!(0);
        }
        _ => {}
    }
    out["fields"] = Value::Array(fields);
    out["fieldItems"] = Value::Array(items);
    out["rowFields"] = Value::Array(rows);
    out["colFields"] = Value::Array(cols);
    out["rowLines"] = row_lines;
    out["colLines"] = col_lines;
    out["dataFields"] = Value::Array(data);
    out["pageFields"] = Value::Array(pages);
    out["filters"] = Value::Array(filters);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_carry_leading_members_and_subtotals_clear_the_tail() -> Result<(), String> {
        let table = r#"<pivotTableDefinition><location ref="B3:C7"/>
            <rowFields><field x="0"/><field x="1"/></rowFields>
            <rowItems><i><x v="1"/><x v="2"/></i><i r="1"><x v="3"/></i>
            <i t="default" r="1"/></rowItems></pivotTableDefinition>"#;
        let cache = r#"<pivotCacheDefinition><worksheetSource ref="A1:B3" sheet="Data"/></pivotCacheDefinition>"#;
        let result = parse(table, cache, true)?;
        assert_eq!(result["sourceSheet"], "");
        assert_eq!(result["sourceRef"], "");
        assert_eq!(result["rowLines"][1]["members"][0], 1.);
        assert_eq!(result["rowLines"][1]["members"][1], 3.);
        assert_eq!(result["rowLines"][2]["members"][1], Value::Null);
        Ok(())
    }

    #[test]
    fn rejects_unbounded_member_repeats() {
        let table = r#"<pivotTableDefinition><location ref="B3:C7"/>
            <rowItems><i r="4294967294"><x/></i></rowItems></pivotTableDefinition>"#;
        assert_eq!(
            parse(table, "<pivotCacheDefinition/>", false),
            Err("Invalid pivot layout repeat.".into())
        );
    }
}
