//! Find repeated row tops across columns and preserve wraps within each row.
use super::*;
use std::collections::HashSet;

fn ink(l: &Line) -> bool {
    l.spans.iter().any(|s| !trim(&s.text).is_empty())
}

fn boundaries(row: &[TableCell]) -> Vec<f64> {
    if row.iter().any(|c| c.grid_span > 1 || c.v_merge.is_some()) {
        return vec![];
    }
    let mut points = Vec::new();
    let mut bearing = 0usize;
    let mut max_lines = 0;
    for (i, c) in row.iter().enumerate() {
        let n = points.len();
        points.extend(
            c.blocks
                .iter()
                .flat_map(|t| &t.lines)
                .filter(|l| ink(l))
                .map(|l| (l.bounds.y1, i)),
        );
        if points.len() > n {
            bearing += 1;
            max_lines = max_lines.max(points.len() - n)
        }
    }
    if bearing < 2 || max_lines < 4 {
        return vec![];
    }
    points.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut tops: Vec<f64> = vec![];
    let mut rest = points.as_slice();
    while let Some(&(top, _)) = rest.first() {
        let n = rest.partition_point(|(y, _)| top - *y <= 2.).max(1);
        let (cluster, tail) = rest.split_at(n);
        rest = tail;
        if cluster.iter().map(|(_, i)| i).collect::<HashSet<_>>().len()
            >= bearing.div_ceil(2).max(2)
            && tops.last().is_none_or(|last| last - top >= 6.)
        {
            tops.push(top)
        }
    }
    if tops.len() < 3 {
        return vec![];
    }
    let Some(bounds) = row.iter().map(|c| c.bounds).reduce(Rect::union) else {
        return vec![];
    };
    if let Some(first) = tops.first_mut() {
        if points.first().is_some_and(|(y, _)| *y > *first + 2.) {
            tops.insert(0, bounds.y1)
        } else {
            *first = bounds.y1
        }
    }
    tops.push(bounds.y0);
    tops
}

pub fn split(mut table: TableBlock) -> Result<TableBlock, String> {
    let mut out = vec![];
    let mut total = 0usize;
    for row in std::mem::take(&mut table.rows) {
        let tops = boundaries(&row);
        let count = tops.len().saturating_sub(1);
        total = total.saturating_add(count.max(1).saturating_mul(row.len()));
        if total > 200_000 {
            return Err("PDF worksheet exceeds cell limit".into());
        }
        if count == 0 {
            out.push(row);
            continue;
        }
        let start = out.len();
        for (i, pair) in tops.windows(2).enumerate() {
            let &[y1, y0] = pair else { continue };
            let mut cells = Vec::new();
            for c in &row {
                let mut edges = c.soft_edges.clone().unwrap_or_default();
                edges.top |= i != 0;
                edges.bottom |= i + 1 != count;
                cells.push(TableCell {
                    bounds: Rect { y0, y1, ..c.bounds },
                    grid_span: c.grid_span,
                    fill: c.fill.clone(),
                    v_align: c.v_align.clone(),
                    soft_edges: Some(edges),
                    ..Default::default()
                });
            }
            out.push(cells);
        }
        let cuts = tops.get(1..count).ok_or("Invalid row band")?;
        for (col, cell) in row.into_iter().enumerate() {
            for t in cell.blocks {
                let mut lines = t.lines.into_iter().filter(ink).peekable();
                let mut list = t.list;
                let mut toc = t.toc_entry;
                let mut seen = HashSet::new();
                while let Some(line) = lines.next() {
                    let index = cuts.partition_point(|y| line.bounds.y1 <= y + 2.);
                    let dest = out
                        .get_mut(start + index)
                        .and_then(|row| row.get_mut(col))
                        .ok_or("Invalid split cell")?;
                    if seen.insert(index) {
                        dest.blocks.push(TextBlock {
                            align: t.align,
                            direction: t.direction,
                            bounds: line.bounds,
                            list: list.take(),
                            ..Default::default()
                        });
                    }
                    let b = dest.blocks.last_mut().ok_or("Missing split block")?;
                    b.bounds = b.bounds.union(line.bounds);
                    b.lines.push(line);
                    if lines.peek().is_none() {
                        b.toc_entry = toc.take()
                    }
                }
            }
        }
    }
    table.rows = out;
    Ok(table)
}
