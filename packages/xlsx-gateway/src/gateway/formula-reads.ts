/// Which cells a formula reads, and which formula cells therefore show a value
/// derived from a cell withheld from a model.
///
/// A privacy mark (`xlsx-redaction`) withholds a cell's own value. A formula
/// that reads the cell computes from it: `=B2` IS the value, `=SUM(B:B)` gives
/// it away by subtraction, and `=A1` where A1 is `=B2` does so one step
/// removed. Every reader that hands cells to a model has to withhold those
/// too, and the two that exist (the sheet editor's index and `file-parse`'s
/// `xlsxToText`) have to agree on which, so the rule lives here once.
///
/// ## The rule
///
/// A formula cell is withheld when any cell it reads, directly or through
/// other formulas, is withheld; and when the cells it reads cannot be listed.
/// "Cannot be listed" is decided here and nowhere else:
///
/// | In the formula                                   | What happens            |
/// | ------------------------------------------------ | ----------------------- |
/// | `A1`, `A1:B9`, `Sheet!A1`, `'My sheet'!A1:B9`    | read as written         |
/// | `A:C`, `3:7` (whole columns, whole rows)         | read as written         |
/// | a defined name                                   | its body is read too    |
/// | a name no definition is known for                | withheld                |
/// | a name whose body has an unqualified reference   | withheld                |
/// | `INDIRECT`, `OFFSET`, `GETPIVOTDATA`, `CELL`     | withheld                |
/// | a range built by `:` from anything but two cells | withheld                |
/// | `A1#`, `ANCHORARRAY` (a spill range)             | withheld                |
/// | `Table1[Column]`, `[@Column]` (structured)       | withheld                |
/// | `[1]Sheet!A1`, `'[Book.xlsx]Sheet'!A1` (external)| withheld                |
/// | `Sheet1:Sheet3!A1` (3-D)                         | withheld                |
/// | a sheet the workbook does not have               | withheld                |
/// | a function this file does not list               | withheld                |
/// | `LET`, `LAMBDA` and their helpers                | withheld (local names)  |
/// | anything the scanner does not recognise          | withheld                |
///
/// `INDEX`, `CHOOSE`, `IF`, `XLOOKUP` and the like return a reference, but only
/// one found inside their own arguments, which are listed; they turn
/// undeterminable only when `:` joins their result to something else, which
/// the `:` row covers. A function not in the list below may be a macro or an
/// add-in function reading any cell, so it is withheld rather than trusted.
///
/// Nothing is withheld in a workbook without marks, whatever its formulas say.

import type { RangeBounds } from '../domain/cell-address'
import { callGateway } from './gateway-wasm'
const MAX_COLUMN = 16_383
/** One rectangle a formula reads; `sheet` is the qualifier as written, absent for the formula's own sheet. */
export interface FormulaRead extends RangeBounds {
  readonly sheet?: string | undefined
}

export interface FormulaReads {
  readonly reads: readonly FormulaRead[]
  /** identifiers that are neither functions nor references: defined names, lowercased */
  readonly names: readonly string[]
  /** why the cells read cannot be listed; null when all of the formula was understood */
  readonly unknown: string | null
}

export function formulaReads(formula: string): FormulaReads {
  const result = callGateway<FormulaReads>('reads', [formula])
  return { ...result, reads: result.reads.map((read) => ({ ...read, sheet: read.sheet })) }
}

/** A defined name and the formula it stands for (its `refers to`, with or without `=`). */
export interface NameDefinition {
  readonly name: string
  readonly formula: string
}

/** One sheet as a reader knows it, in the coordinates the reader asks about cells in. */
export interface ReadsSheet {
  /** the name formulas qualify references with; compared without case, as Excel does */
  readonly name: string
  /** the rectangles a mark withholds */
  readonly marks: readonly RangeBounds[]
  /**
   * Cells whose formulas this reader could not list (a formula the session
   * only holds a cached value of, a sheet too large to scan). They are
   * withheld, and so is everything that reads them.
   */
  readonly unknown: readonly RangeBounds[]
  /** every formula; `area` is its cell, or the whole range an array formula fills */
  readonly formulas: readonly { readonly area: RangeBounds; readonly formula: string }[]
}

export interface DerivedCells {
  /** per sheet, in the order given: the cells to withhold beyond the marks */
  readonly bySheet: readonly (readonly RangeBounds[])[]
  /** the workbook was too entangled to trace within the budget: every formula is withheld */
  readonly overBudget: boolean
}

/**
 * How many "does this reference cover that cell" checks one trace may make.
 * Past it every formula of the workbook is withheld: the trace only runs out
 * when most formulas are already known to depend on a withheld cell (it costs
 * dependent cells × the references that span many rows).
 */
export const DERIVED_CHECK_BUDGET = 20_000_000
export function cellsDerivedFromWithheld(
  sheets: readonly ReadsSheet[],
  names: readonly NameDefinition[] = [],
  budget = DERIVED_CHECK_BUDGET,
): DerivedCells {
  return callGateway('derived', [sheets, names, budget])
}
/** `(row, column) => is it in one of these areas`, for a reader that asks cell by cell. */
export function areaLookup(
  areas: readonly RangeBounds[],
): (row: number, column: number) => boolean {
  const cells = new Set<number>()
  const ranges: RangeBounds[] = []
  for (const area of areas) {
    if (area.startRow === area.endRow && area.startColumn === area.endColumn) {
      cells.add(area.startRow * (MAX_COLUMN + 1) + area.startColumn)
    } else ranges.push(area)
  }
  return (row, column) =>
    cells.has(row * (MAX_COLUMN + 1) + column) ||
    ranges.some(
      (area) =>
        row >= area.startRow &&
        row <= area.endRow &&
        column >= area.startColumn &&
        column <= area.endColumn,
    )
}
