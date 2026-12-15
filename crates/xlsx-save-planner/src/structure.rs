//! Coordinate transformations used by row and column structural edits.
use super::cells::{
    SharedFragment, address, coordinate, decode_xml, serialize_styled_cell,
    shared_formula_fragments, xml_text,
};
use super::package::PackageEditor;
use super::sheets::{
    REFERENCE, all_descendants as all_nodes, pivot_sources_sheet, qualifier_matches, set_attribute,
};
use super::state::PlannerState;
use super::style_entries::{Element, children};
use super::styles::{StylesheetEditor, attr, esc};
use super::xml::{
    JsonExt, apply_patches, column_index as xml_col_index, column_letters, decode_basic,
    decode_xlsx_escapes, insert_at, open_non_empty, regex_flags, rels_path, set_kv_attr, span_in,
    splice,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub start: i64,
    pub end: i64,
}
impl Span {
    fn new(start: i64, end: i64) -> Self {
        Self { start, end }
    }
    fn len(self) -> i64 {
        self.end - self.start + 1
    }
    fn contains(self, pos: i64) -> bool {
        pos >= self.start && pos <= self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shift {
    Insert { boundary: i64, count: i64 },
    Delete { deleted: Span },
    Swap { first: Span, second: Span },
}

pub(super) fn move_position(position: i64, shift: Shift) -> Option<i64> {
    match shift {
        Shift::Insert { boundary, count } => Some(if position >= boundary {
            position + count
        } else {
            position
        }),
        Shift::Delete { deleted } if deleted.contains(position) => None,
        Shift::Delete { deleted } => Some(if position > deleted.end {
            position - deleted.len()
        } else {
            position
        }),
        Shift::Swap { first, second } => Some(if first.contains(position) {
            position + second.len()
        } else if second.contains(position) {
            position - first.len()
        } else {
            position
        }),
    }
}

pub(super) fn move_range(range: Span, shift: Shift) -> Result<Option<Span>, String> {
    match shift {
        Shift::Insert { boundary, count } => Ok(Some(Span::new(
            if range.start >= boundary {
                range.start + count
            } else {
                range.start
            },
            if range.end >= boundary {
                range.end + count
            } else {
                range.end
            },
        ))),
        Shift::Delete { deleted } => {
            if range.start >= deleted.start && range.end <= deleted.end {
                return Ok(None);
            }
            let count = deleted.len();
            let start = if range.start > deleted.end {
                range.start - count
            } else {
                range.start.min(deleted.start)
            };
            let end = if range.end > deleted.end {
                range.end - count
            } else if range.end >= deleted.start {
                deleted.start - 1
            } else {
                range.end
            };
            Ok((end >= start).then_some(Span::new(start, end)))
        }
        Shift::Swap { first, second } => {
            if range.end < first.start
                || range.start > second.end
                || (range.start <= first.start && range.end >= second.end)
            {
                return Ok(Some(range));
            }
            if range.start >= first.start && range.end <= first.end {
                let d = second.len();
                return Ok(Some(Span::new(range.start + d, range.end + d)));
            }
            if range.start >= second.start && range.end <= second.end {
                let d = first.len();
                return Ok(Some(Span::new(range.start - d, range.end - d)));
            }
            Err("A range partially overlaps the moved rows — the move cannot be saved.".into())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Row,
    Column,
}

pub(super) fn parse_shift(op: &Value) -> Result<Option<(Axis, Shift)>, String> {
    let kind = op.req_str("kind", "Structural operation has no kind.")?;
    let axis = match kind {
        "insert-rows" | "remove-rows" | "move-rows" => Axis::Row,
        "insert-cols" | "remove-cols" => Axis::Column,
        _ => return Ok(None),
    };
    let index = op.req_i64("index", "Invalid structural index.")?;
    let count = op.req_i64("count", "Invalid structural count.")?;
    let end = index
        .checked_add(count)
        .ok_or("Structural coordinate is too large.")?;
    let shift = match kind {
        "insert-rows" | "insert-cols" => Shift::Insert {
            boundary: index,
            count,
        },
        "remove-rows" | "remove-cols" => Shift::Delete {
            deleted: Span::new(index, end - 1),
        },
        "move-rows" => {
            let before = op.req_i64("before", "Invalid row move target.")?;
            if before >= index && before <= end {
                return Err("A row move has a target inside the moved block — aborted.".into());
            }
            if before > index {
                Shift::Swap {
                    first: Span::new(index, end - 1),
                    second: Span::new(end, before - 1),
                }
            } else {
                Shift::Swap {
                    first: Span::new(before, index - 1),
                    second: Span::new(index, end - 1),
                }
            }
        }
        _ => unreachable!(),
    };
    Ok(Some((axis, shift)))
}

fn splice_slice(xml: &str, target: &str, replacement: &str) -> String {
    let (a, b) = span_in(xml, target);
    splice(xml, a, b, replacement)
}
fn append_child(xml: &str, el: Element<'_>, child: &str) -> String {
    if el.xml.ends_with("/>") {
        splice_slice(
            xml,
            el.xml,
            &format!("{}{child}</{}>", open_non_empty(el.xml), el.name),
        )
    } else {
        insert_at(xml, span_in(xml, el.inner).1, child)
    }
}
fn push_patch(changes: &mut Vec<(usize, usize, String)>, xml: &str, slice: &str, val: String) {
    let (a, b) = span_in(xml, slice);
    changes.push((a, b, val));
}
fn sheet_data_el(xml: &str) -> Result<Option<Element<'_>>, String> {
    let root = root_element(xml, "Worksheet has no sheetData element.")?;
    Ok(children(root.inner)
        .into_iter()
        .find(|e| e.name == "sheetData"))
}
fn root_element<'a>(xml: &'a str, err: &str) -> Result<Element<'a>, String> {
    children(xml)
        .into_iter()
        .next()
        .ok_or_else(|| err.to_owned())
}

fn column_index(letters: &str) -> Option<i64> {
    (letters.len() <= 3)
        .then(|| xml_col_index(letters))
        .flatten()
}
struct CellReference {
    column: i64,
    row: i64,
    column_dollar: bool,
    row_dollar: bool,
}
impl CellReference {
    fn coord(&self, axis: Axis) -> i64 {
        if axis == Axis::Row {
            self.row
        } else {
            self.column
        }
    }
    fn set_coord(&mut self, axis: Axis, val: i64) {
        if axis == Axis::Row {
            self.row = val;
        } else {
            self.column = val;
        }
    }
    fn clear_dollars(&mut self) {
        self.row_dollar = false;
        self.column_dollar = false;
    }
}
fn parse_cell(token: &str) -> Option<CellReference> {
    let bytes = token.as_bytes();
    let column_dollar = bytes.first() == Some(&b'$');
    let start = usize::from(column_dollar);
    let mut at = start;
    while bytes.get(at).is_some_and(u8::is_ascii_uppercase) {
        at += 1;
    }
    let column = column_index(&token[start..at])?;
    let row_dollar = bytes.get(at) == Some(&b'$');
    at += usize::from(row_dollar);
    let row = token.get(at..)?.parse::<i64>().ok()? - 1;
    Some(CellReference {
        column,
        row,
        column_dollar,
        row_dollar,
    })
}
fn render_cell(cell: &CellReference) -> String {
    format!(
        "{}{}{}{}",
        if cell.column_dollar { "$" } else { "" },
        column_letters(cell.column),
        if cell.row_dollar { "$" } else { "" },
        cell.row + 1
    )
}
fn shift_cells(
    first_raw: &str,
    second_raw: Option<&str>,
    shift: Shift,
    axis: Axis,
    strip_dollars: bool,
    original: &str,
) -> Result<Option<String>, String> {
    let Some(mut first) = parse_cell(first_raw) else {
        return Ok(Some(original.to_owned()));
    };
    if strip_dollars {
        first.clear_dollars();
    }
    let Some(second_raw) = second_raw else {
        let Some(pos) = move_position(first.coord(axis), shift) else {
            return Ok(None);
        };
        first.set_coord(axis, pos);
        return Ok(Some(render_cell(&first)));
    };
    let Some(mut second) = parse_cell(second_raw) else {
        return Ok(Some(original.to_owned()));
    };
    if strip_dollars {
        second.clear_dollars();
    }
    let Some(moved) = move_range(Span::new(first.coord(axis), second.coord(axis)), shift)? else {
        return Ok(None);
    };
    first.set_coord(axis, moved.start);
    second.set_coord(axis, moved.end);
    Ok(Some(format!(
        "{}:{}",
        render_cell(&first),
        render_cell(&second)
    )))
}
fn shift_reference(token: &str, shift: Shift, axis: Axis) -> Result<Option<String>, String> {
    let parts: Vec<_> = token.split(':').collect();
    if parts.len() == 2 {
        let first = parts[0].strip_prefix('$').unwrap_or(parts[0]);
        let second = parts[1].strip_prefix('$').unwrap_or(parts[1]);
        let d0 = if parts[0].starts_with('$') { "$" } else { "" };
        let d1 = if parts[1].starts_with('$') { "$" } else { "" };
        if let (Some(a), Some(b)) = (column_index(first), column_index(second)) {
            return if axis == Axis::Row {
                Ok(Some(token.to_owned()))
            } else {
                Ok(move_range(Span::new(a, b), shift)?.map(|r| {
                    format!(
                        "{d0}{}:{d1}{}",
                        column_letters(r.start),
                        column_letters(r.end)
                    )
                }))
            };
        }
        if let (Ok(a), Ok(b)) = (first.parse::<i64>(), second.parse::<i64>()) {
            return if axis == Axis::Column {
                Ok(Some(token.to_owned()))
            } else {
                Ok(move_range(Span::new(a - 1, b - 1), shift)?
                    .map(|r| format!("{d0}{}:{d1}{}", r.start + 1, r.end + 1)))
            };
        }
    }
    shift_cells(parts[0], parts.get(1).copied(), shift, axis, false, token)
}

pub(super) fn move_ref_range(
    reference: &str,
    shift: Shift,
    axis: Axis,
) -> Result<Option<String>, String> {
    let mut parts = reference.split(':');
    let first = parts.next().unwrap_or("");
    shift_cells(first, parts.next(), shift, axis, true, reference)
}

pub(super) fn shift_formula_text(
    formula: &str,
    sheet_name: &str,
    shift: Shift,
    axis: Axis,
    qualified_only: bool,
) -> Result<String, String> {
    let regex = regex_flags(REFERENCE, "gu")?;
    let mut output = String::new();
    for (index, segment) in formula.split('"').enumerate() {
        if index != 0 {
            output.push('"');
        }
        if index % 2 == 1 {
            output.push_str(segment);
            continue;
        }
        let mut failure = None;
        let rewritten = regex
            .try_replace_all(segment, |matched| {
                let qualifier = matched.get(2);
                if qualifier.is_none() && qualified_only
                    || qualifier.is_some_and(|q| !qualifier_matches(q, sheet_name))
                {
                    return matched.as_str().to_owned();
                }
                let token = matched.get(3).unwrap_or("");
                let shifted = match shift_reference(token, shift, axis) {
                    Ok(Some(value)) => value,
                    Ok(None) => {
                        failure = Some(format!(
                            "A formula references the deleted range ({token}) — deletion aborted."
                        ));
                        return matched.as_str().to_owned();
                    }
                    Err(error) => {
                        failure = Some(error);
                        return matched.as_str().to_owned();
                    }
                };
                format!(
                    "{}{}{shifted}",
                    matched.get(1).unwrap_or(""),
                    qualifier.map(|q| format!("{q}!")).unwrap_or_default()
                )
            })
            .map_err(|e| e.to_string())?;
        if let Some(error) = failure {
            return Err(error);
        }
        output.push_str(&rewritten);
    }
    Ok(output)
}

struct AxisReference {
    shifts: bool,
    range: bool,
    start: i64,
    start_relative: bool,
    end: i64,
    end_relative: bool,
}
fn axis_ordinal(part: &str, axis: Axis) -> Option<(i64, bool)> {
    if let Some(cell) = parse_cell(part) {
        return Some(if axis == Axis::Row {
            (cell.row, !cell.row_dollar)
        } else {
            (cell.column, !cell.column_dollar)
        });
    }
    let (absolute, body) = match part.strip_prefix('$') {
        Some(body) => (true, body),
        None => (false, part),
    };
    if axis == Axis::Column {
        column_index(body).map(|c| (c, !absolute))
    } else {
        body.parse::<i64>().ok().map(|r| (r - 1, !absolute))
    }
}
fn axis_references(
    formula: &str,
    sheet: &str,
    axis: Axis,
    qualified_only: bool,
) -> Result<Vec<AxisReference>, String> {
    let regex = regex_flags(REFERENCE, "gu")?;
    let mut refs = Vec::new();
    for (index, segment) in formula.split('"').enumerate() {
        if index % 2 == 1 {
            continue;
        }
        for found in regex.try_find_iter(segment) {
            let found = found.map_err(|e| e.to_string())?;
            let parts: Vec<_> = found.get(3).unwrap_or("").split(':').collect();
            let (Some((start, start_relative)), Some((end, end_relative))) = (
                parts.first().and_then(|p| axis_ordinal(p, axis)),
                parts.last().and_then(|p| axis_ordinal(p, axis)),
            ) else {
                continue;
            };
            let shifts = found
                .get(2)
                .map_or(!qualified_only, |q| qualifier_matches(q, sheet));
            refs.push(AxisReference {
                shifts,
                range: parts.len() > 1,
                start,
                start_relative,
                end,
                end_relative,
            });
        }
    }
    Ok(refs)
}
fn fragment_axis(fragment: &SharedFragment<'_>, axis: Axis) -> Result<i64, String> {
    let coord = if axis == Axis::Row {
        fragment
            .row
            .checked_sub(1)
            .ok_or("Invalid shared formula row.")?
    } else {
        fragment.column
    };
    i64::try_from(coord).map_err(|_| "Shared formula coordinate is too large.".into())
}

pub(super) fn materialize_broken_shared_formulas(
    xml: &str,
    sheet: &str,
    shift: Shift,
    axis: Axis,
    cells_move: bool,
) -> Result<String, String> {
    if matches!(shift, Shift::Swap { .. }) {
        return Ok(xml.to_owned());
    }
    let fragments = shared_formula_fragments(xml);
    let masters: HashMap<_, _> = fragments
        .iter()
        .filter(|f| f.anchor && !f.body.is_empty())
        .map(|f| (f.si, f))
        .collect();
    let mut broken = HashSet::new();
    let max = if axis == Axis::Row { 1_048_575 } else { 16_383 };
    let maybe_move = |pos, do_move| {
        if do_move {
            move_position(pos, shift)
        } else {
            Some(pos)
        }
    };
    let maybe_move_span = |span, do_move| {
        if do_move {
            move_range(span, shift)
        } else {
            Ok(Some(span))
        }
    };
    for (si, master) in &masters {
        let position = fragment_axis(master, axis)?;
        let Some(anchor_to) = maybe_move(position, cells_move) else {
            broken.insert(*si);
            continue;
        };
        let references = axis_references(&decode_xml(master.body), sheet, axis, !cells_move)?;
        for follower in fragments
            .iter()
            .filter(|f| f.si == *si && !f.anchor && f.body.is_empty())
        {
            let fpos = fragment_axis(follower, axis)?;
            let Some(target) = maybe_move(fpos, cells_move) else {
                continue;
            };
            let (offset, moved_offset) = (fpos - position, target - anchor_to);
            let mut safe = true;
            for r in &references {
                let start = r.start + if r.start_relative { offset } else { 0 };
                let end = r.end + if r.end_relative { offset } else { 0 };
                if !(0..=max).contains(&start) || !(0..=max).contains(&end) {
                    safe = false;
                    break;
                }
                let ok = if !r.range {
                    let before = maybe_move(r.start, r.shifts);
                    let after = maybe_move(start, r.shifts);
                    before.is_some()
                        && after
                            == before.map(|p| p + if r.start_relative { moved_offset } else { 0 })
                } else {
                    let before = maybe_move_span(Span::new(r.start, r.end), r.shifts)?;
                    let after = maybe_move_span(Span::new(start, end), r.shifts)?;
                    let expected = before.map(|p| {
                        Span::new(
                            p.start + if r.start_relative { moved_offset } else { 0 },
                            p.end + if r.end_relative { moved_offset } else { 0 },
                        )
                    });
                    before.is_some() && after == expected
                };
                if !ok {
                    safe = false;
                    break;
                }
            }
            if !safe {
                broken.insert(*si);
                break;
            }
        }
    }
    if broken.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut output = String::new();
    let mut cursor = 0;
    for fragment in &fragments {
        if !broken.contains(fragment.si) {
            continue;
        }
        let Some(master) = masters.get(fragment.si) else {
            continue;
        };
        if cells_move && move_position(fragment_axis(fragment, axis)?, shift).is_none() {
            continue;
        }
        if !fragment.anchor && !fragment.body.is_empty() {
            continue;
        }
        let body = if fragment.anchor {
            fragment.body.to_owned()
        } else {
            let as_i64 = |v, err: &str| i64::try_from(v).map_err(|_| err.to_owned());
            let row_delta = as_i64(fragment.row, "Shared formula row is too large.")?
                - as_i64(master.row, "Shared formula row is too large.")?;
            let col = as_i64(fragment.column, "Shared formula column is too large.")?;
            let col_delta = col - as_i64(master.column, "Shared formula column is too large.")?;
            let translated = xlsx_shared_formula::translate_shared_formula(
                &decode_xml(master.body),
                row_delta,
                col_delta,
            )
            .ok_or_else(|| {
                format!(
                    "The shared formula in {}{} would reference cells outside the sheet — aborted.",
                    column_letters(col),
                    fragment.row
                )
            })?;
            xml_text(&translated)
        };
        let mut open = open_non_empty(
            &fragment.xml[..fragment.xml.find('>').unwrap_or(fragment.xml.len()) + 1],
        );
        for key in ["t", "ref", "si"] {
            open = set_attribute(&open, key, None);
        }
        output.push_str(&xml[cursor..fragment.start]);
        output.push_str(&format!("{open}{body}</f>"));
        cursor = fragment.end;
    }
    output.push_str(&xml[cursor..]);
    Ok(output)
}

#[derive(Clone, Copy)]
pub(super) enum FormulaPart {
    Worksheet,
    Workbook,
    Chart,
}

pub(super) fn shift_qualified_formulas(
    xml: &str,
    sheet: &str,
    shift: Shift,
    axis: Axis,
    part: FormulaPart,
) -> Result<String, String> {
    let mut changes = Vec::new();
    for element in all_nodes(xml) {
        let is_formula = match part {
            FormulaPart::Worksheet => {
                matches!(element.name, "f" | "formula" | "formula1" | "formula2")
            }
            FormulaPart::Workbook => element.name == "definedName",
            FormulaPart::Chart => element.name == "c:f",
        };
        if is_formula && !element.inner.is_empty() {
            let shifted =
                shift_formula_text(&decode_basic(element.inner), sheet, shift, axis, true)?;
            push_patch(&mut changes, xml, element.inner, xml_text(&shifted));
        }
        if matches!(part, FormulaPart::Worksheet)
            && element.name == "hyperlink"
            && let Some(location) = attr(element.xml, "location")
        {
            let decoded = decode_basic(location);
            let shifted = shift_formula_text(&decoded, sheet, shift, axis, true)?;
            // a location the shift does not move keeps its bytes (and its entities)
            if shifted != decoded {
                push_patch(
                    &mut changes,
                    xml,
                    element.xml,
                    set_attribute(element.xml, "location", Some(&shifted)),
                );
            }
        }
    }
    Ok(apply_patches(xml, changes))
}

pub(super) fn shift_sheet_formulas(
    xml: &str,
    sheet: &str,
    shift: Shift,
    axis: Axis,
) -> Result<String, String> {
    let mut changes = Vec::new();
    for element in all_nodes(xml) {
        if !matches!(element.name, "f" | "formula" | "formula1" | "formula2")
            || element.xml.ends_with("/>")
        {
            continue;
        }
        let shifted = shift_formula_text(&decode_basic(element.inner), sheet, shift, axis, false)?;
        let open_end = element.xml.find('>').ok_or("Malformed formula element.")? + 1;
        let mut open = element.xml[..open_end].to_owned();
        if element.name == "f"
            && let Some(reference) = attr(element.xml, "ref")
        {
            if let Shift::Swap { first, second } = shift
                && axis == Axis::Row
                && let (Some(start), Some(end)) = (
                    reference.split(':').next().and_then(parse_cell),
                    reference.rsplit(':').next().and_then(parse_cell),
                )
            {
                let outside = end.row < first.start || start.row > second.end;
                let in_first = start.row >= first.start && end.row <= first.end;
                let in_second = start.row >= second.start && end.row <= second.end;
                if !outside && !in_first && !in_second {
                    return Err("A shared formula anchor overlaps the moved rows — the move cannot be saved.".into());
                }
            }
            let moved = move_ref_range(reference, shift, axis)?
                .ok_or("Deletion would remove a shared formula anchor — aborted.")?;
            open = set_attribute(&open, "ref", Some(&moved));
        }
        push_patch(
            &mut changes,
            xml,
            element.xml,
            format!("{open}{}</{}>", xml_text(&shifted), element.name),
        );
    }
    Ok(apply_patches(xml, changes))
}

fn shift_row_xml(
    row: &str,
    position: i64,
    axis: Axis,
    shift: Shift,
) -> Result<Option<(i64, String)>, String> {
    let root = root_element(row, "Malformed worksheet row.")?;
    let row_position = if axis == Axis::Row {
        let Some(moved) = move_position(position, shift) else {
            return Ok(None);
        };
        moved
    } else {
        position
    };
    let mut changes = Vec::new();
    for cell in children(root.inner).into_iter().filter(|e| e.name == "c") {
        let Some(mut parsed) = attr(cell.xml, "r").and_then(parse_cell) else {
            continue;
        };
        let next = if axis == Axis::Row {
            Some(row_position)
        } else {
            move_position(parsed.column, shift)
        };
        let (a, b) = span_in(row, cell.xml);
        let value = match next {
            Some(next) => {
                parsed.set_coord(axis, next);
                set_attribute(cell.xml, "r", Some(&render_cell(&parsed)))
            }
            None => String::new(),
        };
        changes.push((a, b, value));
    }
    let mut updated = apply_patches(row, changes);
    if axis == Axis::Row && row_position != position {
        updated = set_attribute(&updated, "r", Some(&(row_position + 1).to_string()));
    }
    if axis == Axis::Column {
        updated = set_attribute(&updated, "spans", None);
    }
    Ok(Some((row_position, updated)))
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}
fn anchor_mark(position: i64, shift: Shift) -> (i64, bool) {
    match shift {
        Shift::Delete { deleted } if deleted.contains(position) => (deleted.start, true),
        _ => (move_position(position, shift).unwrap_or(position), false),
    }
}
fn anchor_child<'a>(anchor: Element<'a>, name: &str) -> Option<Element<'a>> {
    all_nodes(anchor.inner)
        .into_iter()
        .find(|n| local(n.name) == name)
}
fn anchor_value<'a>(mark: Element<'a>, tag: &str) -> Option<(Element<'a>, i64)> {
    let child = anchor_child(mark, tag)?;
    Some((child, child.inner.parse().ok()?))
}

pub(super) fn shift_drawing_anchors(xml: &str, ops: &[Value]) -> Result<String, String> {
    let mut result = xml.to_owned();
    for op in ops {
        let Some((axis, shift)) = parse_shift(op)? else {
            continue;
        };
        let (tag, offset_tag) = if axis == Axis::Row {
            ("row", "rowOff")
        } else {
            ("col", "colOff")
        };
        let nodes = all_nodes(&result);
        let mut changes = Vec::new();
        if matches!(shift, Shift::Swap { .. }) {
            for anchor in nodes
                .iter()
                .copied()
                .filter(|n| matches!(local(n.name), "twoCellAnchor" | "oneCellAnchor" | "anchor"))
            {
                let Some(from) = anchor_child(anchor, "from").and_then(|m| anchor_value(m, tag))
                else {
                    continue;
                };
                if local(anchor.name) == "oneCellAnchor" {
                    if let Some(moved) = move_position(from.1, shift)
                        && moved != from.1
                    {
                        push_patch(&mut changes, &result, from.0.inner, moved.to_string());
                    }
                } else if let Some(to) =
                    anchor_child(anchor, "to").and_then(|m| anchor_value(m, tag))
                    && let Some(moved) = move_range(Span::new(from.1, to.1), shift)?
                    && (moved.start != from.1 || moved.end != to.1)
                {
                    for (el, val) in [(from.0, moved.start), (to.0, moved.end)] {
                        push_patch(&mut changes, &result, el.inner, val.to_string());
                    }
                }
            }
        } else {
            for mark in nodes
                .iter()
                .copied()
                .filter(|n| matches!(local(n.name), "from" | "to"))
            {
                let Some((el, value)) = anchor_value(mark, tag) else {
                    continue;
                };
                let (moved, clamped) = anchor_mark(value, shift);
                push_patch(&mut changes, &result, el.inner, moved.to_string());
                if clamped
                    && let Some(offset) = anchor_child(mark, offset_tag)
                    && offset.inner.parse::<i64>().is_ok()
                {
                    push_patch(&mut changes, &result, offset.inner, "0".into());
                }
            }
        }
        result = apply_patches(&result, changes);
    }
    Ok(result)
}

pub(super) fn shift_ole_anchors(xml: &str, ops: &[Value]) -> Result<String, String> {
    if !xml.contains("<oleObjects") {
        return Ok(xml.to_owned());
    }
    replace_xml_elements(xml, "oleObjects", |el| shift_drawing_anchors(el.xml, ops))
}

pub(super) fn shift_sheet_positions(xml: &str, shift: Shift, axis: Axis) -> Result<String, String> {
    let Some(data) = sheet_data_el(xml)? else {
        return Ok(xml.to_owned());
    };
    let mut inner = String::new();
    let mut cursor = 0;
    let mut sorted = Vec::new();
    let swap = matches!(shift, Shift::Swap { .. });
    for row in children(data.inner).into_iter().filter(|e| e.name == "row") {
        let (start, end) = span_in(data.inner, row.xml);
        let gap = &data.inner[cursor..start];
        if swap && !gap.trim().is_empty() {
            return Err("sheetData holds content other than rows — move aborted.".into());
        }
        if !swap {
            inner.push_str(gap);
        }
        if let Some(index) = attr(row.xml, "r").and_then(|v| v.parse::<i64>().ok()) {
            if let Some((pos, text)) = shift_row_xml(row.xml, index - 1, axis, shift)? {
                if swap {
                    sorted.push((pos, text));
                } else {
                    inner.push_str(&text);
                }
            }
        } else if swap {
            return Err("sheetData holds content other than rows — move aborted.".into());
        } else {
            inner.push_str(row.xml);
        }
        cursor = end;
    }
    let remainder = &data.inner[cursor..];
    if swap {
        if !remainder.trim().is_empty() {
            return Err("sheetData holds content other than rows — move aborted.".into());
        }
        sorted.sort_by_key(|(pos, _)| *pos);
        for (_, row) in sorted {
            inner.push_str(&row);
        }
    } else {
        inner.push_str(remainder);
    }
    if data.xml.ends_with("/>") {
        return Ok(xml.to_owned());
    }
    Ok(splice_slice(xml, data.inner, &inner))
}

fn replace_xml_elements<F>(xml: &str, tag: &str, mut edit: F) -> Result<String, String>
where
    F: FnMut(Element<'_>) -> Result<String, String>,
{
    let mut changes = Vec::new();
    for element in all_nodes(xml).into_iter().filter(|e| e.name == tag) {
        let (a, b) = span_in(xml, element.xml);
        changes.push((a, b, edit(element)?));
    }
    Ok(apply_patches(xml, changes))
}

pub(super) fn shift_column_definitions(xml: &str, shift: Shift) -> Result<String, String> {
    replace_xml_elements(xml, "col", |el| {
        if !el.xml.ends_with("/>") {
            return Ok(el.xml.to_owned());
        }
        let parse_pos = |k| {
            attr(el.xml, k)
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|v| *v > 0)
        };
        let (Some(start), Some(end)) = (parse_pos("min"), parse_pos("max")) else {
            return Ok(el.xml.to_owned());
        };
        let Some(moved) = move_range(Span::new(start - 1, end - 1), shift)? else {
            return Ok(String::new());
        };
        let changed = set_attribute(el.xml, "min", Some(&(moved.start + 1).to_string()));
        Ok(set_attribute(
            &changed,
            "max",
            Some(&(moved.end + 1).to_string()),
        ))
    })
}

fn shift_ref_el(
    xml: &str,
    tag: &str,
    shift: Shift,
    axis: Axis,
    drop_if_none: bool,
) -> Result<String, String> {
    replace_xml_elements(xml, tag, |el| {
        let Some(r) = attr(el.xml, "ref") else {
            return Ok(el.xml.to_owned());
        };
        Ok(match move_ref_range(r, shift, axis)? {
            Some(m) => set_attribute(el.xml, "ref", Some(&m)),
            None if drop_if_none => String::new(),
            None => el.xml.to_owned(),
        })
    })
}

fn recount_section(
    xml: &str,
    parent: &str,
    child: &str,
    require_count: bool,
) -> Result<String, String> {
    replace_xml_elements(xml, parent, |el| {
        if require_count && (attr(el.xml, "count").is_none() || el.xml.ends_with("/>")) {
            return Ok(el.xml.to_owned());
        }
        let count = children(el.inner)
            .iter()
            .filter(|c| c.name == child)
            .count();
        Ok(if count == 0 {
            String::new()
        } else if attr(el.xml, "count").is_some() {
            set_attribute(el.xml, "count", Some(&count.to_string()))
        } else {
            el.xml.to_owned()
        })
    })
}

fn shift_auto_filter(xml: &str, shift: Shift, axis: Axis) -> Result<String, String> {
    let Some(reference) = attr(xml, "ref") else {
        return Ok(xml.to_owned());
    };
    let Some(moved) = move_ref_range(reference, shift, axis)? else {
        return Ok(xml.to_owned());
    };
    let first_col = |r: &str| r.split(':').next().and_then(parse_cell).map(|c| c.column);
    let mut result = set_attribute(xml, "ref", Some(&moved));
    if let (Some(from), Some(to)) = (first_col(reference), first_col(&moved)) {
        result = replace_xml_elements(&result, "filterColumn", |el| {
            if axis != Axis::Column {
                return Ok(el.xml.to_owned());
            }
            let Some(column) = attr(el.xml, "colId").and_then(|s| s.parse::<i64>().ok()) else {
                return Ok(el.xml.to_owned());
            };
            Ok(match move_position(from + column, shift) {
                Some(next) => set_attribute(el.xml, "colId", Some(&(next - to).to_string())),
                None => String::new(),
            })
        })?;
    }
    result = shift_ref_el(&result, "sortCondition", shift, axis, true)?;
    replace_xml_elements(&result, "sortState", |el| {
        let Some(r) = attr(el.xml, "ref") else {
            return Ok(el.xml.to_owned());
        };
        let res = move_ref_range(r, shift, axis)?
            .map(|v| set_attribute(el.xml, "ref", Some(&v)))
            .unwrap_or_else(|| el.xml.to_owned());
        let empty = children(&res)
            .into_iter()
            .next()
            .is_some_and(|e| e.inner.trim().is_empty() && !e.xml.ends_with("/>"));
        Ok(if empty { String::new() } else { res })
    })
}

pub(super) fn shift_ranged_features(xml: &str, shift: Shift, axis: Axis) -> Result<String, String> {
    let mut result = shift_ref_el(xml, "mergeCell", shift, axis, true)?;
    result = recount_section(&result, "mergeCells", "mergeCell", false)?;
    result = shift_ref_el(&result, "dimension", shift, axis, false)?;
    result = replace_xml_elements(&result, "autoFilter", |el| {
        shift_auto_filter(el.xml, shift, axis)
    })?;
    for (tag, key) in [
        ("hyperlink", "ref"),
        ("dataValidation", "sqref"),
        ("conditionalFormatting", "sqref"),
    ] {
        result = replace_xml_elements(&result, tag, |el| {
            let Some(r) = attr(el.xml, key) else {
                return Ok(el.xml.to_owned());
            };
            let mut moved = Vec::new();
            for item in r.split(' ') {
                if let Some(value) = move_ref_range(item, shift, axis)? {
                    moved.push(value);
                }
            }
            Ok(if moved.is_empty() {
                String::new()
            } else {
                set_attribute(el.xml, key, Some(&moved.join(" ")))
            })
        })?;
    }
    recount_section(&result, "dataValidations", "dataValidation", true)
}

fn append_attribute(xml: &str, name: &str, value: &str) -> String {
    let Some(end) = xml.find('>') else {
        return xml.to_owned();
    };
    let pos = end - usize::from(xml.as_bytes().get(end.wrapping_sub(1)) == Some(&b'/'));
    insert_at(xml, pos, &format!(" {name}=\"{}\"", esc(value)))
}
fn replace_attr_at_end(xml: &str, name: &str, value: Option<&str>) -> String {
    let cleared = set_attribute(xml, name, None);
    match value {
        Some(v) => append_attribute(&cleared, name, v),
        None => cleared,
    }
}
fn op_sets_attrs(op: &Value, include_style: bool) -> bool {
    if include_style && op.get("style").is_some() {
        true
    } else if let Some(size) = op.get("size") {
        !size.is_null()
    } else if let Some(level) = op.get("level") {
        level.as_u64().unwrap_or(0) > 0 || op.is_true("collapsed")
    } else {
        op.is_true("hidden")
    }
}
fn patch_row_attributes(row: &str, op: &Value) -> Result<String, String> {
    let mut result = row.to_owned();
    if let Some(size) = op.get("size") {
        result = set_attribute(&set_attribute(&result, "ht", None), "customHeight", None);
        if !size.is_null() {
            let number = size.as_f64().ok_or("Invalid row height.")?;
            let formatted =
                jscompat::number_to_string(jscompat::math_round(number * 100.0) / 100.0);
            result = append_attribute(
                &append_attribute(&result, "ht", &formatted),
                "customHeight",
                "1",
            );
        }
    } else if let Some(level) = op.get("level") {
        let level = level.as_u64().ok_or("Invalid row outline level.")?;
        result = replace_attr_at_end(
            &result,
            "outlineLevel",
            (level > 0).then(|| level.to_string()).as_deref(),
        );
        if let Some(collapsed) = op.get("collapsed") {
            result = replace_attr_at_end(
                &result,
                "collapsed",
                (collapsed.as_bool() == Some(true)).then_some("1"),
            );
        }
    } else {
        result = replace_attr_at_end(&result, "hidden", op.is_true("hidden").then_some("1"));
    }
    Ok(result)
}

/// Applies a run of consecutive row attribute ops (height, hidden, outline)
/// in one pass over `sheetData`: one op at a time rewrites the whole sheet per
/// op, which takes seconds for the thousands of single-row ops an undo
/// journals (decision 0133). The bytes are those `apply_row_attributes` writes
/// op by op; a sheet whose rows are not in strictly ascending order (or lack a
/// readable `r`) is written op by op.
pub(super) fn apply_row_attribute_run(xml: &str, ops: &[&Value]) -> Result<String, String> {
    if ops.len() < 2 {
        let mut result = xml.to_owned();
        for op in ops {
            result = apply_row_attributes(&result, op)?;
        }
        return Ok(result);
    }
    // the bounds each op reads, in order: the first invalid one fails as it would alone
    let mut bounds = Vec::with_capacity(ops.len());
    for op in ops {
        let start = coordinate(op, "start")?;
        let end = coordinate(op, "end")?.min(1_048_575);
        bounds.push((start, end));
    }
    if bounds.iter().all(|(start, end)| start > end) {
        return Ok(xml.to_owned());
    }
    let data = sheet_data_el(xml)?.ok_or("Worksheet has no sheetData element.")?;
    let rows: Vec<_> = children(data.inner)
        .into_iter()
        .filter(|r| r.name == "row")
        .collect();
    let mut indexes = Vec::with_capacity(rows.len());
    for row in &rows {
        let Some(index) = attr(row.xml, "r")
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
        else {
            return sequential_row_attributes(xml, ops);
        };
        if indexes.last().is_some_and(|last| *last >= index) {
            return sequential_row_attributes(xml, ops);
        }
        indexes.push(index);
    }
    let mut existing: Vec<Option<String>> = vec![None; rows.len()];
    let mut created: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    for (op, &(start, end)) in ops.iter().zip(&bounds) {
        if start > end {
            continue;
        }
        let first = indexes.partition_point(|i| *i < start);
        let last = indexes.partition_point(|i| *i <= end);
        for slot in first..last {
            let current = existing[slot]
                .take()
                .unwrap_or_else(|| rows[slot].xml.to_owned());
            existing[slot] = Some(patch_row_attributes(&current, op)?);
        }
        let keys: Vec<usize> = created.range(start..=end).map(|(k, _)| *k).collect();
        for key in keys {
            if let Some(row) = created.get_mut(&key) {
                *row = patch_row_attributes(row, op)?;
            }
        }
        if op_sets_attrs(op, false) {
            let mut next_existing = first;
            for index in start..=end {
                while next_existing < last && indexes[next_existing] < index {
                    next_existing += 1;
                }
                if next_existing < last && indexes[next_existing] == index {
                    continue;
                }
                if let std::collections::btree_map::Entry::Vacant(slot) = created.entry(index) {
                    slot.insert(patch_row_attributes(
                        &format!("<row r=\"{}\"/>", index + 1),
                        op,
                    )?);
                }
            }
        }
    }
    let mut body = String::new();
    let mut cursor = 0;
    let mut pending = created.into_iter().peekable();
    for (slot, row) in rows.iter().enumerate() {
        let (offset, row_end) = span_in(data.inner, row.xml);
        body.push_str(&data.inner[cursor..offset]);
        while let Some((_, text)) = pending.next_if(|(index, _)| *index < indexes[slot]) {
            body.push_str(&text);
        }
        body.push_str(existing[slot].as_deref().unwrap_or(row.xml));
        cursor = row_end;
    }
    body.push_str(&data.inner[cursor..]);
    for (_, text) in pending {
        body.push_str(&text);
    }
    if data.xml.ends_with("/>") && body.is_empty() {
        return Ok(xml.to_owned());
    }
    let open_end = data
        .xml
        .find('>')
        .ok_or("Worksheet has no sheetData element.")?
        + 1;
    let open = open_non_empty(&data.xml[..open_end]);
    Ok(splice_slice(
        xml,
        data.xml,
        &format!("{open}{body}</sheetData>"),
    ))
}

fn sequential_row_attributes(xml: &str, ops: &[&Value]) -> Result<String, String> {
    let mut result = xml.to_owned();
    for op in ops {
        result = apply_row_attributes(&result, op)?;
    }
    Ok(result)
}

pub(super) fn apply_row_attributes(xml: &str, op: &Value) -> Result<String, String> {
    let start = coordinate(op, "start")?;
    let end = coordinate(op, "end")?.min(1_048_575);
    if start > end {
        return Ok(xml.to_owned());
    }
    let sets = op_sets_attrs(op, false);
    let data = sheet_data_el(xml)?.ok_or("Worksheet has no sheetData element.")?;
    let rows = children(data.inner);
    let row_index = |xml: &str| {
        attr(xml, "r")
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
    };
    let seen: HashSet<_> = rows
        .iter()
        .filter(|r| r.name == "row")
        .filter_map(|r| row_index(r.xml).filter(|i| (start..=end).contains(i)))
        .collect();
    let mut missing = (start..=end)
        .filter(|i| sets && !seen.contains(i))
        .peekable();
    let mut body = String::new();
    let mut cursor = 0;
    for row in rows.into_iter().filter(|r| r.name == "row") {
        let (offset, row_end) = span_in(data.inner, row.xml);
        body.push_str(&data.inner[cursor..offset]);
        let index = row_index(row.xml);
        while let Some(next) = missing.next_if(|c| index.is_some_and(|v| *c < v)) {
            body.push_str(&patch_row_attributes(
                &format!("<row r=\"{}\"/>", next + 1),
                op,
            )?);
        }
        body.push_str(&if index.is_some_and(|i| (start..=end).contains(&i)) {
            patch_row_attributes(row.xml, op)?
        } else {
            row.xml.to_owned()
        });
        cursor = row_end;
    }
    body.push_str(&data.inner[cursor..]);
    for next in missing {
        body.push_str(&patch_row_attributes(
            &format!("<row r=\"{}\"/>", next + 1),
            op,
        )?);
    }
    if data.xml.ends_with("/>") && body.is_empty() {
        return Ok(xml.to_owned());
    }
    let open_end = data
        .xml
        .find('>')
        .ok_or("Worksheet has no sheetData element.")?
        + 1;
    let open = open_non_empty(&data.xml[..open_end]);
    Ok(splice_slice(
        xml,
        data.xml,
        &format!("{open}{body}</sheetData>"),
    ))
}

#[derive(Clone)]
struct ColDefinition {
    min: i64,
    max: i64,
    attrs: Vec<(String, String)>,
}
fn patch_col_attrs(
    attrs: &mut Vec<(String, String)>,
    op: &Value,
    stylesheet: &mut Option<&mut StylesheetEditor>,
) -> Result<(), String> {
    if let Some(style) = op.get("style") {
        let editor = stylesheet
            .as_deref_mut()
            .ok_or("Column style edit has no stylesheet.")?;
        let base = attrs
            .iter()
            .find(|(n, _)| n == "style")
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        set_kv_attr(
            attrs,
            "style",
            Some(editor.resolve_style(base, style)?.to_string()),
        );
    } else if let Some(size) = op.get("size") {
        for name in ["width", "customWidth", "bestFit"] {
            set_kv_attr(attrs, name, None);
        }
        if !size.is_null() {
            let value = size.as_f64().ok_or("Invalid column width.")?;
            set_kv_attr(attrs, "width", Some(jscompat::number_to_string(value)));
            set_kv_attr(attrs, "customWidth", Some("1".into()));
        }
    } else if let Some(level) = op.get("level") {
        let level = level.as_u64().ok_or("Invalid column outline level.")?;
        set_kv_attr(
            attrs,
            "outlineLevel",
            (level > 0).then(|| level.to_string()),
        );
        if let Some(collapsed) = op.get("collapsed") {
            set_kv_attr(
                attrs,
                "collapsed",
                (collapsed.as_bool() == Some(true)).then(|| "1".into()),
            );
        }
    } else {
        set_kv_attr(attrs, "hidden", op.is_true("hidden").then(|| "1".into()));
    }
    Ok(())
}

pub(super) fn apply_col_attributes(
    xml: &str,
    op: &Value,
    mut stylesheet: Option<&mut StylesheetEditor>,
) -> Result<String, String> {
    let start = op.req_i64("start", "Invalid column start.")?;
    let end = op.req_i64("end", "Invalid column end.")?;
    let root = root_element(xml, "Worksheet has no sheetData element.")?;
    let root_children = children(root.inner);
    let section = root_children
        .iter()
        .find(|el| el.name == "cols" && !el.xml.ends_with("/>"));
    let re = regex_flags(r#"([\w:]+)=\"([^\"]*)\""#, "g")?;
    let mut existing = Vec::new();
    if let Some(section) = section {
        for el in children(section.inner)
            .into_iter()
            .filter(|el| el.name == "col" && el.xml.ends_with("/>"))
        {
            let mut attrs = Vec::new();
            for hit in re.try_find_iter(el.xml) {
                let hit = hit.map_err(|e| e.to_string())?;
                if let (Some(name), Some(value)) = (hit.get(1), hit.get(2)) {
                    set_kv_attr(&mut attrs, name, Some(value.into()));
                }
            }
            let take = |k| {
                attrs
                    .iter()
                    .find(|(n, _)| n == k)
                    .and_then(|(_, v)| v.parse::<i64>().ok())
            };
            if let (Some(min), Some(max)) = (take("min"), take("max")) {
                set_kv_attr(&mut attrs, "min", None);
                set_kv_attr(&mut attrs, "max", None);
                existing.push(ColDefinition {
                    min: min - 1,
                    max: max - 1,
                    attrs,
                });
            }
        }
    }
    let mut result = Vec::new();
    for col in existing {
        if col.max < start || col.min > end {
            result.push(col);
            continue;
        }
        if col.min < start {
            result.push(ColDefinition {
                min: col.min,
                max: start - 1,
                attrs: col.attrs.clone(),
            });
        }
        let mut middle = col.attrs.clone();
        patch_col_attrs(&mut middle, op, &mut stylesheet)?;
        result.push(ColDefinition {
            min: col.min.max(start),
            max: col.max.min(end),
            attrs: middle,
        });
        if col.max > end {
            result.push(ColDefinition {
                min: end + 1,
                max: col.max,
                attrs: col.attrs,
            });
        }
    }
    if op_sets_attrs(op, true) {
        let mut spans: Vec<_> = result
            .iter()
            .filter(|c| c.max >= start && c.min <= end)
            .map(|c| (c.min, c.max))
            .collect();
        spans.sort_by_key(|(min, _)| *min);
        let (mut cursor, mut gaps) = (start, Vec::new());
        for (min, max) in spans {
            if min > cursor {
                gaps.push((cursor, min - 1));
            }
            cursor = cursor.max(max + 1);
        }
        if cursor <= end {
            gaps.push((cursor, end));
        }
        for (min, max) in gaps {
            let mut attrs = Vec::new();
            patch_col_attrs(&mut attrs, op, &mut stylesheet)?;
            result.push(ColDefinition { min, max, attrs });
        }
    }
    result.retain(|c| !c.attrs.is_empty());
    result.sort_by_key(|c| c.min);
    let mut content = String::new();
    for col in &result {
        content.push_str(&format!(
            "<col min=\"{}\" max=\"{}\"",
            col.min + 1,
            col.max + 1
        ));
        for (name, value) in &col.attrs {
            content.push_str(&format!(" {name}=\"{value}\""));
        }
        content.push_str("/>");
    }
    let new_section = if content.is_empty() {
        String::new()
    } else {
        format!("<cols>{content}</cols>")
    };
    if let Some(section) = section {
        return Ok(splice_slice(xml, section.xml, &new_section));
    }
    if new_section.is_empty() {
        return Ok(xml.to_owned());
    }
    let data = root_children
        .iter()
        .find(|el| el.name == "sheetData")
        .ok_or("Worksheet has no sheetData element.")?;
    Ok(insert_at(xml, span_in(xml, data.xml).0, &new_section))
}

pub(super) fn apply_outline_properties(xml: &str, op: &Value) -> Result<String, String> {
    let below = op.req_bool("summaryBelow", "Invalid outline summaryBelow.")?;
    let right = op.req_bool("summaryRight", "Invalid outline summaryRight.")?;
    let root = root_element(xml, "Worksheet has no root element.")?;
    let sections = children(root.inner);
    let properties = sections.iter().find(|e| e.name == "sheetPr");
    let existing = properties.and_then(|p| {
        children(p.inner)
            .into_iter()
            .find(|e| e.name == "outlinePr")
    });
    let mut element = existing.map_or_else(|| "<outlinePr/>".into(), |e| e.xml.to_owned());
    element = replace_attr_at_end(&element, "summaryBelow", (!below).then_some("0"));
    element = replace_attr_at_end(&element, "summaryRight", (!right).then_some("0"));
    let opening_end = element.find('>').ok_or("Malformed outline properties.")?;
    let attrs = element["<outlinePr".len()..opening_end]
        .trim_end_matches('/')
        .trim();
    let element = if attrs.is_empty() {
        String::new()
    } else {
        format!("<outlinePr {attrs}/>")
    };
    let Some(properties) = properties else {
        if element.is_empty() {
            return Ok(xml.to_owned());
        }
        return Ok(insert_at(
            xml,
            span_in(xml, root.inner).0,
            &format!("<sheetPr>{element}</sheetPr>"),
        ));
    };
    let replacement = if let Some(existing) = existing {
        splice_slice(properties.xml, existing.xml, &element)
    } else if element.is_empty() {
        properties.xml.to_owned()
    } else if let Some(page) = (!properties.xml.ends_with("/>"))
        .then(|| {
            children(properties.inner)
                .into_iter()
                .find(|e| e.name == "pageSetUpPr")
        })
        .flatten()
    {
        insert_at(
            properties.xml,
            span_in(properties.xml, page.xml).0,
            &element,
        )
    } else {
        append_child(properties.xml, *properties, &element)
    };
    let replacement = if replacement == "<sheetPr></sheetPr>" {
        ""
    } else {
        replacement.as_str()
    };
    Ok(splice_slice(xml, properties.xml, replacement))
}

pub(super) fn sync_outline_levels(xml: &str) -> Result<String, String> {
    let elements = all_nodes(xml);
    let (mut max_row, mut max_col) = (0u64, 0u64);
    for element in &elements {
        let level = attr(element.xml, "outlineLevel")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        if element.name == "row" {
            max_row = max_row.max(level);
        } else if element.name == "col" {
            max_col = max_col.max(level);
        }
    }
    let apply_levels = |base: &str| {
        let s = replace_attr_at_end(
            base,
            "outlineLevelRow",
            (max_row > 0).then(|| max_row.to_string()).as_deref(),
        );
        replace_attr_at_end(
            &s,
            "outlineLevelCol",
            (max_col > 0).then(|| max_col.to_string()).as_deref(),
        )
    };
    if let Some(format) = elements.iter().find(|e| e.name == "sheetFormatPr") {
        return Ok(splice_slice(xml, format.xml, &apply_levels(format.xml)));
    }
    if max_row == 0 && max_col == 0 {
        return Ok(xml.to_owned());
    }
    let Some(anchor) = elements
        .iter()
        .find(|e| e.name == "cols" || e.name == "sheetData")
    else {
        return Ok(xml.to_owned());
    };
    Ok(insert_at(
        xml,
        span_in(xml, anchor.xml).0,
        &apply_levels("<sheetFormatPr defaultRowHeight=\"15\"/>"),
    ))
}

fn rewrite_merge_section(
    xml: &str,
    section: Element<'_>,
    inner: &str,
    count: usize,
) -> Result<String, String> {
    let open_end = section
        .xml
        .find('>')
        .ok_or("Malformed mergeCells element.")?
        + 1;
    let mut open = section.xml[..open_end].to_owned();
    if let Some(old) = attr(&open, "count") {
        open = open.replacen(
            &format!("count=\"{old}\""),
            &format!("count=\"{count}\""),
            1,
        );
    }
    Ok(splice_slice(
        xml,
        section.xml,
        &format!("{open}{inner}</mergeCells>"),
    ))
}

pub(super) fn apply_merge(xml: &str, op: &Value) -> Result<String, String> {
    let range = op.get("range").ok_or("Merge operation has no range.")?;
    let from = address(
        coordinate(range, "startRow")? + 1,
        coordinate(range, "startColumn")?,
    );
    let to = address(
        coordinate(range, "endRow")? + 1,
        coordinate(range, "endColumn")?,
    );
    let reference = format!("{from}:{to}");
    let kind = op.req_str("kind", "Merge operation has no kind.")?;
    let root = root_element(xml, "Worksheet has no sheetData element.")?;
    let root_children = children(root.inner);
    let section = root_children.iter().find(|c| c.name == "mergeCells");
    if kind == "unmerge-cells" {
        let Some(&section) = section else {
            return Ok(xml.to_owned());
        };
        let (mut result_inner, mut cursor, mut removed, mut count) = (String::new(), 0, false, 0);
        for merge in children(section.inner) {
            let (at, end) = span_in(section.inner, merge.xml);
            result_inner.push_str(&section.inner[cursor..at]);
            if !removed
                && merge.name == "mergeCell"
                && attr(merge.xml, "ref") == Some(reference.as_str())
            {
                removed = true;
            } else {
                count += usize::from(merge.name == "mergeCell");
                result_inner.push_str(merge.xml);
            }
            cursor = end;
        }
        result_inner.push_str(&section.inner[cursor..]);
        if count == 0 {
            return Ok(splice_slice(xml, section.xml, ""));
        }
        return rewrite_merge_section(xml, section, &result_inner, count);
    }
    if kind != "merge-cells" {
        return Err("Invalid merge operation.".into());
    }
    let new_merge = format!("<mergeCell ref=\"{reference}\"/>");
    if let Some(&section) = section.filter(|s| !s.xml.ends_with("/>")) {
        let count = children(section.inner)
            .iter()
            .filter(|e| e.name == "mergeCell")
            .count()
            + 1;
        return rewrite_merge_section(
            xml,
            section,
            &format!("{}{new_merge}", section.inner),
            count,
        );
    }
    let anchor = root_children
        .iter()
        .find(|c| c.name == "autoFilter")
        .or_else(|| root_children.iter().find(|c| c.name == "sheetData"))
        .ok_or("Worksheet has no sheetData element.")?;
    Ok(insert_at(
        xml,
        span_in(xml, anchor.xml).1,
        &format!("<mergeCells count=\"1\">{new_merge}</mergeCells>"),
    ))
}

fn shift_vml_values(values: &mut [f64], axis: Axis, shift: Shift) -> Result<(), String> {
    let first = if axis == Axis::Row { 2 } else { 0 };
    let second = first + 4;
    let num = |n: i64| {
        i32::try_from(n)
            .map(f64::from)
            .map_err(|_| "Structural coordinate is too large.".to_owned())
    };
    match shift {
        Shift::Swap {
            first: a,
            second: b,
        } => {
            let (start, end) = (values[first], values[second]);
            let (a0, a1, b0, b1) = (num(a.start)?, num(a.end)?, num(b.start)?, num(b.end)?);
            if end < a0 || start > b1 || (start <= a0 && end >= b1) {
                return Ok(());
            }
            let delta = if start >= a0 && end <= a1 {
                b1 - b0 + 1.0
            } else if start >= b0 && end <= b1 {
                -(a1 - a0 + 1.0)
            } else {
                return Err(
                    "A range partially overlaps the moved rows — the move cannot be saved.".into(),
                );
            };
            values[first] += delta;
            values[second] += delta;
        }
        Shift::Insert { boundary, count } => {
            let (boundary, count) = (num(boundary)?, num(count)?);
            for at in [first, second] {
                if values[at] >= boundary {
                    values[at] += count;
                }
            }
        }
        Shift::Delete { deleted } => {
            let (start, end) = (num(deleted.start)?, num(deleted.end)?);
            for at in [first, second] {
                if values[at] > end {
                    values[at] -= end - start + 1.0;
                } else if values[at] >= start {
                    values[at] = start;
                    values[at + 1] = 0.0;
                }
            }
        }
    }
    Ok(())
}
pub(super) fn shift_vml_object_anchors(xml: &str, ops: &[Value]) -> Result<String, String> {
    if !xml.contains("ObjectType=\"Pict\"") {
        return Ok(xml.to_owned());
    }
    let mut changes = Vec::new();
    for shape in all_nodes(xml).into_iter().filter(|e| e.name == "v:shape") {
        let shape_children = all_nodes(shape.inner);
        if !shape_children
            .iter()
            .any(|e| e.name == "x:ClientData" && attr(e.xml, "ObjectType") == Some("Pict"))
        {
            continue;
        }
        let Some(anchor) = shape_children.iter().find(|e| e.name == "x:Anchor") else {
            continue;
        };
        let mut values: Vec<_> = anchor.inner.split(',').map(jscompat::to_number).collect();
        if values.len() != 8 || values.iter().any(|n| !n.is_finite()) {
            continue;
        }
        for op in ops {
            if let Some((axis, shift)) = parse_shift(op)? {
                shift_vml_values(&mut values, axis, shift)?;
            }
        }
        let replacement = values
            .into_iter()
            .map(jscompat::number_to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let (a, b) = span_in(xml, anchor.inner);
        changes.push((a, b, replacement));
    }
    Ok(apply_patches(xml, changes))
}

pub(super) struct PendingTableSync {
    sheet_name: String,
    part_path: String,
    insertions: Vec<super::tables::TableColumnInsertion>,
}

fn structural_sheet(
    xml: &str,
    sheet: &str,
    ops: &[Value],
    mut stylesheet: Option<&mut StylesheetEditor>,
) -> Result<String, String> {
    if ops.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut xml = super::cells::infer_addresses(&super::normalize::canonical_xml_spelling(xml)?)?;
    let mut outline = false;
    let is_row_attribute = |op: &Value| {
        matches!(
            op.str_f("kind"),
            Some("set-row-size" | "set-rows-hidden" | "set-rows-outline")
        )
    };
    let mut at = 0;
    while at < ops.len() {
        let op = &ops[at];
        let kind = op.req_str("kind", "Structural operation has no kind.")?;
        at += 1;
        match kind {
            "set-row-size" | "set-rows-hidden" | "set-rows-outline" => {
                // the run of row attribute ops starting here, written in one pass
                let mut run = vec![op];
                while let Some(next) = ops.get(at).filter(|next| is_row_attribute(next)) {
                    run.push(next);
                    at += 1;
                }
                outline |= run
                    .iter()
                    .any(|op| op.str_f("kind") == Some("set-rows-outline"));
                xml = apply_row_attribute_run(&xml, &run)?;
            }
            "set-col-size" | "set-cols-hidden" | "set-cols-outline" | "set-col-style" => {
                outline |= kind == "set-cols-outline";
                xml = apply_col_attributes(&xml, op, stylesheet.as_deref_mut())?;
            }
            "set-outline-pr" => xml = apply_outline_properties(&xml, op)?,
            "merge-cells" | "unmerge-cells" => xml = apply_merge(&xml, op)?,
            "insert-rows" | "remove-rows" | "move-rows" | "insert-cols" | "remove-cols" => {
                let (axis, shift) = parse_shift(op)?.ok_or("Invalid structural shift.")?;
                xml = materialize_broken_shared_formulas(&xml, sheet, shift, axis, true)?;
                xml = shift_sheet_positions(&xml, shift, axis)?;
                xml = shift_sheet_formulas(&xml, sheet, shift, axis)?;
                xml = shift_ranged_features(&xml, shift, axis)?;
                if axis == Axis::Column {
                    xml = shift_column_definitions(&xml, shift)?;
                }
            }
            _ => return Err(format!("Invalid structural operation: {kind}.")),
        }
    }
    if outline {
        xml = sync_outline_levels(&xml)?;
    }
    shift_ole_anchors(&xml, ops)
}

fn shifting(ops: &[Value]) -> bool {
    ops.iter()
        .any(|op| op.get("index").is_some() || op.get("range").is_some())
}

/// SpreadsheetML in the transitional format and in the strict one.
const SPREADSHEET_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "http://purl.oclc.org/ooxml/spreadsheetml/main",
];

/// Shifts the drawing, table and (with OLE objects) legacy VML parts the
/// worksheet anchors. A reference that reaches no part (no rels part, no
/// relationship for the id, or a package path the package lacks) has nothing
/// to shift: it is left as it is and the rest still shifts. A rels part that
/// is not well-formed, a target that is not a package path, and a part too
/// large to rewrite stop the save.
fn shift_anchored_parts(
    pkg: &mut PackageEditor<'_>,
    sheet_path: &str,
    sheet_xml: &str,
    sheet_name: &str,
    ops: &[Value],
    touched: &mut HashSet<String>,
    pending: &mut Vec<PendingTableSync>,
) -> Result<(), String> {
    if !shifting(ops) {
        return Ok(());
    }
    let elements: Vec<_> = super::scoped_xml::elements(sheet_xml, false, &|local| {
        matches!(
            local,
            "drawing" | "tablePart" | "legacyDrawing" | "oleObjects"
        )
    })?
    .into_iter()
    .filter(|el| {
        el.namespace
            .as_deref()
            .is_none_or(|ns| SPREADSHEET_NAMESPACES.contains(&ns))
    })
    .collect();
    let ids = |local: &str| -> Vec<String> {
        elements
            .iter()
            .filter(|el| el.local == local)
            .filter_map(|el| el.relationship_id.clone())
            .filter(|id| !id.is_empty())
            .collect()
    };
    let mut parts: Vec<_> = ids("drawing")
        .into_iter()
        .take(1)
        .map(|id| (id, "drawing"))
        .chain(ids("tablePart").into_iter().map(|id| (id, "table")))
        .collect();
    if elements.iter().any(|el| el.local == "oleObjects")
        && let Some(id) = ids("legacyDrawing").into_iter().next()
    {
        parts.push((id, "vml"));
    }
    if parts.is_empty() {
        return Ok(());
    }
    let rels_file = rels_path(sheet_path);
    let Some(rels) = pkg.read_optional(&rels_file)? else {
        return Ok(());
    };
    let relationships = super::scoped_xml::elements(&rels, true, &|local| {
        matches!(local, "Relationships" | "Relationship")
    })
    .map_err(|error| {
        format!("{rels_file} {error}, so its sheet's rows and columns cannot move.")
    })?;
    if relationships.first().map(|el| el.local.as_str()) != Some("Relationships") {
        return Err(format!(
            "{rels_file} is not a relationships part, so its sheet's rows and columns cannot move."
        ));
    }
    let records: Vec<_> = relationships
        .iter()
        .filter(|r| r.local == "Relationship")
        .collect();
    if records
        .iter()
        .any(|r| r.attribute("Id").is_none() || r.attribute("Target").is_none())
    {
        return Err(format!(
            "{rels_file} has a relationship without its Id or Target, so its sheet's rows and columns cannot move."
        ));
    }
    for (id, kind) in parts {
        let Some(target) = records
            .iter()
            .find(|r| r.attribute("Id") == Some(id.as_str()))
            .and_then(|r| r.attribute("Target"))
        else {
            continue;
        };
        let candidates = super::state::resolve_part_name_targets(sheet_path, target)
            .map_err(|error| format!("{rels_file}: {error}"))?;
        let mut found = None;
        for candidate in candidates {
            if pkg.has(&candidate)? {
                found = Some(candidate);
                break;
            }
        }
        let Some(path) = found else {
            continue;
        };
        if !pkg.can_patch(&path)? {
            return Err(format!(
                "{path} is too large to rewrite — rows/columns cannot shift here."
            ));
        }
        let xml = pkg.read_text(&path)?;
        let shifted = match kind {
            "drawing" => shift_drawing_anchors(&xml, ops)?,
            "vml" => shift_vml_object_anchors(&xml, ops)?,
            "table" => {
                let (shifted, insertions) = super::tables::shift_table_part(&xml, ops)?;
                if !insertions.is_empty() {
                    pending.push(PendingTableSync {
                        sheet_name: sheet_name.into(),
                        part_path: path.clone(),
                        insertions,
                    });
                }
                shifted
            }
            _ => unreachable!(),
        };
        pkg.write_if_changed(&path, &xml, shifted, touched)?;
    }
    Ok(())
}

pub(super) fn apply(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    resolved: &Value,
    mut stylesheet: Option<&mut StylesheetEditor>,
    touched: &mut HashSet<String>,
) -> Result<Vec<PendingTableSync>, String> {
    let mut pending = Vec::new();
    let Some(groups) = resolved.arr_f("structuralOps") else {
        return Ok(pending);
    };
    let pivot_paths = if groups.iter().any(|g| g.arr_f("ops").is_some_and(shifting)) {
        pkg.xml_parts_in("xl/pivotCache/")?
            .into_iter()
            .filter(|p| p.starts_with("xl/pivotCache/pivotCacheDefinition"))
            .collect()
    } else {
        Vec::new()
    };
    for group in groups {
        let name = group.req_str("sheetName", "Structural operation has no sheetName.")?;
        let ops = group.req_arr("ops", "Structural operation has no ops.")?;
        if ops.is_empty() {
            continue;
        }
        if shifting(ops) {
            for path in &pivot_paths {
                if pivot_sources_sheet(&pkg.read_text(path)?, name) {
                    return Err(format!(
                        "A pivot table reads its source data from \"{name}\" — row/column changes there cannot be saved."
                    ));
                }
            }
        }
        let sheet = state
            .worksheet_mut(name)
            .ok_or_else(|| format!("Sheet \"{name}\" was not loaded."))?;
        let path = sheet.path.clone();
        sheet.xml = Arc::new(structural_sheet(
            &sheet.xml,
            name,
            ops,
            stylesheet.as_deref_mut(),
        )?);
        shift_anchored_parts(pkg, &path, &sheet.xml, name, ops, touched, &mut pending)?;
        let shifts: Vec<_> = ops
            .iter()
            .filter_map(|op| parse_shift(op).transpose())
            .collect::<Result<_, _>>()?;
        for other_path in pkg.paths()? {
            let chart = other_path.starts_with("xl/charts/") && other_path.ends_with(".xml");
            let other_sheet = other_path.starts_with("xl/worksheets/")
                && other_path.ends_with(".xml")
                && other_path != path;
            if !chart && !other_sheet {
                continue;
            }
            let index = state.worksheets.iter().position(|e| e.path == other_path);
            if index.is_none() && !pkg.can_patch(&other_path)? {
                if pkg.contains_text(&other_path, name)? {
                    return Err(format!(
                        "{other_path} references \"{name}\" but is too large to rewrite — this structural change cannot be saved."
                    ));
                }
                continue;
            }
            let original = match index {
                Some(i) => state.worksheets[i].xml.clone(),
                None => pkg.read_text(&other_path)?,
            };
            let mut shifted = original.to_string();
            for &(axis, shift) in &shifts {
                if !chart {
                    shifted =
                        materialize_broken_shared_formulas(&shifted, name, shift, axis, false)?;
                }
                let part = if chart {
                    FormulaPart::Chart
                } else {
                    FormulaPart::Worksheet
                };
                shifted = shift_qualified_formulas(&shifted, name, shift, axis, part)?;
            }
            if let Some(i) = index {
                if shifted != *original {
                    state.worksheets[i].xml = Arc::new(shifted);
                }
            } else {
                pkg.write_if_changed(&other_path, &original, shifted, touched)?;
            }
        }
        let mut workbook = state.workbook_xml.to_string();
        for &(axis, shift) in &shifts {
            workbook =
                shift_qualified_formulas(&workbook, name, shift, axis, FormulaPart::Workbook)?;
        }
        if workbook != *state.workbook_xml {
            state.workbook_xml = Arc::new(workbook);
            pkg.write_shared("xl/workbook.xml", state.workbook_xml.clone())?;
            touched.insert("xl/workbook.xml".into());
        }
    }
    Ok(pending)
}

pub(super) fn decode_cell_text(raw: &str) -> String {
    let xml = decode_xml(raw).replace("\r\n", "\n").replace('\r', "\n");
    decode_xlsx_escapes(&xml)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

fn join_text(nodes: &[Element<'_>]) -> String {
    nodes
        .iter()
        .filter(|n| n.name == "t" && !n.xml.ends_with("/>"))
        .map(|n| decode_cell_text(n.inner))
        .collect()
}

fn shared_strings(xml: &str) -> Vec<String> {
    all_nodes(xml)
        .into_iter()
        .filter(|n| n.name == "si")
        .map(|item| join_text(&all_nodes(item.inner)))
        .collect()
}
enum Header {
    Blank,
    Opaque,
    Text { text: String, plain: bool },
}
fn header_value(xml: &str, address: &str, strings: &[String]) -> Header {
    let Some(cell) = all_nodes(xml)
        .into_iter()
        .find(|n| n.name == "c" && attr(n.xml, "r") == Some(address))
    else {
        return Header::Blank;
    };
    let content = all_nodes(cell.inner);
    let kind = attr(cell.xml, "t");
    if content.iter().any(|n| n.name == "f") || kind == Some("e") {
        return Header::Opaque;
    }
    let text_or_blank = |text: String, plain: bool| {
        if text.is_empty() {
            Header::Blank
        } else {
            Header::Text { text, plain }
        }
    };
    if kind == Some("inlineStr") {
        return text_or_blank(join_text(&content), true);
    }
    let Some(raw) = content
        .iter()
        .find(|n| n.name == "v" && !n.xml.ends_with("/>"))
        .map(|n| n.inner)
    else {
        return Header::Blank;
    };
    match kind {
        Some("s") => text_or_blank(
            raw.parse::<usize>()
                .ok()
                .and_then(|i| strings.get(i))
                .cloned()
                .unwrap_or_default(),
            true,
        ),
        Some("b") => Header::Text {
            text: if raw == "1" { "TRUE" } else { "FALSE" }.into(),
            plain: false,
        },
        Some("str") => text_or_blank(decode_cell_text(raw), true),
        _ => text_or_blank(decode_xml(raw), false),
    }
}
fn write_header(xml: &str, row: usize, column: usize, text: &str) -> Result<String, String> {
    let addr = address(row + 1, column);
    let nodes = all_nodes(xml);
    let existing = nodes
        .iter()
        .find(|n| n.name == "c" && attr(n.xml, "r") == Some(addr.as_str()));
    let style = existing.and_then(|c| attr(c.xml, "s"));
    let replacement = serialize_styled_cell(
        &addr,
        &serde_json::json!({"value": text}),
        style,
        None,
        None,
    )?;
    if let Some(cell) = existing {
        return Ok(splice_slice(xml, cell.xml, &replacement));
    }
    if let Some(&target_row) = nodes.iter().find(|n| {
        n.name == "row" && attr(n.xml, "r").and_then(|v| v.parse::<usize>().ok()) == Some(row + 1)
    }) {
        if target_row.xml.ends_with("/>") {
            return Ok(append_child(xml, target_row, &replacement));
        }
        let col_num = i64::try_from(column).map_err(|_| "Invalid table header column.")?;
        let insert = children(target_row.inner)
            .iter()
            .find(|c| {
                c.name == "c"
                    && attr(c.xml, "r")
                        .and_then(parse_cell)
                        .is_some_and(|coord| coord.column > col_num)
            })
            .map(|c| span_in(xml, c.xml).0)
            .unwrap_or(span_in(xml, target_row.inner).1);
        return Ok(insert_at(xml, insert, &replacement));
    }
    let &data = nodes
        .iter()
        .find(|n| n.name == "sheetData")
        .ok_or("Worksheet has no sheetData element.")?;
    Ok(append_child(
        xml,
        data,
        &format!("<row r=\"{}\">{replacement}</row>", row + 1),
    ))
}
fn rename_table_column(xml: &str, id: u64, name: &str) -> String {
    if let Some(col) = all_nodes(xml).into_iter().find(|n| {
        n.name == "tableColumn" && attr(n.xml, "id").and_then(|s| s.parse::<u64>().ok()) == Some(id)
    }) && attr(col.xml, "name").is_some()
    {
        return splice_slice(xml, col.xml, &set_attribute(col.xml, "name", Some(name)));
    }
    xml.to_owned()
}

pub(super) fn sync_tables(
    pkg: &mut PackageEditor<'_>,
    state: &mut PlannerState,
    pending: Vec<PendingTableSync>,
    touched: &mut HashSet<String>,
) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let strings = pkg
        .read_optional("xl/sharedStrings.xml")?
        .map(|s| shared_strings(&s))
        .unwrap_or_default();
    for sync in pending {
        let Some(sheet) = state.worksheet_mut(&sync.sheet_name) else {
            continue;
        };
        let mut worksheet = sheet.xml.to_string();
        let mut table = pkg.read_text(&sync.part_path)?.to_string();
        let mut names: HashSet<String> = all_nodes(&table)
            .into_iter()
            .filter(|n| n.name == "tableColumn")
            .filter_map(|n| attr(n.xml, "name"))
            .map(|n| decode_xml(n).to_lowercase())
            .collect();
        for insertion in sync.insertions {
            let Some(row) = insertion.header_row else {
                continue;
            };
            let row = usize::try_from(row).map_err(|_| "Invalid table header row.")?;
            for column in insertion.columns {
                let index =
                    usize::try_from(column.column).map_err(|_| "Invalid table header column.")?;
                let addr = address(row + 1, index);
                match header_value(&worksheet, &addr, &strings) {
                    Header::Blank => {
                        worksheet = write_header(&worksheet, row, index, &column.name)?
                    }
                    Header::Opaque => {}
                    Header::Text { text, plain } => {
                        let available = |c: &str| {
                            c.to_lowercase() == column.name.to_lowercase()
                                || !names.contains(&c.to_lowercase())
                        };
                        let mut unique = text.clone();
                        if !available(&unique) {
                            let mut suffix = 2usize;
                            while {
                                unique = format!("{text}{suffix}");
                                !available(&unique)
                            } {
                                suffix += 1;
                            }
                        }
                        if !plain && unique != text {
                            continue;
                        }
                        if unique.to_lowercase() != column.name.to_lowercase() {
                            names.remove(&column.name.to_lowercase());
                            names.insert(unique.to_lowercase());
                            table = rename_table_column(&table, column.id, &unique);
                        }
                        if plain && unique != text {
                            worksheet = write_header(&worksheet, row, index, &unique)?;
                        }
                    }
                }
            }
        }
        sheet.xml = Arc::new(worksheet);
        pkg.write_touched(&sync.part_path, table, touched)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random source so a failure reproduces.
    fn random(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
            state as f64 / 2_147_483_648.0
        }
    }

    #[test]
    fn a_run_of_row_attribute_ops_writes_what_they_write_one_at_a_time() {
        for seed in 1..=300 {
            let mut next = random(seed);
            let mut rows = String::new();
            for row in 1..=30 {
                if next() < 0.4 {
                    continue;
                }
                let mut attrs = String::new();
                if next() < 0.4 {
                    attrs.push_str(&format!(" ht=\"{}\"", 15 + (next() * 10.0) as u32));
                }
                if next() < 0.2 {
                    attrs.push_str(" hidden=\"1\"");
                }
                if next() < 0.2 {
                    attrs.push_str(&format!(" outlineLevel=\"{}\"", 1 + (next() * 3.0) as u32));
                }
                if next() < 0.3 {
                    rows.push_str(&format!("<row r=\"{row}\"{attrs}/>"));
                } else {
                    rows.push_str(&format!(
                        "<row r=\"{row}\"{attrs}><c r=\"A{row}\"><v>{row}</v></c></row>"
                    ));
                }
                if next() < 0.2 {
                    rows.push('\n');
                }
            }
            let xml = format!("<worksheet><sheetData>{rows}</sheetData></worksheet>");
            let ops: Vec<Value> = (0..1 + (next() * 12.0) as usize)
                .map(|_| {
                    let start = (next() * 30.0) as u64;
                    let end = (start + (next() * 6.0) as u64).min(35);
                    let pick = next();
                    if pick < 0.45 {
                        let size = if next() < 0.25 {
                            Value::Null
                        } else {
                            serde_json::json!(12 + (next() * 20.0) as u64)
                        };
                        serde_json::json!({"kind":"set-row-size","start":start,"end":end,"size":size})
                    } else if pick < 0.75 {
                        serde_json::json!({"kind":"set-rows-hidden","start":start,"end":end,"hidden":next() < 0.6})
                    } else {
                        serde_json::json!({"kind":"set-rows-outline","start":start,"end":end,"level":(next() * 4.0) as u64})
                    }
                })
                .collect();
            let run: Vec<&Value> = ops.iter().collect();
            assert_eq!(
                apply_row_attribute_run(&xml, &run).unwrap(),
                sequential_row_attributes(&xml, &run).unwrap(),
                "seed {seed}"
            );
        }
    }

    #[test]
    fn rows_out_of_order_are_written_one_op_at_a_time() {
        let xml = r#"<worksheet><sheetData><row r="3"/><row r="1"/></sheetData></worksheet>"#;
        let ops = [
            serde_json::json!({"kind":"set-row-size","start":1,"end":1,"size":20}),
            serde_json::json!({"kind":"set-rows-hidden","start":0,"end":2,"hidden":true}),
        ];
        let run: Vec<&Value> = ops.iter().collect();
        assert_eq!(
            apply_row_attribute_run(xml, &run).unwrap(),
            sequential_row_attributes(xml, &run).unwrap()
        );
    }

    #[test]
    fn cross_sheet_shift_leaves_a_hyperlink_it_does_not_move_byte_for_byte() {
        let xml = r#"<worksheet><hyperlinks><hyperlink ref="A2" location="Data!$A$5" display="go"/><hyperlink ref="A3" location="'Re&quot;port'!$A$5" display="stay"/></hyperlinks></worksheet>"#;
        let shifted = shift_qualified_formulas(
            xml,
            "Data",
            Shift::Insert {
                boundary: 0,
                count: 1,
            },
            Axis::Row,
            FormulaPart::Worksheet,
        )
        .unwrap();
        assert!(shifted.contains(r#"location="Data!$A$6""#), "{shifted}");
        assert!(
            shifted
                .contains(r#"<hyperlink ref="A3" location="'Re&quot;port'!$A$5" display="stay"/>"#),
            "{shifted}"
        );
    }

    #[test]
    fn deletion_shrinks_or_removes_ranges() {
        let shift = Shift::Delete {
            deleted: Span { start: 2, end: 4 },
        };
        assert_eq!(
            move_range(Span { start: 1, end: 7 }, shift).unwrap(),
            Some(Span { start: 1, end: 4 })
        );
        assert_eq!(move_range(Span { start: 2, end: 4 }, shift).unwrap(), None);
        assert_eq!(move_position(6, shift), Some(3));
    }

    #[test]
    fn moved_blocks_reject_torn_ranges() {
        let shift = Shift::Swap {
            first: Span { start: 1, end: 2 },
            second: Span { start: 3, end: 5 },
        };
        assert_eq!(
            move_range(Span { start: 1, end: 2 }, shift).unwrap(),
            Some(Span { start: 4, end: 5 })
        );
        assert!(move_range(Span { start: 2, end: 3 }, shift).is_err());
    }
    #[test]
    fn shifts_formula_ranges_but_not_other_sheets_or_literals() {
        let shift = Shift::Insert {
            boundary: 1,
            count: 2,
        };
        let result = shift_formula_text(
            "SUM(Data!$A$1:A3)+Other!A2+\"A2\"",
            "Data",
            shift,
            Axis::Row,
            true,
        )
        .unwrap();
        assert_eq!(result, "SUM(Data!$A$1:A5)+Other!A2+\"A2\"");
        assert!(
            shift_formula_text(
                "A3",
                "Data",
                Shift::Delete {
                    deleted: Span { start: 2, end: 2 }
                },
                Axis::Row,
                false
            )
            .is_err()
        );
    }
    #[test]
    fn insertion_and_move_keep_cells_with_their_rows() {
        let xml = "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row><row r=\"2\"><c r=\"B2\"><v>2</v></c></row></sheetData></worksheet>";
        let inserted = shift_sheet_positions(
            xml,
            Shift::Insert {
                boundary: 1,
                count: 2,
            },
            Axis::Row,
        )
        .unwrap();
        assert!(inserted.contains("<row r=\"4\"><c r=\"B4\"><v>2</v></c></row>"));
        let moved = shift_sheet_positions(
            xml,
            Shift::Swap {
                first: Span { start: 0, end: 0 },
                second: Span { start: 1, end: 1 },
            },
            Axis::Row,
        )
        .unwrap();
        assert!(moved.contains(
            "<row r=\"1\"><c r=\"B1\"><v>2</v></c></row><row r=\"2\"><c r=\"A2\"><v>1</v></c></row>"
        ));
    }
    #[test]
    fn a_column_style_without_a_stylesheet_is_refused() {
        // a save hands the stylesheet in (creating one when the workbook has
        // none); without it the op fails closed instead of writing a style
        // index that resolves to nothing
        let xml = "<worksheet><sheetData/></worksheet>";
        let ops = [
            serde_json::json!({"kind":"set-col-style","start":0,"end":3,"style":{"fontFamily":"Calibri"}}),
        ];
        assert_eq!(
            structural_sheet(xml, "Data", &ops, None).unwrap_err(),
            "Column style edit has no stylesheet."
        );
    }
    #[test]
    fn structural_replay_moves_cells_and_formula_ranges_together() {
        let xml = "<worksheet><dimension ref=\"A1:B2\"/><sheetData><row r=\"1\"><c r=\"A1\"><f>SUM(B1:B2)</f><v>3</v></c></row><row r=\"2\"><c r=\"B2\"><v>2</v></c></row></sheetData><mergeCells count=\"1\"><mergeCell ref=\"A1:A2\"/></mergeCells></worksheet>";
        let ops = [serde_json::json!({"kind":"insert-rows","index":1,"count":2})];
        let result = structural_sheet(xml, "Data", &ops, None).unwrap();
        assert!(result.contains("<f>SUM(B1:B4)</f>"));
        assert!(result.contains("<c r=\"B4\"><v>2</v></c>"));
        assert!(result.contains("<mergeCell ref=\"A1:A4\"/>"));
    }
    use super::super::package::MemSource;

    const DRAWING: &str = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"><xdr:twoCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>6</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to></xdr:twoCellAnchor></xdr:wsDr>"#;
    const TABLE: &str = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="T" displayName="T" ref="A3:B5"><autoFilter ref="A3:B5"/><tableColumns count="2"><tableColumn id="1" name="A"/><tableColumn id="2" name="B"/></tableColumns></table>"#;

    /// A one-sheet package whose worksheet points at a drawing and a table
    /// through `prefix:id`, with `rels` as its relationship part (or none).
    fn package(prefix: &str, rels: Option<&str>) -> MemSource {
        package_with_sheet(
            format!(
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:{prefix}="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData><row r="3"><c r="A3"><v>7</v></c></row></sheetData><drawing {prefix}:id="rId1"/><tableParts count="1"><tablePart {prefix}:id="rId2"/></tableParts></worksheet>"#
            ),
            rels,
        )
    }

    fn package_with_sheet(sheet: String, rels: Option<&str>) -> MemSource {
        let mut entries = vec![
            ("xl/workbook.xml".to_string(), r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_string()),
            ("xl/_rels/workbook.xml.rels".to_string(), r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_string()),
            ("xl/worksheets/sheet1.xml".to_string(), sheet),
            ("xl/drawings/drawing1.xml".to_string(), DRAWING.to_string()),
            ("xl/tables/table1.xml".to_string(), TABLE.to_string()),
        ];
        if let Some(rels) = rels {
            entries.push(("xl/worksheets/_rels/sheet1.xml.rels".into(), rels.into()));
        }
        MemSource::new(entries)
    }

    const BOTH_RELS: &str = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>"#;

    fn run_ops<T>(
        source: &mut MemSource,
        ops: Value,
        read: impl FnOnce(&mut PackageEditor<'_>, &PlannerState, &HashSet<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut pkg = PackageEditor::new(source);
        let mut state = PlannerState::new(&mut pkg)?;
        let request = serde_json::json!({"structuralOps":[{"sheetName":"Data","ops":ops}]});
        state.load_referenced_sheets(&mut pkg, &request)?;
        let mut touched = HashSet::new();
        apply(&mut pkg, &mut state, &request, None, &mut touched)?;
        read(&mut pkg, &state, &touched)
    }

    /// Replays `ops` on sheet "Data" and returns the sheet, drawing and
    /// table parts as the save would write them.
    fn replay(source: &mut MemSource, ops: Value) -> Result<(String, String, String), String> {
        run_ops(source, ops, |pkg, state, _| {
            Ok((
                state.worksheet("Data").unwrap().xml.to_string(),
                pkg.read_text("xl/drawings/drawing1.xml")?.to_string(),
                pkg.read_text("xl/tables/table1.xml")?.to_string(),
            ))
        })
    }

    fn op_rows(kind: &str, index: i64, count: i64) -> Value {
        serde_json::json!([{"kind":kind,"index":index,"count":count}])
    }

    #[test]
    fn inserted_rows_move_drawing_anchors_and_table_ranges() {
        let mut source = package("r", Some(BOTH_RELS));
        let (sheet, drawing, table) = replay(&mut source, op_rows("insert-rows", 1, 2)).unwrap();
        assert!(sheet.contains(r#"<row r="5"><c r="A5"><v>7</v></c></row>"#));
        assert!(drawing.contains("<xdr:row>4</xdr:row>"));
        assert!(drawing.contains("<xdr:row>8</xdr:row>"));
        assert!(table.contains(r#"ref="A5:B7""#));
    }

    #[test]
    fn removed_rows_move_drawing_anchors_and_table_ranges() {
        let mut source = package("r", Some(BOTH_RELS));
        let (sheet, drawing, table) = replay(&mut source, op_rows("remove-rows", 0, 1)).unwrap();
        assert!(sheet.contains(r#"<row r="2"><c r="A2"><v>7</v></c></row>"#));
        assert!(drawing.contains("<xdr:row>1</xdr:row>"));
        assert!(drawing.contains("<xdr:row>5</xdr:row>"));
        assert!(table.contains(r#"ref="A2:B4""#));
    }

    #[test]
    fn missing_sheet_relationships_leave_anchored_references_alone() {
        for ops in [op_rows("insert-rows", 0, 1), op_rows("remove-rows", 0, 1)] {
            let mut source = package("r", None);
            let (sheet, drawing, table) = replay(&mut source, ops).unwrap();
            assert!(sheet.contains(r#"<drawing r:id="rId1"/>"#));
            assert!(sheet.contains(r#"<tablePart r:id="rId2"/>"#));
            assert!(!sheet.contains(r#"<row r="3">"#));
            assert_eq!(drawing, DRAWING);
            assert_eq!(table, TABLE);
        }
    }

    #[test]
    fn dangling_relationship_ids_skip_only_their_part() {
        // rId1 (the drawing) has no relationship; the table still moves.
        let rels = r#"<Relationships><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>"#;
        let mut source = package("r", Some(rels));
        let (sheet, drawing, table) = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap();
        assert!(sheet.contains(r#"<row r="4"><c r="A4"><v>7</v></c></row>"#));
        assert!(sheet.contains(r#"<drawing r:id="rId1"/>"#));
        assert_eq!(drawing, DRAWING);
        assert!(table.contains(r#"ref="A4:B6""#));
    }

    #[test]
    fn relationship_targets_missing_from_the_package_are_skipped() {
        let mut source = package("r", Some(BOTH_RELS));
        source
            .entries
            .retain(|(path, _)| path != "xl/drawings/drawing1.xml");
        run_ops(
            &mut source,
            op_rows("insert-rows", 0, 1),
            |pkg, _, touched| {
                assert!(touched.contains("xl/tables/table1.xml"));
                assert!(!pkg.has("xl/drawings/drawing1.xml")?);
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn relationship_ids_follow_the_bound_namespace_prefix() {
        let mut source = package("rel", Some(BOTH_RELS));
        let (_, drawing, table) = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap();
        assert!(drawing.contains("<xdr:row>3</xdr:row>"));
        assert!(table.contains(r#"ref="A4:B6""#));
    }

    #[test]
    fn relationship_prefixes_bound_on_inner_elements_are_read() {
        // the root binds no relationships prefix; each reference binds its own
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="3"><c r="A3"><v>7</v></c></row></sheetData><drawing xmlns:d="http://schemas.openxmlformats.org/officeDocument/2006/relationships" d:id="rId1"/><tableParts count="1" xmlns:q="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><tablePart q:id="rId2"/></tableParts></worksheet>"#;
        let mut source = package_with_sheet(sheet.into(), Some(BOTH_RELS));
        let (sheet, drawing, table) = replay(&mut source, op_rows("insert-rows", 1, 2)).unwrap();
        assert!(sheet.contains(r#"<row r="5"><c r="A5"><v>7</v></c></row>"#));
        assert!(drawing.contains("<xdr:row>4</xdr:row>"));
        assert!(table.contains(r#"ref="A5:B7""#));
    }

    #[test]
    fn a_prefix_rebound_on_an_inner_element_follows_its_own_binding() {
        // r means relationships at the root but something else under
        // tableParts, where q is the relationships prefix
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData><row r="3"><c r="A3"><v>7</v></c></row></sheetData><drawing r:id="rId1"/><tableParts count="1" xmlns:r="urn:example:other" xmlns:q="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><tablePart r:id="rId1" q:id="rId2"/></tableParts></worksheet>"#;
        let mut source = package_with_sheet(sheet.into(), Some(BOTH_RELS));
        let (_, drawing, table) = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap();
        assert!(drawing.contains("<xdr:row>3</xdr:row>"));
        assert!(table.contains(r#"ref="A4:B6""#));
    }

    #[test]
    fn a_sheet_relationship_part_that_is_not_well_formed_stops_the_save() {
        for rels in [
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/dr"#,
            r#"<Relationships><Relationship Id="rId1" Target="../drawings/drawing1.xml"/>"#,
            r#"<Relationships><Relationship Id="rId1" Target="../drawings/drawing1.xml"></Relationships>"#,
            // the same attribute twice
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml" Target="../drawings/drawing2.xml"/></Relationships>"#,
            // an entity XML does not define
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing&bogus;1.xml"/></Relationships>"#,
            // a relationship without its target, or without its id
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing"/></Relationships>"#,
            r#"<Relationships><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>"#,
            // the same breakage on elements the read does not collect
            &BOTH_RELS.replace("<Relationships>", r#"<Relationships dup="1" dup="2">"#),
            &BOTH_RELS.replace("<Relationships>", r#"<Relationships><Other a="&bogus;"/>"#),
            &BOTH_RELS.replace("<Relationships>", r#"<Relationships><Other a="<"/>"#),
            &BOTH_RELS.replace("<Relationships>", r#"<Relationships><Other a=1/>"#),
        ] {
            let mut source = package("r", Some(rels));
            let error = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap_err();
            assert!(
                error.contains("xl/worksheets/_rels/sheet1.xml.rels"),
                "{error}"
            );
        }
    }

    fn replay_renamed_drawing(entry_name: &str) -> (String, bool) {
        let rels = BOTH_RELS.replace("../drawings/drawing1.xml", "../drawings/a%20b.xml");
        let mut source = package("r", Some(&rels));
        for (path, _) in source.entries.iter_mut() {
            if path == "xl/drawings/drawing1.xml" {
                *path = entry_name.into();
            }
        }
        run_ops(
            &mut source,
            op_rows("insert-rows", 1, 2),
            |pkg, _, touched| {
                Ok((
                    pkg.read_text(entry_name)?.to_string(),
                    touched.contains(entry_name),
                ))
            },
        )
        .unwrap()
    }

    #[test]
    fn a_percent_encoded_part_name_is_found_under_its_encoded_entry() {
        let (drawing, is_touched) = replay_renamed_drawing("xl/drawings/a%20b.xml");
        assert!(drawing.contains("<xdr:row>4</xdr:row>"), "{drawing}");
        assert!(is_touched);
    }

    #[test]
    fn a_percent_encoded_part_name_still_finds_a_decoded_entry() {
        let (drawing, _) = replay_renamed_drawing("xl/drawings/a b.xml");
        assert!(drawing.contains("<xdr:row>4</xdr:row>"));
    }

    #[test]
    fn relationship_targets_that_are_not_package_paths_stop_the_save() {
        for target in [
            "../../../outside.xml",
            "%zz",
            "https://example.com/drawing.xml",
            "C:/drawings/drawing1.xml",
            r"..\drawings\drawing1.xml",
            "../drawings//drawing1.xml",
            "../drawings/drawing1.xml/",
            "../drawings/drawing1.xml.",
            "..%2Fdrawings%2Fdrawing1.xml",
            "../drawings/drawing1.xml#part",
            // a directory, not a part
            "../drawings/drawing1.xml/.",
            "../drawings/drawing1.xml/..",
        ] {
            let rels = BOTH_RELS.replace("../drawings/drawing1.xml", target);
            let mut source = package("r", Some(&rels));
            let error = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap_err();
            assert!(
                error.contains("Invalid OPC relationship target"),
                "{target}: {error}"
            );
        }
    }

    #[test]
    fn oversized_anchored_parts_still_refuse_to_shift() {
        let mut source = package("r", Some(BOTH_RELS));
        source.too_large.push("xl/drawings/drawing1.xml".into());
        let error = replay(&mut source, op_rows("insert-rows", 0, 1)).unwrap_err();
        assert!(error.contains("too large to rewrite"), "{error}");
        assert!(error.contains("cannot shift here"), "{error}");
    }

    #[test]
    fn vml_clamps_deleted_ole_anchor_without_moving_note_shape() {
        let xml = "<xml><v:shape><x:ClientData ObjectType=\"Pict\"><x:Anchor>0, 3, 2, 8, 4, 7, 5, 9</x:Anchor></x:ClientData></v:shape><v:shape><x:ClientData ObjectType=\"Note\"><x:Anchor>0, 3, 2, 8, 4, 7, 5, 9</x:Anchor></x:ClientData></v:shape></xml>";
        let ops = [serde_json::json!({"kind":"remove-rows","index":2,"count":2})];
        let result = shift_vml_object_anchors(xml, &ops).unwrap();
        assert!(result.contains("<x:Anchor>0, 3, 2, 0, 4, 7, 3, 9</x:Anchor>"));
        assert!(result.contains("<x:Anchor>0, 3, 2, 8, 4, 7, 5, 9</x:Anchor>"));
    }
}
