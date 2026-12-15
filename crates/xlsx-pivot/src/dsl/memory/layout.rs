use super::*;

fn resolve(color: &Value, options: &Value) -> Result<Value> {
    let normalized = domain::call("domain.normalizeStyleColor", std::slice::from_ref(color))?;
    if normalized.is_string() {
        return Ok(normalized);
    }
    let index = get(&normalized, "theme").as_u64().unwrap_or_default() as usize;
    let base = arg(list(options, "palette"), index);
    domain::call(
        "domain.applyTint",
        &[base.clone(), get(&normalized, "tint").clone()],
    )
}

fn patch(format: &Value, options: &Value) -> Result<Object> {
    let mut patch = Object::new();
    for (field, value) in format.as_object().ok_or("Invalid format.")? {
        let key = if field == "fill" { "fillColor" } else { field };
        let value = if value.is_null() {
            Value::Null
        } else {
            match field.as_str() {
                "fontColor" | "fillColor" => resolve(value, options)?,
                "fill" => {
                    let color = if let Some(gradient) = value.get("gradient") {
                        get(arg(list(gradient, "stops"), 0), "color")
                    } else {
                        get(value, "fg")
                    };
                    if color.is_null() {
                        continue;
                    }
                    resolve(color, options)?
                }
                "border" if value.get("color").is_some() => {
                    let mut border = value.clone();
                    object(&mut border)?
                        .insert("color".into(), resolve(get(value, "color"), options)?);
                    border
                }
                _ => value.clone(),
            }
        };
        patch.insert(key.to_owned(), value);
    }
    Ok(patch)
}

fn grid_value(sheet: &Value, row: u32, col: u32) -> &Value {
    get(get(get(sheet, "cells"), &address(row, col)), "value")
}

fn series_edit(sheets: &[Value], visual: &Value, op: &Value) -> Result<Value> {
    let chart = get(visual, "chart");
    let mut edit = Object::new();
    for key in [
        "title",
        "chartType",
        "seriesColors",
        "legend",
        "dataLabels",
        "grouping",
        "axisTitles",
    ] {
        if let Some(value) = op.get(key) {
            edit.insert(key.into(), value.clone());
        }
    }
    let mut budget = MAX_OUTPUT;
    let mut series = vec![];
    for entry in list(op, "seriesData") {
        let index = get(entry, "index")
            .as_u64()
            .ok_or("Invalid series index.")?;
        let count = list(chart, "series").len();
        if index >= count as u64 {
            return Err(format!(
                "Chart {} has no series #{index} (it has {count}).",
                text(op, "chartPath")
            ));
        }
        let source = lookup(
            sheets,
            entry
                .get("sheetId")
                .and_then(Value::as_str)
                .unwrap_or_else(|| text(visual, "sheetId")),
        )?;
        let mut result = json!({"index":index});
        if let Some(name) = entry.get("name") {
            object(&mut result)?.insert("name".into(), name.clone());
        }
        for (range, key) in [("valuesRange", "values"), ("categoriesRange", "categories")] {
            let Some(raw) = entry.get(range).and_then(Value::as_str) else {
                continue;
            };
            let area = bounds(raw)?;
            if area.count() > MAX_RANGE {
                return Err(TOO_LARGE.into());
            }
            let mut data = vec![];
            for (r, c) in area.points() {
                let value = grid_value(source, r, c);
                let rendered = Cell::from_json(value).string_or_empty();
                let item = if key == "values" {
                    let number =
                        js_number(value).unwrap_or_else(|| jscompat::to_number(trim(&rendered)));
                    if number.is_finite() {
                        json!(number)
                    } else {
                        json!(0)
                    }
                } else {
                    Value::String(rendered)
                };
                budget = budget.checked_sub(cost(&item)).ok_or(TOO_LARGE)?;
                data.push(item);
            }
            object(&mut result)?.insert(key.into(), Value::Array(data));
        }
        series.push(result);
    }
    if !series.is_empty() {
        edit.insert("series".into(), Value::Array(series));
    }
    Ok(Value::Object(edit))
}

impl Book<'_> {
    pub(super) fn format(&mut self, change: &Value) -> Result<()> {
        let id = text(change, "sheetId");
        lookup(&self.sheets, id)?;
        let area = bounds(text(change, "range"))?;
        if area.count() > MAX_RANGE {
            return Err("format_range covers more than 200,000 cells.".into());
        }
        let patch = patch(get(change, "format"), self.options)?;
        let size = patch.values().map(cost).sum::<usize>() + 96;
        self.reserve(size.saturating_mul(area.count() as usize))?;
        let sheet = sheet_mut(&mut self.sheets, id)?;
        let styles = record(sheet, "styles")?;
        for (r, c) in area.points() {
            let addr = address(r, c);
            let mut merged = styles
                .get(&addr)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (key, value) in &patch {
                if value.is_null() {
                    merged.remove(key);
                } else {
                    merged.insert(key.clone(), value.clone());
                }
            }
            if merged.is_empty() {
                styles.remove(&addr);
            } else {
                styles.insert(addr, Value::Object(merged));
            }
        }
        if styles.is_empty() {
            object(sheet)?.remove("styles");
        }
        Ok(())
    }

    fn add_chart(&mut self, op: &Value) -> Result<()> {
        let id = text(op, "sheetId");
        let sheet = lookup(&self.sheets, id)?;
        let area = bounds(text(op, "dataRange"))?;
        if area.count() > MAX_EDITS {
            return Err("add_chart dataRange covers more than 2000 cells.".into());
        }
        let mut input = op.clone();
        let map = object(&mut input)?;
        map.insert(
            "id".into(),
            format!("demo-chart-{id}-{}", list(sheet, "visuals").len() + 1).into(),
        );
        map.insert("sheetName".into(), get(sheet, "name").clone());
        let grid = (area.row..=area.end_row)
            .map(|r| {
                Value::Array(
                    (area.col..=area.end_col)
                        .map(|c| grid_value(sheet, r, c).clone())
                        .collect(),
                )
            })
            .collect();
        map.insert("values".into(), Value::Array(grid));
        let visual = domain::call("domain.buildChartVisual", &[input])?;
        self.reserve(cost(&visual))?;
        object(sheet_mut(&mut self.sheets, id)?)?
            .entry("visuals")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("Invalid visuals.")?
            .push(visual);
        Ok(())
    }

    fn edit_chart(&mut self, op: &Value) -> Result<()> {
        let id = text(op, "chartPath");
        let (sheet, visual) = self
            .sheets
            .iter()
            .find_map(|sheet| {
                list(sheet, "visuals")
                    .iter()
                    .find(|v| text(v, "id") == id)
                    .map(|v| (sheet, v))
            })
            .ok_or_else(|| {
                format!("Unknown chart: {id} (demo charts are addressed by their visual id).")
            })?;
        let chart = get(visual, "chart");
        let types = list(chart, "chartTypes");
        if op.get("axisTitles").is_some()
            && types.iter().any(|v| {
                let kind = string(v).to_ascii_lowercase();
                kind.contains("pie") || kind.contains("doughnut")
            })
        {
            return Err("Pie/doughnut charts have no axes — axisTitles does not apply.".into());
        }
        let target = get(get(self.options, "chartTypes"), text(op, "chartType"));
        if op.get("grouping").is_some() {
            let plots = if op.get("chartType").is_some() {
                list(target, "chartTypes")
            } else {
                types
            };
            if !plots
                .iter()
                .any(|v| matches!(string(v), "barChart" | "lineChart" | "areaChart"))
            {
                return Err("Only bar, line, and area charts support grouping.".into());
            }
        }
        let edit = series_edit(&self.sheets, visual, op)?;
        let next = domain::call("domain.applyChartStateEdit", &[chart.clone(), edit])?;
        let sheet_id = text(sheet, "id").to_owned();
        self.reserve(cost(&next))?;
        let sheet = sheet_mut(&mut self.sheets, &sheet_id)?;
        let visuals = sheet
            .get_mut("visuals")
            .and_then(Value::as_array_mut)
            .ok_or("Invalid chart.")?;
        for visual in visuals.iter_mut().filter(|v| text(v, "id") == id) {
            object(visual)?.insert("chart".into(), next.clone());
        }
        Ok(())
    }

    pub(super) fn layout(&mut self, op: &Value) -> Result<()> {
        let kind = text(op, "op");
        match kind {
            "add_chart" => return self.add_chart(op),
            "edit_chart" => return self.edit_chart(op),
            "delete_visual" => {
                let id = text(op, "visualId");
                for sheet in &mut self.sheets {
                    if let Some(visuals) = sheet.get_mut("visuals").and_then(Value::as_array_mut) {
                        let before = visuals.len();
                        visuals.retain(|v| text(v, "id") != id);
                        if before != visuals.len() {
                            return Ok(());
                        }
                    }
                }
                return Err(format!(
                    "Unknown visual: {id} (demo charts are addressed by their visual id)."
                ));
            }
            "merge_cells" | "unmerge_cells" | "set_row_height" | "set_col_width" => {}
            _ => return Err(unsupported(kind)),
        }
        let sheet = sheet_mut(&mut self.sheets, text(op, "sheetId"))?;
        if matches!(kind, "merge_cells" | "unmerge_cells") {
            let raw = text(op, "range");
            let area = bounds(raw)?;
            let merge = kind == "merge_cells";
            let mut merges = list(sheet, "merges").to_vec();
            if merge {
                if area.count() < 2 {
                    return Err("merge_cells needs a range of at least two cells.".into());
                }
                if merges.iter().any(|v| v == raw) {
                    return Ok(());
                }
            }
            let mut next = vec![];
            for entry in merges.drain(..) {
                let existing = string(&entry);
                if !bounds(existing)?.overlaps(area) {
                    next.push(entry);
                } else if merge {
                    return Err(format!(
                        "{raw} overlaps the existing merged range {existing}."
                    ));
                }
            }
            if merge {
                next.push(raw.into());
            }
            if next.is_empty() {
                object(sheet)?.remove("merges");
            } else {
                object(sheet)?.insert("merges".into(), Value::Array(next));
            }
        } else {
            let count = get(op, "count")
                .as_u64()
                .filter(|n| *n <= 500)
                .ok_or("Invalid span.")? as u32;
            let key = if kind == "set_row_height" {
                "heightPoints"
            } else {
                "widthPx"
            };
            let bytes = cost(get(op, key))
                .saturating_add(64)
                .saturating_mul(count as usize);
            self.budget = self.budget.checked_sub(bytes).ok_or(TOO_LARGE)?;
            if kind == "set_row_height" {
                let first = get(op, "row")
                    .as_u64()
                    .filter(|n| *n <= 1_048_576)
                    .ok_or("Invalid row.")? as u32;
                let heights = record(sheet, "rowHeights")?;
                for offset in 0..count {
                    heights.insert(
                        (first + offset).to_string(),
                        get(op, "heightPoints").clone(),
                    );
                }
            } else {
                let first = column(text(op, "column"))?;
                let widths = record(sheet, "colWidths")?;
                for offset in 0..count {
                    widths.insert(label(first + offset), get(op, "widthPx").clone());
                }
            }
        }
        Ok(())
    }
}
