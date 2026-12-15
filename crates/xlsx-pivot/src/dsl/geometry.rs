//! Zero-based inclusive rectangles. Counts use u64 even on wasm32, since
//! the full Excel grid has more cells than fit into a wasm pointer.
use super::{MAX_EDITS, MAX_RANGE, Result, Value, json, text, trim};

pub(super) fn column(name: &str) -> Result<u32> {
    let n = crate::domain::formula::column(name)?;
    u32::try_from(n)
        .ok()
        .filter(|n| *n < 1_000_000)
        .ok_or_else(|| format!("Invalid column label: {name}"))
}

pub(super) fn label(col: u32) -> String {
    crate::domain::formula::label(i64::from(col))
}

pub(crate) fn address(row: u32, col: u32) -> String {
    format!("{}{}", label(col), u64::from(row) + 1)
}

pub(crate) fn point(raw: &str) -> Result<(u32, u32)> {
    let invalid = || format!("Invalid cell address: {raw}");
    let s = raw.strip_prefix('$').unwrap_or(raw);
    let end = s.bytes().take_while(u8::is_ascii_uppercase).count();
    let (letters, digits) = s.split_at_checked(end).ok_or_else(invalid)?;
    let digits = digits.strip_prefix('$').unwrap_or(digits);
    if digits.starts_with('0') || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let row = digits
        .parse::<u32>()
        .ok()
        .filter(|x| *x <= 10_000_000)
        .ok_or_else(invalid)?;
    Ok((row - 1, column(letters).map_err(|_| invalid())?))
}

#[derive(Clone, Copy)]
pub(crate) struct Bounds {
    pub row: u32,
    pub col: u32,
    pub end_row: u32,
    pub end_col: u32,
}

pub(crate) fn bounds(range: &str) -> Result<Bounds> {
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    let (a, b) = (trim(a), trim(b));
    if a.is_empty() || b.is_empty() || b.contains(':') {
        return Err(format!("Invalid range: {range}"));
    }
    let (r, c) = point(a)?;
    let (r2, c2) = point(b)?;
    Ok(Bounds {
        row: r.min(r2),
        col: c.min(c2),
        end_row: r.max(r2),
        end_col: c.max(c2),
    })
}

impl Bounds {
    pub fn json(self) -> Value {
        json!({"startRow":self.row,"startColumn":self.col,"endRow":self.end_row,"endColumn":self.end_col})
    }
    pub fn rows(self) -> u32 {
        self.end_row - self.row + 1
    }
    pub fn cols(self) -> u32 {
        self.end_col - self.col + 1
    }
    pub fn count(self) -> u64 {
        u64::from(self.rows()) * u64::from(self.cols())
    }
    pub fn points(self) -> impl Iterator<Item = (u32, u32)> {
        (self.row..=self.end_row).flat_map(move |r| (self.col..=self.end_col).map(move |c| (r, c)))
    }
    pub fn overlaps(self, other: Bounds) -> bool {
        self.row <= other.end_row
            && self.end_row >= other.row
            && self.col <= other.end_col
            && self.end_col >= other.col
    }
    pub fn pasted(self, source: Bounds) -> Bounds {
        if self.count() != 1 {
            return self;
        }
        Bounds {
            end_row: self.row + source.rows() - 1,
            end_col: self.col + source.cols() - 1,
            ..self
        }
    }
}

fn overlaps(op: &Value, source: Bounds, target: Bounds) -> bool {
    op.get("sourceSheetId")
        .is_none_or(|id| Some(id) == op.get("sheetId"))
        && source.overlaps(target)
}

pub(super) fn fill(op: &Value) -> Result<()> {
    let (src, dst) = (text(op, "source"), text(op, "target"));
    let source = bounds(src)?;
    let target = bounds(dst)?;
    if source.count() > MAX_EDITS {
        return Err("fill_range source covers more than 2000 cells.".into());
    }
    if target.count() > MAX_RANGE {
        return Err(
            "fill_range target covers more than 200,000 cells — fill it in several ranges.".into(),
        );
    }
    let (sr, sc, tr, tc) = (source.rows(), source.cols(), target.rows(), target.cols());
    if !tr.is_multiple_of(sr) || !tc.is_multiple_of(sc) {
        return Err(format!(
            "fill_range target {dst} ({tr}×{tc}) is not a whole multiple of source {src} ({sr}×{sc}) — adjust the target so the source tiles it exactly."
        ));
    }
    if overlaps(op, source, target) && (source.row != target.row || source.col != target.col) {
        return Err("fill_range source and target overlap — start the target at the source cell (fill-down/right includes the source as the first tile) or keep them disjoint.".into());
    }
    Ok(())
}

pub(super) fn copy(op: &Value) -> Result<()> {
    let (src, dst) = (text(op, "source"), text(op, "target"));
    let source = bounds(src)?;
    if source.count() > MAX_RANGE {
        return Err(
            "copy_range source covers more than 200,000 cells — copy it in several blocks.".into(),
        );
    }
    let raw = bounds(dst)?;
    let target = raw.pasted(source);
    if source.rows() != target.rows() || source.cols() != target.cols() {
        return Err(format!(
            "copy_range target {dst} does not match the source's size — pass just the destination's top-left cell (e.g. \"H1\"), or a range exactly the size of {src}."
        ));
    }
    if overlaps(op, source, target) {
        return Err("copy_range source and target overlap — choose a destination outside the source block (to shift data by whole rows/columns, use insert_rows/insert_cols instead).".into());
    }
    if op.get("filterColumn").is_some() != op.get("filterValues").is_some() {
        return Err("copy_range filterColumn and filterValues must be provided together.".into());
    }
    if let Some(key) = op.get("filterColumn").and_then(Value::as_str) {
        if !(source.col..=source.end_col).contains(&column(key)?) {
            return Err(format!(
                "copy_range filterColumn {key} lies outside the source range {src} — it must be one of the source's own columns."
            ));
        }
        if raw.count() != 1 {
            return Err("A filtered copy_range does not know its height in advance — pass just the destination top-left cell as target.".into());
        }
    }
    Ok(())
}
