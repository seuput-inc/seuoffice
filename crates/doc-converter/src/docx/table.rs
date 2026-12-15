use super::*;

fn span(c: &V) -> usize {
    (n(&c["colSpan"]) as usize).max(1)
}

fn columns(t: &V, count: usize, width: f64, fit: bool) -> Vec<f64> {
    let pct = n(&t["widthPct"]);
    let table = if pct == 0. { width } else { width * pct / 100. };
    let absolute = seq(&t["colWidthsTwips"]);
    let relative = seq(&t["colWidthsPct"]);
    let mut widths = if absolute.len() == count && pct == 0. {
        absolute.iter().map(n).collect()
    } else if relative.len() == count {
        relative.iter().map(|w| table * n(w) / 100.).collect()
    } else {
        vec![table / count as f64; count]
    };
    let total = widths.iter().sum::<f64>();
    if fit && total > width {
        for w in &mut widths {
            *w = *w * width / total
        }
    }
    widths
}

impl Context {
    fn border(&mut self, b: &V, at: &str, grid: bool) -> V {
        if b.is_null() {
            return if grid {
                json!({"style": "solid", "widthPt": 0.5, "color": "#000000"})
            } else {
                json!({"style": "none", "widthPt": 0, "color": "#000000"})
            };
        }
        let style = match s(&b["style"]) {
            "single" | "thick" => "solid",
            "double" => "double",
            "dotted" => "dotted",
            "dashed" | "dashSmallGap" => "dashed",
            "nil" | "none" => return json!({"style": "none", "widthPt": 0, "color": "#000000"}),
            _ => {
                self.note("table_layout", at);
                "solid"
            }
        };
        json!({
            "style": style,
            "widthPt": b["szEighths"].as_f64().unwrap_or(4.)/8.,
            "color": format::color(&b["color"]),
        })
    }

    pub(super) fn table(
        &mut self,
        d: &V,
        t: &V,
        at: &str,
        width: f64,
        depth: usize,
    ) -> Result<V, String> {
        if depth > 8 {
            return Err(LIMIT.into());
        }
        if depth == 8 {
            self.note("nested_table", at)
        }
        if any(t, &["floatPos", "floatSide", "bidiVisual"]) || n(&t["cellSpacingTwips"]) > 0. {
            self.note("table_layout", at)
        }
        if any(t, &["tblPrChange", "tblGridChange"]) || seq(&t["rowRevisions"]).iter().any(yes) {
            self.note("revision", at)
        }
        let rows = seq(&t["rows"]);
        let mut count = 1;
        let mut grid = Vec::new();
        for row in rows {
            let mut col = 0usize;
            let mut entries = BTreeMap::new();
            for c in seq(row) {
                self.charge(768)?;
                entries.insert(col, c);
                col = col.checked_add(span(c)).ok_or(LIMIT)?;
            }
            count = count.max(col);
            grid.push(entries);
        }
        if count > 16384 || rows.len() > 65535 || count.saturating_mul(rows.len()) > 1_000_000 {
            return Err(LIMIT.into());
        }
        self.charge(count * 24)?;
        let cols = columns(t, count, width, depth > 0);
        let mut cells = Vec::new();
        let mut heights = Vec::new();
        for (r, row) in grid.iter().enumerate() {
            let height = n(&t["rowHeightsTwips"][r]);
            heights.push((height != 0.).then(|| hwp(height)));
            for (&col, &cell) in row {
                if cell["vMerge"] == "continue" {
                    continue;
                }
                let at = format!("{at}/r{r}c{col}");
                let cs = span(cell);
                let rs = if cell["vMerge"] == "restart" {
                    1 + grid
                        .iter()
                        .skip(r + 1)
                        .take_while(|next| {
                            next.get(&col).is_some_and(|c| c["vMerge"] == "continue")
                        })
                        .count()
                } else {
                    1
                };
                if yes(&cell["cellRevision"]) {
                    self.note("revision", &at)
                }
                if yes(&cell["textDirection"]) && cell["textDirection"] != "lrTb" {
                    self.note("text_direction", &at)
                }
                if !seq(&cell["anchoredBoxes"]).is_empty() {
                    self.note("textbox", &at)
                }
                let margin = |side: &str, default: f64| {
                    or(&cell["cellMarTwips"][side], &t["cellMarTwips"][side])
                        .as_f64()
                        .unwrap_or(default)
                };
                let left = margin("left", 108.);
                let right = margin("right", 108.);
                let inner = (cols[col..col + cs].iter().sum::<f64>() - left - right).max(1.);
                let gap = cell["gridGap"] == true;
                let mut borders = json!({});
                for (side, edge, inside) in [
                    ("top", r == 0, "insideH"),
                    ("bottom", r + rs >= grid.len(), "insideH"),
                    ("left", col == 0, "insideV"),
                    ("right", col + cs >= count, "insideV"),
                ] {
                    let declared = or(
                        &cell["borders"][side],
                        &t["borders"][if edge { side } else { inside }],
                    );
                    borders[side] = if gap {
                        self.border(&V::Null, &at, false)
                    } else {
                        self.border(
                            declared,
                            &at,
                            t["borders"].is_null() && yes(&t["tblStyleId"]),
                        )
                    };
                }
                let fill = if gap {
                    None
                } else {
                    format::fill(&cell["fill"]).or_else(|| format::fill(&t["fill"]))
                };
                let mut item = json!({
                    "row": r,
                    "col": col,
                    "rowSpan": rs,
                    "colSpan": cs,
                    "fill": fill,
                    "borders": borders,
                    "vAlign": cell["vAlign"].as_str().unwrap_or("top"),
                    "padding": {"top": hwp(margin("top",0.)),"bottom": hwp(margin("bottom",0.)),"left": hwp(left),"right": hwp(right)},
                });
                item["body"] = if gap {
                    json!([])
                } else {
                    self.cell_body(d, cell, &at, inner, depth + 1)?
                };
                cells.push(item);
            }
        }
        let mut result = json!({
            "kind": "table",
            "colWidths": cols.into_iter().map(hwp).collect::<Vec<_>>(),
            "rowHeights": heights,
            "repeatHeader": t["repeatHeaderRows"][0] == true,
            "align": t["align"].as_str().unwrap_or("left"),
        });
        result["cells"] = V::Array(cells);
        Ok(result)
    }

    fn cell_body(
        &mut self,
        d: &V,
        cell: &V,
        at: &str,
        width: f64,
        depth: usize,
    ) -> Result<V, String> {
        let mut paras = Vec::new();
        if cell["richParas"].is_array() {
            for (i, p) in seq(&cell["richParas"]).iter().enumerate() {
                self.charge(512)?;
                let at = format!("{at}/p{i}");
                let list = self.list(d, &p["list"], &at);
                paras.push(paragraph(
                    self.shape(p, &at, list),
                    self.inlines(d, seq(&p["runs"]), &at, Place::Cell)?,
                ))
            }
        } else {
            for t in seq(&cell["paras"]) {
                self.charge(768)?;
                let runs = if yes(t) {
                    vec![inline::text(s(t), &V::Null)]
                } else {
                    vec![]
                };
                paras.push(paragraph(self.shape(&V::Null, "", V::Null), runs));
            }
        }
        // Group equal anchors in source order. Moving each paragraph once avoids
        // repeatedly shifting a cell with many tables anchored at its beginning.
        let mut anchors = BTreeMap::new();
        for (i, nested) in seq(&cell["nestedTables"]).iter().enumerate() {
            let index = cell["nestedTableAnchors"][i]
                .as_f64()
                .map_or(paras.len(), |a| (a as usize).min(paras.len()));
            anchors
                .entry(index)
                .or_insert_with(Vec::new)
                .push(self.table(d, nested, &format!("{at}/t{i}"), width, depth)?)
        }
        if anchors.is_empty() {
            return Ok(V::Array(paras));
        }
        let mut body = Vec::new();
        let end = paras.len();
        for (i, p) in paras.into_iter().enumerate() {
            if let Some(ts) = anchors.remove(&i) {
                body.extend(ts)
            }
            body.push(p)
        }
        if let Some(ts) = anchors.remove(&end) {
            body.extend(ts)
        }
        Ok(V::Array(body))
    }
}
