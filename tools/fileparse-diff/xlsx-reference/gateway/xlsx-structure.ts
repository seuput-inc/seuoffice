/// Structural row/column transforms for worksheet XML. Operations replay in
/// order; each rewrites row/cell addresses, same-sheet formula references,
/// merges, and range-scoped features (hyperlinks, autoFilter, data
/// validations, conditional formatting). Anything that cannot be shifted
/// safely throws — the save must fail closed rather than corrupt references.

import type { WorkbookStyleEdit } from '@seuoffice/xlsx-gateway/shared/edit-schemas'

export type StructuralOp =
  | {
      readonly kind: 'insert-rows' | 'remove-rows' | 'insert-cols' | 'remove-cols'
      readonly index: number
      readonly count: number
    }
  /// Whole-row move: rows [index, index+count) relocate to sit before the
  /// pre-move row `before`. A bijection (nothing is deleted), so row
  /// attributes travel with their rows and references never turn into #REF!.
  | {
      readonly kind: 'move-rows'
      readonly index: number
      readonly count: number
      readonly before: number
    }
  | { readonly kind: 'merge-cells' | 'unmerge-cells'; readonly range: CellArea }
  /// size: points for rows, character width for columns; null = sheet default.
  | {
      readonly kind: 'set-row-size' | 'set-col-size'
      readonly start: number
      readonly end: number
      readonly size: number | null
    }
  | {
      readonly kind: 'set-rows-hidden' | 'set-cols-hidden'
      readonly start: number
      readonly end: number
      readonly hidden: boolean
    }
  /// Column default format (Excel select-all/full-column semantics): resolved
  /// against each existing <col>'s style so widths/outline attrs survive.
  | {
      readonly kind: 'set-col-style'
      readonly start: number
      readonly end: number
      readonly style: WorkbookStyleEdit
    }
  /// level: absolute outline level 0-7 (0 removes the attribute); an omitted
  /// collapsed leaves the file's collapsed flag untouched.
  | {
      readonly kind: 'set-rows-outline' | 'set-cols-outline'
      readonly start: number
      readonly end: number
      readonly level: number
      readonly collapsed?: boolean
    }
  /// sheetPr/outlinePr summary placement; true is the schema default and
  /// drops the attribute.
  | {
      readonly kind: 'set-outline-pr'
      readonly summaryBelow: boolean
      readonly summaryRight: boolean
    }

export interface CellArea {
  readonly startRow: number
  readonly endRow: number
  readonly startColumn: number
  readonly endColumn: number
}

export type RowColumnOp = Extract<StructuralOp, { index: number }>

export class StructuralShiftError extends Error {}

export function inferWorksheetAddresses(worksheetXml: string): string {
  const sheetDataOpen = /<sheetData\b[^>]*>/.exec(worksheetXml)
  const closeIndex = worksheetXml.lastIndexOf('</sheetData>')
  if (!sheetDataOpen || closeIndex < sheetDataOpen.index + sheetDataOpen[0].length) {
    return worksheetXml
  }

  const bodyStart = sheetDataOpen.index + sheetDataOpen[0].length
  const body = worksheetXml.slice(bodyStart, closeIndex)
  let currentRow = 0
  let firstRow = true
  let changed = false
  const normalizedBody = body.replace(/<row\b[^>]*?(?:\/>|>[\s\S]*?<\/row>)/g, (rowXml) => {
    const rowOpenEnd = rowXml.indexOf('>')
    if (rowOpenEnd === -1) return rowXml
    // The open tag keeps its closing `>` (or `/>`) so a self-closing row is
    // re-emitted as-is instead of gaining a stray `</row>`.
    const rowOpen = rowXml.slice(0, rowOpenEnd + 1)
    const selfClosing = rowOpen.endsWith('/>')
    const rowBody = selfClosing ? '' : rowXml.slice(rowOpenEnd + 1, rowXml.length - '</row>'.length)
    const explicitRow = readPositiveInteger(readTagAttribute(rowOpen, 'r'))
    const rowNumber = explicitRow ?? (firstRow ? 1 : currentRow + 1)
    firstRow = false
    currentRow = rowNumber
    let nextColumn = 0
    const rowAttributeMissing = readTagAttribute(rowOpen, 'r') === undefined
    let rowChanged = rowAttributeMissing
    const normalizedCells = rowBody.replace(/<c\b[^>]*?(?:\/>|>[\s\S]*?<\/c>)/g, (cellXml) => {
      const cellOpenEnd = cellXml.indexOf('>')
      if (cellOpenEnd === -1) return cellXml
      const cellOpen = cellXml.slice(0, cellOpenEnd + 1)
      const cellSelfClosing = cellOpen.endsWith('/>')
      const cellBody = cellSelfClosing
        ? ''
        : cellXml.slice(cellOpenEnd + 1, cellXml.length - '</c>'.length)
      const explicitAddress = readTagAttribute(cellOpen, 'r')
      const parsed = explicitAddress === undefined ? null : parseA1(explicitAddress)
      nextColumn = parsed === null ? nextColumn + 1 : parsed.column + 1
      if (explicitAddress !== undefined) return cellXml
      rowChanged = true
      const address = `${columnToLetters(nextColumn - 1)}${rowNumber}`
      const normalizedOpen = addTagAttribute(cellOpen, 'r', address)
      return cellSelfClosing ? normalizedOpen : `${normalizedOpen}${cellBody}</c>`
    })
    const normalizedOpen = rowAttributeMissing
      ? addTagAttribute(rowOpen, 'r', String(rowNumber))
      : rowOpen
    changed ||= rowChanged
    return selfClosing
      ? `${normalizedOpen}${normalizedCells}`
      : `${normalizedOpen}${normalizedCells}</row>`
  })

  return changed
    ? worksheetXml.slice(0, bodyStart) + normalizedBody + worksheetXml.slice(closeIndex)
    : worksheetXml
}

function readTagAttribute(tag: string, name: string): string | undefined {
  return new RegExp(`(?:^|\\s)${name}="([^"]*)"`).exec(tag)?.[1]
}

function addTagAttribute(tag: string, name: string, value: string): string {
  const nameEnd = /^<[^ \t\r\n/>]+/.exec(tag)?.[0].length ?? 1
  return `${tag.slice(0, nameEnd)} ${name}="${value}"${tag.slice(nameEnd)}`
}

function readPositiveInteger(value: string | undefined): number | undefined {
  if (value === undefined || !/^[0-9]+$/.test(value)) return undefined
  const number = Number(value)
  return number > 0 && Number.isSafeInteger(number) ? number : undefined
}

function rowColumnOps(ops: readonly StructuralOp[]): RowColumnOp[] {
  return ops.filter((op): op is RowColumnOp => 'index' in op)
}

type Axis = 'row' | 'column'

interface Span {
  readonly start: number
  readonly end: number
}

interface LinearShift {
  readonly swap?: undefined
  /// 0-based first affected index on the op's axis.
  readonly boundary: number
  /// positive for insert, negative for delete
  readonly delta: number
  /// inclusive deleted index range in the pre-op space, or null for inserts
  readonly deleted: { start: number; end: number } | null
}

/// A whole-row move expressed as two adjacent index blocks swapping places —
/// a bijection over the axis, so positions never map to null.
interface BlockSwap {
  readonly swap: { readonly first: Span; readonly second: Span }
}

type Shift = LinearShift | BlockSwap

function axisOf(op: RowColumnOp): Axis {
  return op.kind === 'insert-cols' || op.kind === 'remove-cols' ? 'column' : 'row'
}

function toShift(op: RowColumnOp): Shift {
  if (op.kind === 'move-rows') {
    if (op.before >= op.index && op.before <= op.index + op.count) {
      throw new StructuralShiftError('A row move has a target inside the moved block — aborted.')
    }
    return op.before > op.index
      ? {
          swap: {
            first: { start: op.index, end: op.index + op.count - 1 },
            second: { start: op.index + op.count, end: op.before - 1 },
          },
        }
      : {
          swap: {
            first: { start: op.before, end: op.index - 1 },
            second: { start: op.index, end: op.index + op.count - 1 },
          },
        }
  }
  if (op.kind === 'insert-rows' || op.kind === 'insert-cols') {
    return { boundary: op.index, delta: op.count, deleted: null }
  }
  return {
    boundary: op.index,
    delta: -op.count,
    deleted: { start: op.index, end: op.index + op.count - 1 },
  }
}

/// Shifts a single 0-based position; null means it was deleted.
function movePosition(position: number, shift: Shift): number | null {
  if (shift.swap) {
    const { first, second } = shift.swap
    if (position >= first.start && position <= first.end) {
      return position + (second.end - second.start + 1)
    }
    if (position >= second.start && position <= second.end) {
      return position - (first.end - first.start + 1)
    }
    return position
  }
  if (shift.deleted) {
    if (position >= shift.deleted.start && position <= shift.deleted.end) return null
    return position > shift.deleted.end ? position + shift.delta : position
  }
  return position >= shift.boundary ? position + shift.delta : position
}

/// Shifts an inclusive 0-based range. Deleting part of it shrinks it (Excel
/// semantics for merges, scoped ranges, and SUM-style range references);
/// null only when the whole range is deleted. Inserting inside expands it.
/// For swaps the mapping is three-way: ranges outside or containing the
/// swapped blocks stay put, ranges inside one block move with it, and
/// anything partially overlapping fails closed — there is no faithful
/// single-range image of a torn range.
function moveRange(
  start: number,
  end: number,
  shift: Shift,
): { start: number; end: number } | null {
  if (shift.swap) {
    const { first, second } = shift.swap
    if (end < first.start || start > second.end) return { start, end }
    if (start <= first.start && end >= second.end) return { start, end }
    if (start >= first.start && end <= first.end) {
      const delta = second.end - second.start + 1
      return { start: start + delta, end: end + delta }
    }
    if (start >= second.start && end <= second.end) {
      const delta = first.end - first.start + 1
      return { start: start - delta, end: end - delta }
    }
    throw new StructuralShiftError(
      'A range partially overlaps the moved rows — the move cannot be saved.',
    )
  }
  if (shift.deleted) {
    const { start: ds, end: de } = shift.deleted
    if (start >= ds && end <= de) return null
    const newStart = start > de ? start + shift.delta : start >= ds ? ds : start
    const newEnd = end > de ? end + shift.delta : end >= ds ? ds - 1 : end
    return newEnd < newStart ? null : { start: newStart, end: newEnd }
  }
  return {
    start: start >= shift.boundary ? start + shift.delta : start,
    end: end >= shift.boundary ? end + shift.delta : end,
  }
}

function moveArea(area: CellArea, shift: Shift, axis: Axis): CellArea | null {
  const moved =
    axis === 'row'
      ? moveRange(area.startRow, area.endRow, shift)
      : moveRange(area.startColumn, area.endColumn, shift)
  if (moved === null) return null
  return axis === 'row'
    ? { ...area, startRow: moved.start, endRow: moved.end }
    : { ...area, startColumn: moved.start, endColumn: moved.end }
}

/// Where a file range lands after the journaled ops, by the rule shiftTablePart
/// applies to a table's ref at save (interior inserts grow it, deletes shrink
/// it); null when it is deleted outright.
export function shiftCellArea(area: CellArea, ops: readonly StructuralOp[]): CellArea | null {
  let current: CellArea | null = area
  for (const op of rowColumnOps(ops)) {
    if (current === null) return null
    current = moveArea(current, toShift(op), axisOf(op))
  }
  return current
}

// A1-style token, optionally sheet-qualified: cell, cell range, whole-column
// range, or whole-row range. The leading guard keeps defined-name characters
// from being misread as references. The unquoted sheet qualifier accepts any
// Unicode letter — Excel allows unquoted non-ASCII sheet names (Arabic, CJK),
// and an ASCII-only qualifier made such references invisible to every
// consumer (the formula closure then never loaded their precedents).
export const FORMULA_REFERENCE_PATTERN = new RegExp(
  "(^|[^\\p{L}\\p{N}_.$'!:])" +
    "(?:('(?:[^']|'')+'|[\\p{L}_][\\p{L}\\p{N}_.]*)!)?" +
    '(\\$?[A-Z]{1,3}\\$?[0-9]+(?::\\$?[A-Z]{1,3}\\$?[0-9]+)?' +
    '|\\$?[A-Z]{1,3}:\\$?[A-Z]{1,3}' +
    '|\\$?[0-9]+:\\$?[0-9]+)' +
    '(?![0-9\\p{L}_(])',
  'gu',
)

/// Shifts A1 references in a formula, preserving `$` markers and other
/// sheets' qualified references. String literals are left untouched. A
/// reference fully inside a deleted range aborts (Excel would emit #REF!).
/// With qualifiedOnly, only references explicitly qualified with sheetName
/// shift — the mode for rewriting OTHER sheets' formulas.
export function shiftFormulaText(
  formula: string,
  sheetName: string,
  shift: Shift,
  axis: Axis,
  qualifiedOnly = false,
): string {
  // Formula string literals use "" escaping, so splitting on `"` leaves
  // literal content in the odd-indexed segments.
  return formula
    .split('"')
    .map((segment, index) =>
      index % 2 === 1
        ? segment
        : shiftFormulaSegment(segment, sheetName, shift, axis, qualifiedOnly),
    )
    .join('"')
}

function shiftFormulaSegment(
  segment: string,
  sheetName: string,
  shift: Shift,
  axis: Axis,
  qualifiedOnly: boolean,
): string {
  return segment.replace(
    FORMULA_REFERENCE_PATTERN,
    (full, lead: string, qualifier: string | undefined, token: string) => {
      if (qualifier === undefined && qualifiedOnly) return full
      if (qualifier !== undefined && !qualifierMatches(qualifier, sheetName)) return full
      const shifted = shiftReferenceToken(token, shift, axis)
      if (shifted === null) {
        throw new StructuralShiftError(
          `A formula references the deleted range (${token}) — deletion aborted.`,
        )
      }
      return `${lead}${qualifier === undefined ? '' : `${qualifier}!`}${shifted}`
    },
  )
}

function shiftReferenceToken(token: string, shift: Shift, axis: Axis): string | null {
  const wholeColumn = /^(\$?)([A-Z]{1,3}):(\$?)([A-Z]{1,3})$/.exec(token)
  if (wholeColumn) {
    if (axis === 'row') return token
    const moved = moveRange(
      lettersToColumn(wholeColumn[2] ?? 'A'),
      lettersToColumn(wholeColumn[4] ?? 'A'),
      shift,
    )
    if (moved === null) return null
    return `${wholeColumn[1]}${columnToLetters(moved.start)}:${wholeColumn[3]}${columnToLetters(moved.end)}`
  }
  const wholeRow = /^(\$?)([0-9]+):(\$?)([0-9]+)$/.exec(token)
  if (wholeRow) {
    if (axis === 'column') return token
    const moved = moveRange(Number(wholeRow[2]) - 1, Number(wholeRow[4]) - 1, shift)
    if (moved === null) return null
    return `${wholeRow[1]}${moved.start + 1}:${wholeRow[3]}${moved.end + 1}`
  }
  const parts = token.split(':')
  const cells = parts.map((part) => /^(\$?)([A-Z]{1,3})(\$?)([0-9]+)$/.exec(part))
  if (cells.some((cell) => cell === null)) return token
  const parsed = cells.map((cell) => ({
    colDollar: cell?.[1] ?? '',
    column: lettersToColumn(cell?.[2] ?? 'A'),
    rowDollar: cell?.[3] ?? '',
    row: Number(cell?.[4]) - 1,
  }))
  const first = parsed[0]
  if (!first) return token
  if (parsed.length === 1) {
    const moved = movePosition(axis === 'row' ? first.row : first.column, shift)
    if (moved === null) return null
    const row = axis === 'row' ? moved : first.row
    const column = axis === 'column' ? moved : first.column
    return `${first.colDollar}${columnToLetters(column)}${first.rowDollar}${row + 1}`
  }
  const second = parsed[1]
  if (!second) return token
  const moved =
    axis === 'row'
      ? moveRange(first.row, second.row, shift)
      : moveRange(first.column, second.column, shift)
  if (moved === null) return null
  const startRow = axis === 'row' ? moved.start : first.row
  const endRow = axis === 'row' ? moved.end : second.row
  const startColumn = axis === 'column' ? moved.start : first.column
  const endColumn = axis === 'column' ? moved.end : second.column
  return (
    `${first.colDollar}${columnToLetters(startColumn)}${first.rowDollar}${startRow + 1}` +
    `:${second.colDollar}${columnToLetters(endColumn)}${second.rowDollar}${endRow + 1}`
  )
}

export function qualifierMatches(qualifier: string, sheetName: string): boolean {
  const unquoted = qualifier.startsWith("'")
    ? qualifier.slice(1, -1).replaceAll("''", "'")
    : qualifier
  return unquoted.toLowerCase() === sheetName.toLowerCase()
}

function parseA1(ref: string): { row: number; column: number } | null {
  const match = /^\$?([A-Z]{1,3})\$?([0-9]+)$/.exec(ref)
  if (!match?.[1] || !match[2]) return null
  return { row: Number(match[2]) - 1, column: lettersToColumn(match[1]) }
}

function lettersToColumn(letters: string): number {
  let column = 0
  for (const character of letters) {
    column = column * 26 + character.charCodeAt(0) - 64
  }
  return column - 1
}

function columnToLetters(column: number): string {
  let letters = ''
  let remaining = column + 1
  while (remaining > 0) {
    remaining -= 1
    letters = String.fromCharCode(65 + (remaining % 26)) + letters
    remaining = Math.floor(remaining / 26)
  }
  return letters
}
