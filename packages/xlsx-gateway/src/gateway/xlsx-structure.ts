import { callGateway } from './gateway-wasm'
/// Structural row/column transforms for worksheet XML. Operations replay in
/// order; each rewrites row/cell addresses, same-sheet formula references,
/// merges, and range-scoped features (hyperlinks, autoFilter, data
/// validations, conditional formatting). Anything that cannot be shifted
/// safely throws — the save must fail closed rather than corrupt references.

import type { WorkbookStyleEdit } from '../shared/edit-schemas'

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
  return callGateway('addresses', [worksheetXml], StructuralShiftError)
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

/// Where a file range lands after the journaled ops, by the rule shiftTablePart
/// applies to a table's ref at save (interior inserts grow it, deletes shrink
/// it); null when it is deleted outright.
export function shiftCellArea(area: CellArea, ops: readonly StructuralOp[]): CellArea | null {
  return callGateway('shiftArea', [area, ops], StructuralShiftError)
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
  return callGateway(
    'shiftFormula',
    [formula, sheetName, shift, axis, qualifiedOnly],
    StructuralShiftError,
  )
}

export function qualifierMatches(qualifier: string, sheetName: string): boolean {
  return callGateway('qualifier', [qualifier, sheetName])
}
