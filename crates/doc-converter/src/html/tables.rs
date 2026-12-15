use super::*;

pub(super) fn none() -> V {
    json!({"style":"none","size":0,"color":"FFFFFF"})
}
pub(super) fn frame(b: &V) -> V {
    json!({"top":b,"bottom":b,"left":b,"right":b})
}
pub(super) fn dxa(size: f64) -> V {
    json!({"size":size,"type":"dxa"})
}
pub(super) fn table_node(rows: Vec<V>, width: f64, cols: Vec<f64>, fixed: bool) -> V {
    let mut borders = frame(&none());
    borders["insideHorizontal"] = none();
    borders["insideVertical"] = none();
    let mut opts = json!({
        "borders": borders,
        "width": dxa(width),
        "columnWidths": (!cols.is_empty()).then_some(cols),
        "layout": fixed.then_some("fixed"),
    });
    opts["rows"] = V::Array(rows);
    component("Table", opts)
}
pub(super) fn row(cells: Vec<V>, cant_split: bool, height: V) -> V {
    let mut opts = json!({"cantSplit":yes(cant_split),"height":height});
    opts["children"] = V::Array(cells);
    component("TableRow", opts)
}
pub(super) fn cell(mut opts: V, kids: Vec<V>) -> V {
    opts["children"] = V::Array(kids);
    component("TableCell", opts)
}
pub(super) fn carry(n: &mut V, marks: &[V]) -> bool {
    if marks.is_empty() {
        return false;
    }
    if n.b("runs") || matches!(n.s("type"), "para" | "heading") {
        let mut seen = HashSet::new();
        let merged = n
            .a("bookmarks")
            .iter()
            .chain(marks)
            .filter_map(V::as_str)
            .filter(|s| seen.insert(*s))
            .map(|s| json!(s))
            .collect();
        n.set("bookmarks", V::Array(merged));
        return true;
    }
    for key in ["items", "rows", "cells", "children"] {
        if let Some(kids) = n.get_mut(key).and_then(V::as_array_mut)
            && kids.iter_mut().any(|kid| carry(kid, marks))
        {
            return true;
        }
    }
    false
}
fn has_text(n: &V, depth: usize) -> bool {
    depth <= 3
        && (n
            .a("runs")
            .iter()
            .any(|r| r.s("text").trim().encode_utf16().count() >= 2)
            || n.a("children").iter().any(|c| has_text(c, depth + 1)))
}
fn span(n: &V) -> usize {
    n.n("colspan").clamp(1., 512.) as usize
}
fn start(n: &V, default: usize) -> usize {
    n["gridStart"]
        .as_u64()
        .map_or(default, |v| v.min(512) as usize)
}

impl Generator<'_> {
    pub(super) fn contents(&mut self, entry: &V, depth: usize, width: f64, keep: bool) -> Vec<V> {
        let prev = self.layout;
        self.layout = Layout {
            width: if width == 0. {
                prev.width
            } else {
                width.max(300.)
            },
            suppress: !keep,
            force: keep,
        };
        let mut result = if entry.b("children") {
            if entry.a("bookmarks").is_empty() {
                self.render(entry.a("children"), depth + 1)
            } else {
                let mut copy = entry.clone();
                carry(&mut copy, entry.a("bookmarks"));
                self.render(copy.a("children"), depth + 1)
            }
        } else {
            let mut opts = self.options(&entry["style"]);
            opts["spacing"]["before"] = json!(0);
            opts["spacing"]["after"] = json!(0);
            if opts["alignment"].is_null() && matches!(entry.s("align"), "center" | "right") {
                opts["alignment"] = entry["align"].clone();
            }
            if entry.b("rtl") {
                opts["bidirectional"] = json!(true);
            }
            opts["keepNext"] = json!(yes(keep));
            opts["children"] = V::Array(self.runs(entry, false));
            vec![para(opts)]
        };
        self.layout = prev;
        if result.is_empty() {
            result.push(para(json!({"keepNext":yes(keep)})));
        }
        result
    }

    fn columns(&self, n: &V, rows: &[V]) -> (f64, Vec<f64>) {
        let columns = n.a("colWidths");
        let total = columns.iter().filter_map(V::as_f64).sum::<f64>().max(1.);
        let width = if self.page.b("naturalTableWidth") && !n.b("pageColumns") {
            self.tw(total).min(self.layout.width)
        } else {
            self.layout.width
        };
        let mut widths: Vec<_> = columns
            .iter()
            .map(|c| round(c.as_f64().unwrap_or(0.) / total * width))
            .collect();
        if widths.len() < 2 || n.b("pageColumns") {
            return (width, widths);
        }
        let mut floors = vec![0_f64; widths.len()];
        for row in rows {
            for (i, c) in row.a("cells").iter().enumerate() {
                if span(c) > 1 {
                    continue;
                }
                let Some(floor) = floors.get_mut(start(c, i)) else {
                    continue;
                };
                if c.b("oneLineWidthPx") {
                    let pad = &c["padPx"];
                    *floor = floor.max(
                        self.tw(round(c.n("oneLineWidthPx") * 1.1))
                            + self.tw(pad.num("left", 6.) + pad.num("right", 6.))
                            + 120.,
                    );
                }
                if has_text(c, 0) {
                    *floor = floor.max(800.);
                }
            }
        }
        for (i, &floor) in floors.iter().enumerate() {
            let mut need = floor - widths[i];
            if need <= 0. {
                continue;
            }
            let mut donors: Vec<_> = widths
                .iter()
                .enumerate()
                .map(|(j, w)| (j, w - floors[j].max(600.)))
                .filter(|(j, slack)| *j != i && *slack > 0.)
                .collect();
            donors.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (j, slack) in donors {
                let take = need.min(slack);
                widths[j] -= take;
                need -= take;
                if need <= 0. {
                    break;
                }
            }
            widths[i] = floor - need;
        }
        (width, widths)
    }
    pub(super) fn table(&mut self, n: &V, depth: usize) -> Vec<V> {
        let rows = n.a("rows");
        if n.b("splitPerRow") && rows.len() > 1 {
            return rows
                .iter()
                .enumerate()
                .flat_map(|(i, r)| self.table_rows(n, std::slice::from_ref(r), depth, i == 0))
                .collect();
        }
        self.table_rows(n, rows, depth, true)
    }
    fn table_rows(&mut self, n: &V, rows: &[V], depth: usize, first: bool) -> Vec<V> {
        let (width, cols) = self.columns(n, rows);
        let page = n.b("pageColumns");
        let layout = n.b("layout");
        let keep = !layout
            && !n.b("checklist")
            && rows.len() > 1
            && n.n("heightPx") > 0.
            && n.n("heightPx") <= 850.;
        let mut rendered = Vec::new();
        for (ri, r) in rows.iter().enumerate() {
            let mut cells = Vec::new();
            let mut cumulative = 0;
            let last_row = ri + 1 == rows.len();
            for (ci, original) in r.a("cells").iter().enumerate() {
                let mut c = original.clone();
                if first && ri == 0 && ci == 0 {
                    carry(&mut c, n.a("bookmarks"));
                }
                let pad = &c["padPx"];
                if page {
                    let left = self.tw(pad.n("left"));
                    let right = self.tw(pad.n("right")).max(self.tw(c.n("gapAfterPx")));
                    let w = cols.get(ci).copied().unwrap_or(0.);
                    let mut borders = frame(&none());
                    for (k, side) in [("borderLeft", "left"), ("borderRight", "right")] {
                        if c.b(k) {
                            borders[side] = self.border(&c[k], true);
                        }
                    }
                    let opts = json!({
                        "width": dxa(w),
                        "shading": shade(&c["shading"]),
                        "borders": borders,
                        "margins": {"top": self.tw(pad.n("top")), "bottom": 60, "left": left, "right": right},
                    });
                    if let Some(kids) = c.get_mut("children").and_then(V::as_array_mut)
                        && let Some(child) = kids.iter_mut().find(|x| x["type"] != "spacer")
                        && (child["type"] == "heading" || child["style"].b("keepNext"))
                    {
                        if !child["style"].is_object() {
                            child.set("style", json!({}));
                        }
                        if let Some(style) = child.get_mut("style") {
                            style.set("keepNext", json!(false));
                        }
                    }
                    let mut kids =
                        self.contents(&c, depth, (w - left - right).max(240.), self.layout.force);
                    trim_end(&mut kids);
                    cells.push(cell(opts, kids));
                    continue;
                }
                let start = start(&c, cumulative);
                let span = span(&c);
                cumulative += span;
                let w = cols.iter().skip(start).take(span).sum::<f64>();
                let last_col = ci + 1 == r.a("cells").len();
                let mut borders = json!({});
                let mut margins = json!({});
                for (side, edge, default) in [
                    ("top", ri == 0, 4.),
                    ("bottom", last_row, 4.),
                    ("left", ci == 0, 6.),
                    ("right", last_col, 6.),
                ] {
                    let border = if edge && n["outerBorder"].b(side) {
                        &n["outerBorder"][side]
                    } else {
                        &c["borders"][side]
                    };
                    borders[side] = self.border(border, true);
                    margins[side] = json!(self.tw(
                            pad.num(side, default) + if edge { n["padPx"].n(side) } else { 0. }
                        ));
                }
                if layout {
                    let shaded = c.b("shading");
                    margins = json!({
                        "top": if shaded{40}else{0},
                        "bottom": if last_row{0.}else{self.tw(n.n("rowGapPx"))},
                        "left": if shaded{60}else{0},
                        "right": if shaded{60}else{200},
                    });
                }
                if c.b("bold")
                    && let Some(runs) = c.get_mut("runs").and_then(V::as_array_mut)
                {
                    for r in runs {
                        r.set("bold", json!(true));
                    }
                }
                let opts = json!({
                    "width": (w!=0.).then(||dxa(w)),
                    "columnSpan": (span>1).then_some(span),
                    "verticalMerge": c.val("verticalMerge").filter(|s|**s=="restart"||**s=="continue"),
                    "shading": shade(c.val("shading").unwrap_or(&n["shading"])),
                    "borders": borders,
                    "verticalAlign": c.val("vAlign").filter(|s|**s=="center"||**s=="bottom"),
                    "margins": margins,
                });
                cells.push(cell(opts, self.contents(&c, depth, w, keep && !last_row)));
            }
            if page {
                rendered.push(row(cells, false, V::Null));
                continue;
            }
            let h = self.tw(r.n("heightPx"));
            let tall = h != 0. && h > self.height() - 900.;
            let height = if h != 0. && !tall {
                json!({"value":h,"rule":"atLeast"})
            } else {
                V::Null
            };
            let mut output = row(cells, if layout { n.b("noSplit") } else { !tall }, height);
            if !n.b("noHeader") && r.b("header") {
                output["options"]["tableHeader"] = json!(true);
            }
            rendered.push(output);
        }
        let mut table = table_node(rendered, width, cols, true);
        if page {
            return vec![table, self.gap(8., &V::Null)];
        }
        if n.b("rtl") {
            table["options"]["visuallyRightToLeft"] = json!(true);
        }
        let mut out = self.surround(table, n.n("spacingBeforePx"), 0., &n["ambientShading"]);
        out.push(self.gap(n.num("spacingAfterPx", 8.), &n["ambientShading"]));
        out
    }
}
