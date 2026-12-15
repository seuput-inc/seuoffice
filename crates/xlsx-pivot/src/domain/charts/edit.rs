//! Chart state edits preserve fields the operation did not replace. Cache
//! metadata is only valid while the corresponding source remains intact.
use super::*;
use serde_json::Map;
use std::collections::BTreeMap;

type Object = Map<String, Value>;

pub(super) fn transpose(series: &[Value], names: &[Value], labels: &[Value]) -> Reply {
    if labels.is_empty() {
        return Ok(Value::Null);
    }
    if series.len() > 16_384
        || names.len() != series.len()
        || names.iter().map(|v| text(v).len()).sum::<usize>() > 524_288
        || names.iter().any(|v| !v.is_string())
    {
        return Err("Chart series too large".into());
    }
    let mut out = Vec::new();
    for (i, label) in labels.iter().take(24).enumerate() {
        let name = jscompat::prefix_utf16(text(label), 255);
        let values = series
            .iter()
            .map(|s| js_number(&s["values"][i]).map_or_else(|| json!(0), num))
            .collect::<Vec<_>>();
        out.push(json!({"name":name,"values":values,"categories":names}))
    }
    Ok(Value::Array(out))
}

fn copy_fields(out: &mut Object, source: &Value, fields: &[&str]) {
    for &key in fields {
        if let Some(value) = source.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
}

fn merge_points(item: &mut Object, patch: &Value, field: &str, key: &str) {
    let Some(patch) = patch.as_object() else {
        return;
    };
    let mut points = BTreeMap::new();
    for entry in item.get(field).map_or(&[][..], array) {
        if let Some(i) = entry["index"].as_u64() {
            points.insert(i, entry[key].clone());
        }
    }
    for (i, value) in patch {
        if let Ok(i) = i.parse::<u64>() {
            points.insert(i, value.clone());
        }
    }
    item.insert(
        field.into(),
        Value::Array(
            points
                .into_iter()
                .map(|(i, value)| json!({"index":i,(key):value}))
                .collect(),
        ),
    );
}

pub(super) fn apply(chart: &Value, edit: &Value) -> Reply {
    let mut out = chart.as_object().ok_or("Invalid chart")?.clone();
    let replacement = edit["seriesSet"].as_array();
    let entries = replacement.map_or_else(|| array(&chart["series"]), Vec::as_slice);
    if entries.len() > 16_384 {
        return Err("Too many chart series".into());
    }
    let kind = text(&edit["chartType"]);
    let override_plot = match kind {
        "column" | "bar" => Some("barChart"),
        "line" => Some("lineChart"),
        "area" => Some("areaChart"),
        "pie" => Some("pieChart"),
        "doughnut" => Some("doughnutChart"),
        _ => None,
    };
    let includes_bar = override_plot.map_or_else(
        || array(&chart["chartTypes"]).iter().any(|p| p == "barChart"),
        |p| p == "barChart",
    );
    if let Some(plot) = override_plot {
        out.insert("chartTypes".into(), json!([plot]));
        if includes_bar {
            out.insert(
                "barDirection".into(),
                json!(if kind == "bar" { "bar" } else { "col" }),
            );
        }
    } else if replacement.is_some() && entries.iter().all(|entry| entry.get("plot").is_some()) {
        let families = ["barChart", "lineChart"]
            .into_iter()
            .filter(|name| entries.iter().any(|s| s["plot"] == *name))
            .collect::<Vec<_>>();
        out.insert("chartTypes".into(), json!(families));
    }
    copy_fields(
        &mut out,
        edit,
        &[
            "title",
            "legend",
            "dataLabels",
            "dataLabelPosition",
            "dataLabelFormat",
            "grouping",
            "gridlines",
            "gapWidthPct",
            "holeSizePct",
        ],
    );
    if edit["grouping"] == "clustered" && !includes_bar {
        out.insert("grouping".into(), json!("standard"));
    }
    if let Some(titles) = edit["axisTitles"].as_object() {
        let mut merged = chart["axisTitles"].as_object().cloned().unwrap_or_default();
        merged.extend(titles.clone());
        out.insert("axisTitles".into(), Value::Object(merged));
    }
    if let Some(axis) = edit["valueAxis"].as_object() {
        let mut merged = Map::new();
        for key in ["min", "max"] {
            let value = axis.get(key).unwrap_or(&chart["valueAxis"][key]);
            if js_number(value).is_some() {
                merged.insert(key.into(), value.clone());
            }
        }
        if merged.is_empty() {
            out.remove("valueAxis");
        } else {
            out.insert("valueAxis".into(), Value::Object(merged));
        }
    }
    let fallback = array(&chart["series"][0]["categories"]);
    let mut fallback_budget = 16 * 1024 * 1024usize;
    let mut patches = BTreeMap::new();
    for patch in array(&edit["series"]) {
        if let Some(i) = patch["index"].as_u64() {
            patches.entry(i).or_insert(patch);
        }
    }
    let mut series = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let mut item = if replacement.is_some() {
            let mut item = Map::new();
            copy_fields(
                &mut item,
                entry,
                &[
                    "name",
                    "categories",
                    "values",
                    "valuesRef",
                    "categoriesRef",
                    "color",
                    "plot",
                    "secondaryAxis",
                ],
            );
            if !item.contains_key("categories") {
                let mut categories = Vec::new();
                for category in fallback.iter().take(array(&entry["values"]).len()) {
                    let label = category.as_str().ok_or("Invalid chart category")?;
                    fallback_budget = fallback_budget
                        .checked_sub(label.len() + 32)
                        .ok_or("Chart labels too large")?;
                    categories.push(Value::String(label.to_owned()));
                }
                item.insert("categories".into(), Value::Array(categories));
            }
            item
        } else {
            entry.as_object().ok_or("Invalid chart series")?.clone()
        };
        if override_plot.is_some() {
            item.remove("plot");
            item.remove("secondaryAxis");
        }
        let key = i.to_string();
        if let Some(color) = edit["seriesColors"].get(&key) {
            item.insert("color".into(), color.clone());
        }
        merge_points(
            &mut item,
            &edit["pointColors"][&key],
            "pointColors",
            "color",
        );
        if i == 0 {
            merge_points(
                &mut item,
                &edit["pointExplosions"],
                "pointExplosions",
                "pct",
            );
            copy_fields(&mut item, edit, &["explosionPct"]);
        }
        if let Some(data) = patches.get(&(i as u64)) {
            copy_fields(
                &mut item,
                data,
                &["name", "values", "categories", "valuesRef", "categoriesRef"],
            );
            if data.get("values").is_some() {
                item.remove("blanks");
            }
            if data.get("categories").is_some() {
                item.remove("categoryGroups");
            }
        }
        series.push(Value::Object(item));
    }
    out.insert("series".into(), Value::Array(series));
    Ok(Value::Object(out))
}
