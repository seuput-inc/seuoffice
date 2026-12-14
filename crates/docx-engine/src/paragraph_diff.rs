//! The paragraph diff of Review > Compare: which paragraphs of the current
//! document the compared one has the same, removed, added or changed.
//!
//! The answer is the one the side panel always gave with a full
//! `(n + 1) x (m + 1)` table. Let `S[i][j]` be the length of the longest
//! common subsequence of `left[i..]` and `right[j..]`. From `(0, 0)` the path
//! takes the diagonal where `left[i] == right[j]` ("same"); otherwise it goes
//! down ("removed") when `S[i + 1][j] >= S[i][j + 1]`, else right ("added").
//! Once it reaches the last row or column it ends with the remaining removals,
//! then the remaining additions. A removal directly followed by an addition is
//! then one "changed" entry. Among common subsequences of equal length that
//! rule picks one particular path, which is why neither Myers' nor
//! Hirschberg's diff stands in for it: they choose other paths among the ties.
//!
//! How the same path is found without the table, with `n`, `m` the lengths
//! after the common prefix (the path takes every equal pair of the prefix, so
//! it is cut off first; a common suffix may not be) and `D = n + m - 2 * LCS`:
//! - Deciding inside row `i` reads rows `i` and `i + 1` only, and a row is
//!   computed from the row below it alone. It needs only the columns at or
//!   right of where the path enters the rows in question: a suffix value does
//!   not depend on the columns to its left. So the rows are walked divide and
//!   conquer: compute the middle row from the bottom one, walk the upper half
//!   (which ends where the path enters the middle row), drop the middle row,
//!   walk the lower half. One row per level of the recursion is alive.
//! - Every path with `LCS` diagonal steps keeps `i - j` between `-(m - LCS)`
//!   and `n - LCS`. The path always moves to a neighbour with the larger `S`,
//!   so it is such a path, and of the two neighbours a decision compares the
//!   one it takes is on such a path too. Values restricted to that band of
//!   `D + 1` diagonals are exact on the cells of such paths and never larger
//!   anywhere, so every decision comes out the same. `LCS` is found first by
//!   sweeping bands of doubling width (see [`band`]).
//!
//! A row holds at most `W = min(m, D) + 1` cells. Memory is `O(W log n)` row
//! cells plus a fixed base-case budget (`BASE_CELLS`), time `O(n W log n)`;
//! the full table took `O(n m)` of both. A large document with a few edits is
//! near linear; two unrelated documents cost `O(n m log n)` time.

use std::cell::Cell;

use serde::Serialize;

/// What one entry of the comparison says about its paragraphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffKind {
    /// one paragraph of each side, equal
    Same,
    /// one paragraph of the left side only
    Removed,
    /// one paragraph of the right side only
    Added,
    /// one paragraph of each side: a removal directly followed by an addition
    Changed,
}

/// `count` consecutive entries of one kind. In order, the entries take the
/// paragraphs of both sides from the start: "removed" one left, "added" one
/// right, "same" and "changed" one of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DiffRun {
    pub kind: DiffKind,
    pub count: usize,
}

/// The comparison of two paragraph lists, each paragraph as an id (equal ids
/// are equal paragraphs). Adjacent entries of one kind are one run; no run is
/// empty.
pub fn paragraph_diff(left: &[u32], right: &[u32]) -> Vec<DiffRun> {
    diff_with(left, right, &Meter::default(), BASE_CELLS)
}

/// A walk of this many row cells or fewer materialises its rows instead of
/// splitting further.
const BASE_CELLS: usize = 1 << 16;

/// A cell no path in the band reaches. Below every real value, and still
/// negative after the `+ 1` of a diagonal.
const NONE: i32 = i32::MIN / 2;

/// The row cells alive and the most that were alive at once.
#[derive(Default)]
struct Meter {
    live: Cell<usize>,
    peak: Cell<usize>,
}

impl Meter {
    fn take(&self, cells: usize) {
        let live = self.live.get() + cells;
        self.live.set(live);
        self.peak.set(self.peak.get().max(live));
    }

    fn give(&self, cells: usize) {
        self.live.set(self.live.get() - cells);
    }
}

/// The band cells of one row of `S` from column `start` on.
struct Row<'m> {
    start: usize,
    cells: Vec<i32>,
    meter: &'m Meter,
}

impl<'m> Row<'m> {
    /// Columns `start..=end`, each `value`.
    fn new(meter: &'m Meter, start: usize, end: usize, value: i32) -> Self {
        let len = (end + 1).saturating_sub(start);
        meter.take(len);
        Self {
            start,
            cells: vec![value; len],
            meter,
        }
    }

    fn at(&self, column: usize) -> i32 {
        column
            .checked_sub(self.start)
            .and_then(|at| self.cells.get(at))
            .copied()
            .unwrap_or(NONE)
    }
}

impl Drop for Row<'_> {
    fn drop(&mut self) {
        self.meter.give(self.cells.len());
    }
}

/// The table restricted to the diagonals `-across <= i - j <= down`.
struct Grid<'a, 'm> {
    left: &'a [u32],
    right: &'a [u32],
    down: usize,
    across: usize,
    meter: &'m Meter,
    base: usize,
}

impl<'m> Grid<'_, 'm> {
    /// The first column of row `i` the band and `from` leave.
    fn first(&self, i: usize, from: usize) -> usize {
        from.max(i.saturating_sub(self.down))
    }

    /// The last column of row `i` in the band.
    fn last(&self, i: usize) -> usize {
        (i + self.across).min(self.right.len())
    }

    /// Row `n`: no left paragraph is left, nothing is common.
    fn bottom(&self) -> Row<'m> {
        let n = self.left.len();
        Row::new(self.meter, self.first(n, 0), self.last(n), 0)
    }

    /// Row `i` from row `i + 1`, from column `from` on.
    fn row(&self, i: usize, below: &Row<'m>, from: usize) -> Row<'m> {
        let m = self.right.len();
        let (start, end) = (self.first(i, from), self.last(i));
        let mut row = Row::new(self.meter, start, end, NONE);
        let here = self.left[i];
        for j in (start..=end).rev() {
            let value = if j == m {
                0
            } else if here == self.right[j] {
                match below.at(j + 1) {
                    diagonal if diagonal < 0 => NONE,
                    diagonal => diagonal + 1,
                }
            } else {
                let beside = if j < end {
                    row.cells[j + 1 - start]
                } else {
                    NONE
                };
                below.at(j).max(beside)
            };
            row.cells[j - start] = value;
        }
        row
    }

    /// The path through row `i`, entered at column `j`, with row `i` and the
    /// row below it; where it enters row `i + 1`.
    fn step(
        &self,
        i: usize,
        mut j: usize,
        row: &Row<'m>,
        below: &Row<'m>,
        out: &mut Runs,
    ) -> usize {
        let m = self.right.len();
        loop {
            if j == m {
                out.push(DiffKind::Removed, 1);
                return m;
            }
            if self.left[i] == self.right[j] {
                out.push(DiffKind::Same, 1);
                return j + 1;
            }
            if below.at(j) >= row.at(j + 1) {
                out.push(DiffKind::Removed, 1);
                return j;
            }
            out.push(DiffKind::Added, 1);
            j += 1;
        }
    }

    /// The row cells rows `top..bottom` hold from column `from` on, counted up
    /// to just past the base budget.
    fn cells(&self, top: usize, bottom: usize, from: usize) -> usize {
        let mut cells = 0;
        for i in top..bottom {
            cells += (self.last(i) + 1).saturating_sub(self.first(i, from));
            if cells > self.base {
                break;
            }
        }
        cells
    }

    /// The path through rows `top..bottom`, entered at column `from` of row
    /// `top`, with row `bottom` from `from` on; where it enters row `bottom`.
    fn walk(
        &self,
        top: usize,
        bottom: usize,
        from: usize,
        bottom_row: &Row<'m>,
        out: &mut Runs,
    ) -> usize {
        if top == bottom {
            return from;
        }
        if bottom - top == 1 || self.cells(top, bottom, from) <= self.base {
            // rows[k] is row `bottom - 1 - k`
            let mut rows: Vec<Row<'m>> = Vec::with_capacity(bottom - top);
            for i in (top..bottom).rev() {
                let row = self.row(i, rows.last().unwrap_or(bottom_row), from);
                rows.push(row);
            }
            let mut j = from;
            for i in top..bottom {
                let k = bottom - 1 - i;
                let below = if k == 0 { bottom_row } else { &rows[k - 1] };
                j = self.step(i, j, &rows[k], below, out);
            }
            return j;
        }
        let middle = top + (bottom - top) / 2;
        let middle_row = {
            let mut row = self.row(bottom - 1, bottom_row, from);
            for i in (middle..bottom - 1).rev() {
                row = self.row(i, &row, from);
            }
            row
        };
        let entry = self.walk(top, middle, from, &middle_row, out);
        drop(middle_row);
        self.walk(middle, bottom, entry, bottom_row, out)
    }

    /// `S[0][0]` within the band, one row alive at a time besides the one
    /// being computed.
    fn top_value(&self) -> i32 {
        let mut row = self.bottom();
        for i in (0..self.left.len()).rev() {
            row = self.row(i, &row, 0);
        }
        row.at(0)
    }
}

/// A band that holds every path with `LCS` diagonal steps: `(down, across)`.
/// Both lists are not empty.
///
/// The best of any band is a common subsequence, `l <= LCS`, so the band
/// `(n - l, m - l)` always holds the optimal paths; it is the tightest one
/// once the guessed band already held them, which the guess doubles until.
fn band(left: &[u32], right: &[u32], meter: &Meter) -> (usize, usize) {
    let (n, m) = (left.len(), right.len());
    let mut excess = 0usize;
    loop {
        // the band of a guessed distance |n - m| + 2 * excess
        let (down, across) = if n >= m {
            (n - m + excess, excess)
        } else {
            (excess, m - n + excess)
        };
        if down >= n && across >= m {
            return (n, m);
        }
        let grid = Grid {
            left,
            right,
            down,
            across,
            meter,
            base: 0,
        };
        // when the best leaves no more than the guessed distance, the real
        // distance is within the guess too and the best is the LCS itself
        if let Ok(lcs) = usize::try_from(grid.top_value())
            && n + m - 2 * lcs <= down + across
        {
            return (n - lcs, m - lcs);
        }
        excess = (excess * 2).max(1);
    }
}

fn diff_with(left: &[u32], right: &[u32], meter: &Meter, base: usize) -> Vec<DiffRun> {
    let mut out = Runs::default();
    let prefix = left.iter().zip(right).take_while(|(a, b)| a == b).count();
    out.push(DiffKind::Same, prefix);
    let (left, right) = (&left[prefix..], &right[prefix..]);
    if left.is_empty() || right.is_empty() {
        out.push(DiffKind::Removed, left.len());
        out.push(DiffKind::Added, right.len());
        return out.runs;
    }
    let (down, across) = band(left, right, meter);
    let grid = Grid {
        left,
        right,
        down,
        across,
        meter,
        base,
    };
    let bottom = grid.bottom();
    let entry = grid.walk(0, left.len(), 0, &bottom, &mut out);
    out.push(DiffKind::Added, right.len() - entry);
    out.runs
}

/// The entries as runs, with the "changed" merge applied as they come.
#[derive(Default)]
struct Runs {
    runs: Vec<DiffRun>,
}

impl Runs {
    fn push(&mut self, kind: DiffKind, mut count: usize) {
        if count == 0 {
            return;
        }
        if kind == DiffKind::Added
            && let Some(last) = self.runs.last_mut()
            && last.kind == DiffKind::Removed
        {
            // the removal right before this addition: the two are one change
            last.count -= 1;
            if last.count == 0 {
                self.runs.pop();
            }
            self.append(DiffKind::Changed, 1);
            count -= 1;
        }
        self.append(kind, count);
    }

    fn append(&mut self, kind: DiffKind, count: usize) {
        if count == 0 {
            return;
        }
        match self.runs.last_mut() {
            Some(last) if last.kind == kind => last.count += count,
            _ => self.runs.push(DiffRun { kind, count }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The side panel's algorithm as it was, the full table and all.
    fn reference(left: &[u32], right: &[u32]) -> Vec<DiffKind> {
        let (n, m) = (left.len(), right.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if left[i] == right[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let mut raw = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if left[i] == right[j] {
                raw.push(DiffKind::Same);
                i += 1;
                j += 1;
            } else if lcs[i + 1][j] >= lcs[i][j + 1] {
                raw.push(DiffKind::Removed);
                i += 1;
            } else {
                raw.push(DiffKind::Added);
                j += 1;
            }
        }
        raw.extend(std::iter::repeat_n(DiffKind::Removed, n - i));
        raw.extend(std::iter::repeat_n(DiffKind::Added, m - j));
        let mut out: Vec<DiffKind> = Vec::new();
        for kind in raw {
            if kind == DiffKind::Added && out.last() == Some(&DiffKind::Removed) {
                *out.last_mut().unwrap() = DiffKind::Changed;
                continue;
            }
            out.push(kind);
        }
        out
    }

    fn entries(runs: &[DiffRun]) -> Vec<DiffKind> {
        runs.iter()
            .flat_map(|run| std::iter::repeat_n(run.kind, run.count))
            .collect()
    }

    /// The paragraphs each side's entries take, which must be all of them.
    fn assert_consumes(runs: &[DiffRun], n: usize, m: usize) {
        let (mut i, mut j) = (0, 0);
        for run in runs {
            assert!(run.count > 0, "empty run in {runs:?}");
            match run.kind {
                DiffKind::Same | DiffKind::Changed => {
                    i += run.count;
                    j += run.count;
                }
                DiffKind::Removed => i += run.count,
                DiffKind::Added => j += run.count,
            }
        }
        assert_eq!((i, j), (n, m));
    }

    fn check(left: &[u32], right: &[u32]) {
        let expected = reference(left, right);
        for base in [0, 3, 40, BASE_CELLS] {
            let meter = Meter::default();
            let runs = diff_with(left, right, &meter, base);
            assert_eq!(
                entries(&runs),
                expected,
                "left {left:?} right {right:?} base {base}"
            );
            assert_consumes(&runs, left.len(), right.len());
            for pair in runs.windows(2) {
                assert_ne!(pair[0].kind, pair[1].kind, "unmerged runs {runs:?}");
            }
            assert_eq!(meter.live.get(), 0, "rows left alive");
        }
    }

    /// xorshift64*: the same inputs on every run.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, bound: usize) -> usize {
            (self.next() % bound as u64) as usize
        }

        fn list(&mut self, len: usize, alphabet: usize) -> Vec<u32> {
            (0..len).map(|_| self.below(alphabet) as u32).collect()
        }

        /// `list` with a few paragraphs replaced, dropped and inserted.
        fn edited(&mut self, list: &[u32], edits: usize, alphabet: usize) -> Vec<u32> {
            let mut out = list.to_vec();
            for _ in 0..edits {
                let at = self.below(out.len() + 1);
                match self.below(3) {
                    0 if at < out.len() => out[at] = self.below(alphabet) as u32,
                    1 if at < out.len() => {
                        out.remove(at);
                    }
                    _ => out.insert(at, self.below(alphabet) as u32),
                }
            }
            out
        }
    }

    #[test]
    fn empty_and_one_sided_lists() {
        check(&[], &[]);
        check(&[], &[7]);
        check(&[7], &[]);
        check(&[1, 2, 3], &[]);
        check(&[], &[1, 2, 3]);
        check(&[1, 2], &[1, 2]);
        check(&[1, 2], &[1, 2, 3]);
        check(&[1, 2, 3], &[1, 2]);
    }

    #[test]
    fn a_common_suffix_is_not_matched_like_a_prefix() {
        // the path takes the first `y` down, then pairs the second: trimming
        // the common suffix first would pair the last ones instead
        check(&[5, 5], &[5]);
        check(&[5], &[5, 5]);
        check(&[1, 5, 5], &[2, 5]);
        assert_eq!(
            paragraph_diff(&[5, 5], &[5]),
            vec![
                DiffRun {
                    kind: DiffKind::Same,
                    count: 1
                },
                DiffRun {
                    kind: DiffKind::Removed,
                    count: 1
                },
            ]
        );
    }

    #[test]
    fn a_removal_then_an_addition_is_one_change() {
        assert_eq!(
            paragraph_diff(&[1, 2, 3], &[1, 4, 3]),
            vec![
                DiffRun {
                    kind: DiffKind::Same,
                    count: 1
                },
                DiffRun {
                    kind: DiffKind::Changed,
                    count: 1
                },
                DiffRun {
                    kind: DiffKind::Same,
                    count: 1
                },
            ]
        );
        // two removals then two additions: the second removal and the first
        // addition merge, as the panel always showed it
        check(&[1, 2], &[3, 4]);
        assert_eq!(
            entries(&paragraph_diff(&[1, 2], &[3, 4])),
            vec![DiffKind::Removed, DiffKind::Changed, DiffKind::Added]
        );
    }

    #[test]
    fn matches_the_full_table_on_random_lists_with_many_ties() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..6000 {
            let alphabet = 1 + random.below(4);
            let (n, m) = (random.below(13), random.below(13));
            let left = random.list(n, alphabet);
            let right = random.list(m, alphabet);
            check(&left, &right);
        }
    }

    #[test]
    fn matches_the_full_table_on_longer_lists() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for _ in 0..300 {
            let alphabet = 1 + random.below(6);
            let (n, m) = (random.below(70), random.below(70));
            let left = random.list(n, alphabet);
            let right = random.list(m, alphabet);
            check(&left, &right);
        }
    }

    #[test]
    fn matches_the_full_table_on_edited_copies() {
        // documents against an edited version: narrow bands, repeated empty
        // paragraphs (id 0) and repeated headings tying the paths
        let mut random = Random(0xdead_beef_cafe_f00d);
        for round in 0..300 {
            let len = random.below(if round % 10 == 0 { 400 } else { 60 });
            let alphabet = 2 + random.below(30);
            let left: Vec<u32> = (0..len)
                .map(|_| match random.below(4) {
                    0 => 0,
                    _ => random.below(alphabet) as u32,
                })
                .collect();
            let edits = random.below(8);
            let right = random.edited(&left, edits, alphabet);
            check(&left, &right);
            check(&right, &left);
        }
    }

    #[test]
    fn the_band_holds_every_optimal_path() {
        let mut random = Random(0x0123_4567_89ab_cdef);
        for _ in 0..500 {
            let alphabet = 1 + random.below(5);
            let len = 1 + random.below(30);
            let left = random.list(len, alphabet);
            let edits = random.below(6);
            let right = random.edited(&left, edits, alphabet);
            if right.is_empty() {
                continue;
            }
            let (n, m) = (left.len(), right.len());
            let lcs = n - reference(&left, &right)
                .iter()
                .filter(|kind| matches!(kind, DiffKind::Removed | DiffKind::Changed))
                .count();
            let (down, across) = band(&left, &right, &Meter::default());
            assert!(down >= n - lcs && across >= m - lcs, "{left:?} {right:?}");
            assert!((down, across) == (n - lcs, m - lcs) || (down, across) == (n, m));
        }
    }

    /// Distinct paragraphs, with every seventh one an empty paragraph (id 0).
    fn document(len: usize, first_id: u32) -> Vec<u32> {
        (0..len)
            .map(|at| if at % 7 == 3 { 0 } else { first_id + at as u32 })
            .collect()
    }

    fn ceil_log2(n: usize) -> usize {
        n.next_power_of_two().trailing_zeros() as usize
    }

    #[test]
    fn a_large_document_with_a_few_edits_stays_small() {
        // 20,000 paragraphs a side: the full table would be 400 million cells
        let n = 20_000;
        let left = document(n, 1);
        let mut right = left.clone();
        right[5_000] = 900_001; // changed
        right.remove(12_000); // removed (left 12,000)
        right.insert(15_000, 900_002); // added
        right[19_000] = 900_003; // changed
        let m = right.len();
        let same = |count| DiffRun {
            kind: DiffKind::Same,
            count,
        };
        let one = |kind| DiffRun { kind, count: 1 };
        let expected = vec![
            same(5_000),
            one(DiffKind::Changed),
            same(6_999),
            one(DiffKind::Removed),
            same(3_000),
            one(DiffKind::Added),
            same(3_999),
            one(DiffKind::Changed),
            same(999),
        ];
        // D: 2 per change, 1 removal, 1 addition; rows hold at most D + 1 cells,
        // and the band search's guesses at most 2 * D + 3
        let width = 2 * 6 + 3;
        for (base, budget) in [(0, 0), (BASE_CELLS, BASE_CELLS)] {
            let meter = Meter::default();
            let runs = diff_with(&left, &right, &meter, base);
            assert_eq!(runs, expected);
            assert_consumes(&runs, n, m);
            assert!(
                meter.peak.get() <= (ceil_log2(n) + 4) * width + budget,
                "peak {} cells",
                meter.peak.get()
            );
            assert_eq!(meter.live.get(), 0);
        }
    }

    #[test]
    fn a_large_fully_different_pair_stays_within_log_rows() {
        // nothing in common: every row of the band is a full row
        let (n, m) = (3_000, 2_500);
        let left: Vec<u32> = (0..n as u32).collect();
        let right: Vec<u32> = (0..m as u32).map(|id| 1_000_000 + id).collect();
        let expected = vec![
            DiffRun {
                kind: DiffKind::Removed,
                count: n - 1,
            },
            DiffRun {
                kind: DiffKind::Changed,
                count: 1,
            },
            DiffRun {
                kind: DiffKind::Added,
                count: m - 1,
            },
        ];
        for (base, budget) in [(0, 0), (BASE_CELLS, BASE_CELLS)] {
            let meter = Meter::default();
            assert_eq!(diff_with(&left, &right, &meter, base), expected);
            let peak = meter.peak.get();
            assert!(
                peak <= (ceil_log2(n) + 4) * (m + 1) + budget,
                "peak {peak} cells"
            );
            // the full table: 7.5 million cells
            assert!(peak * 50 < (n + 1) * (m + 1), "peak {peak} cells");
        }
    }

    #[test]
    fn a_medium_document_with_repeated_paragraphs_matches_the_full_table() {
        let mut random = Random(0x5151_5151_5151_5151);
        let left: Vec<u32> = (0..1_200)
            .map(|at| match random.below(5) {
                0 => 0,
                1 => 1 + random.below(4) as u32,
                _ => 100 + at as u32,
            })
            .collect();
        let right = random.edited(&left, 40, 8);
        check(&left, &right);
        let unrelated = random.list(900, 3);
        check(&left[..700], &unrelated);
    }
}
