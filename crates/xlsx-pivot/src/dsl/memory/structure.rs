use super::*;

struct Shift {
    rows: bool,
    start: u32,
    delta: i64,
}

impl Shift {
    fn new(op: &Value) -> Result<Self> {
        let spec = domain::call("domain.shiftSpecForOp", std::slice::from_ref(op))?;
        let start = get(&spec, "start")
            .as_u64()
            .and_then(|i| u32::try_from(i).ok())
            .ok_or("Invalid shift index.")?;
        let delta = get(&spec, "delta").as_i64().ok_or("Invalid shift size.")?;
        Ok(Self {
            start,
            delta,
            rows: text(&spec, "axis") == "row",
        })
    }

    fn index(&self, i: u32) -> Option<u32> {
        if i < self.start {
            return Some(i);
        }
        let next = u32::try_from(i64::from(i) + self.delta).ok()?;
        (next >= self.start).then_some(next)
    }

    fn rekey(&self, key: &str, addr: &str) -> Result<Option<String>> {
        match key {
            "colWidths" => Ok(self.index(column(addr)?).map(label)),
            "rowHeights" => {
                let i = addr
                    .parse::<u32>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Invalid row height.")?;
                Ok(self.index(i).map(|n| (u64::from(n) + 1).to_string()))
            }
            _ => {
                let (r, c) = point(trim(addr))?;
                Ok(if self.rows {
                    self.index(r).map(|n| address(n, c))
                } else {
                    self.index(c).map(|n| address(r, n))
                })
            }
        }
    }

    // A merge can lose either endpoint on deletion. Clamp the remaining
    // rectangle to the deletion edge, dropping singletons and empty spans.
    fn merge(&self, range: &str) -> Result<Option<String>> {
        let mut area = bounds(range)?;
        let (a, b) = if self.rows {
            (&mut area.row, &mut area.end_row)
        } else {
            (&mut area.col, &mut area.end_col)
        };
        *a = self.index(*a).unwrap_or(self.start);
        let Some(last) = self.index(*b).or_else(|| self.start.checked_sub(1)) else {
            return Ok(None);
        };
        *b = last;
        if *b < *a || area.count() == 1 {
            return Ok(None);
        }
        Ok(Some(format!(
            "{}:{}",
            address(area.row, area.col),
            address(area.end_row, area.end_col)
        )))
    }

    fn apply(&self, sheet: &mut Value) -> Result<()> {
        let map = object(sheet)?;
        for key in [
            "cells",
            "styles",
            if self.rows { "rowHeights" } else { "colWidths" },
        ] {
            if let Some(record) = map.get_mut(key).and_then(Value::as_object_mut) {
                for (addr, value) in std::mem::take(record) {
                    if let Some(next) = self.rekey(key, &addr)? {
                        record.insert(next, value);
                    }
                }
            }
        }
        if let Some(merges) = map.get_mut("merges").and_then(Value::as_array_mut) {
            for item in std::mem::take(merges) {
                if let Some(next) = self.merge(string(&item))? {
                    merges.push(next.into());
                }
            }
        }
        Ok(())
    }
}

impl Book<'_> {
    pub(super) fn check_name(&self, name: &str) -> Result<()> {
        if self.sheets.iter().any(|sheet| text(sheet, "name") == name) {
            return Err(format!("A sheet named \"{name}\" already exists."));
        }
        Ok(())
    }

    fn add_sheet(&mut self, op: &Value) -> Result<()> {
        let name = text(op, "name");
        self.check_name(name)?;
        let ids: HashSet<_> = self.sheets.iter().map(|s| text(s, "id")).collect();
        let mut serial = self.sheets.len() + 1;
        while ids.contains(format!("sheet-{serial}").as_str()) {
            serial += 1;
        }
        let mut sheet = json!({"id":format!("sheet-{serial}"),"name":name,"cells":{}});
        for (key, field) in [("rows", "gridRows"), ("columns", "gridColumns")] {
            if let Some(size) = op.get(key) {
                object(&mut sheet)?.insert(field.into(), size.clone());
            }
        }
        self.sheets.push(sheet);
        Ok(())
    }

    fn delete_sheet(&mut self, id: &str, preview: bool) -> Result<Vec<String>> {
        let name = text(lookup(&self.sheets, id)?, "name").to_owned();
        if self.sheets.len() == 1 {
            return Err("The workbook needs at least one sheet.".into());
        }
        let index = self
            .sheets
            .iter()
            .position(|s| text(s, "id") == id)
            .ok_or("Unknown sheet.")?;
        self.sheets.remove(index);
        let mut refs = vec![];
        if !preview {
            return Ok(refs);
        }
        if name.len() > 1024 {
            return Err("Invalid sheet name.".into());
        }
        let escaped = jscompat::regex_escape(&name);
        let pattern = jscompat::TryJsRegex::new(&format!(r"(?:'{escaped}'|\b{escaped})!"), "")
            .map_err(|e| e.to_string())?;
        for sheet in &self.sheets {
            let name = text(sheet, "name");
            for (addr, cell) in get(sheet, "cells").as_object().ok_or("Invalid cells.")? {
                let formula = text(cell, "formula");
                if !formula.is_empty() && pattern.try_test(formula).map_err(|e| e.to_string())? {
                    self.budget = self
                        .budget
                        .checked_sub(name.len() + addr.len() + 32)
                        .ok_or(TOO_LARGE)?;
                    refs.push(format!("{name}!{addr}"));
                }
            }
        }
        Ok(refs)
    }

    fn shift(&mut self, id: &str, op: &Value, preview: bool) -> Result<Vec<String>> {
        let sheet = sheet_mut(&mut self.sheets, id)?;
        Shift::new(op)?.apply(sheet)?;
        let target = get(sheet, "name").clone();
        if string(&target).len() > 1024 {
            return Err("Invalid sheet name.".into());
        }
        let mut refs = vec![];
        for sheet in &mut self.sheets {
            let name = text(sheet, "name").to_owned();
            let local = text(sheet, "id") == id;
            for (addr, cell) in record(sheet, "cells")?.iter_mut() {
                if text(cell, "formula").is_empty() {
                    continue;
                }
                let result = domain::call(
                    "domain.shiftFormulaRefs",
                    &[
                        get(cell, "formula").clone(),
                        op.clone(),
                        json!(local),
                        target.clone(),
                    ],
                )?;
                if get(&result, "changed") == true {
                    if preview && get(&result, "hasRefError") == true {
                        self.budget = self
                            .budget
                            .checked_sub(name.len() + addr.len() + 32)
                            .ok_or(TOO_LARGE)?;
                        refs.push(format!("{name}!{addr}"));
                    }
                    object(cell)?.insert("formula".into(), get(&result, "formula").clone());
                }
            }
        }
        Ok(refs)
    }

    pub(super) fn structural(&mut self, op: &Value, preview: bool) -> Result<()> {
        let id = text(op, "sheetId");
        let refs = match text(op, "op") {
            "add_sheet" => return self.add_sheet(op),
            "delete_sheet" => self.delete_sheet(id, preview)?,
            "insert_rows" | "delete_rows" | "insert_cols" | "delete_cols" => {
                self.shift(id, op, preview)?
            }
            _ => return self.layout(op),
        };
        if !refs.is_empty() {
            self.warnings.push(format!(
                "Formulas reference deleted targets and will break (#REF!): {}",
                refs.join(", ")
            ));
        }
        Ok(())
    }
}
