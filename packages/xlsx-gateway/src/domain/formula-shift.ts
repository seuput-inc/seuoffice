import { callPivotEngine } from './pivot-wasm'
import type { StructuralOperation } from './workbook-dsl'

/**
 * Rewrites A1-style references in a formula after rows/columns shift, the way
 * Excel does for structural edits: every reference to the shifted region
 * moves (absolute $ markers do NOT pin a reference against inserts/deletes —
 * they only matter for copy/fill), references into a deleted region become
 * #REF!, and ranges that partially overlap a deleted region shrink.
 *
 * Handled: plain refs (B2), absolute markers ($B$2), ranges (B2:D4), sheet
 * prefixes (Sheet1!B2, 'My Sheet'!B2 — only rewritten when the prefix names
 * the sheet the structural op targets), quoted string literals (skipped).
 * Function names like LOG10 are protected by boundary checks.
 */

export interface ShiftSpec {
  readonly axis: 'row' | 'column'
  /** 0-based first affected index */
  readonly start: number
  /** positive for inserts, negative for deletes */
  readonly delta: number
}

export function shiftSpecForOp(op: StructuralOperation): ShiftSpec | null {
  const spec = callPivotEngine('domain.shiftSpecForOp', [op]) as ShiftSpec | null
  // Integer coordinates on the wire cannot distinguish zero from -0.
  if (spec?.delta === 0 && (op.op === 'delete_rows' || op.op === 'delete_cols')) {
    return { ...spec, delta: -op.count }
  }
  return spec
}

export function shiftIndex(index: number, spec: ShiftSpec): number | null {
  return callPivotEngine('domain.shiftIndex', [index, spec]) as number | null
}

export interface FormulaShiftResult {
  readonly formula: string
  readonly changed: boolean
  readonly hasRefError: boolean
}

export function offsetFormulaRefs(formula: string, rowDelta: number, columnDelta: number): string {
  if (rowDelta === 0 && columnDelta === 0) return formula
  return callPivotEngine('domain.offsetFormulaRefs', [formula, rowDelta, columnDelta]) as string
}

export function shiftFormulaRefs(
  formula: string,
  op: StructuralOperation,
  formulaSheetMatchesOp: boolean,
  opSheetName: string,
): FormulaShiftResult {
  return callPivotEngine('domain.shiftFormulaRefs', [
    formula,
    op,
    formulaSheetMatchesOp,
    opSheetName,
  ]) as FormulaShiftResult
}
