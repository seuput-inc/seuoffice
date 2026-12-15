import { callPivotEngine } from './pivot-wasm'
import { columnIndex, formatAddress, parseRange } from './cell-address'
import type { CellScalar, CellState } from './workbook.types'

/**
 * Computes the cell rewrites a sort produces, so sorting rides the existing
 * per-cell preview / CAS / apply machinery in both demo and lazy mode.
 * Regions containing formulas are rejected: moving formula text between rows
 * silently re-targets relative references, which is exactly the class of
 * damage the preview model exists to prevent.
 */

export interface SortComputedChange {
  readonly address: string
  readonly before: CellScalar
  readonly after: CellScalar
  /// The cell's display text before the sort. `after` is the raw model value,
  /// but the CAS precondition is compared against the cell's `value`, so a
  /// formatted cell (currency, date) must be guarded on this, not on `before`.
  readonly expectedValue: CellScalar
}

export interface SortSpec {
  readonly range: string
  readonly byColumn: string
  readonly ascending: boolean
  readonly hasHeader: boolean
}

/// Locale data belongs to the host. Pass each distinct text key's rank
/// under the host collator, including ties at base sensitivity.
function orderedKeys(keys: readonly CellScalar[], ascending: boolean): number[] {
  const strings = new Set(keys.filter((key): key is string => typeof key === 'string'))
  const rank = new Map<string, number>()
  if (strings.size) {
    const { compare } = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
    let last: string | undefined
    let position = 0
    for (const key of [...strings].sort(compare)) {
      if (last !== undefined && compare(last, key) !== 0) position++
      rank.set(key, position)
      last = key
    }
  }
  const ranks = keys.map((key) => (typeof key === 'string' ? rank.get(key) : 0))
  return callPivotEngine('domain.computeSortedRowOrder', [keys, ranks, ascending]) as number[]
}

/// Stable data-row order for a sort: returns source-row indexes in their
/// sorted sequence (order[target] = source). Blanks stay last in both
/// directions (Excel behavior). Shared by the per-cell expansion path and the
/// range-level bulk executor so both sort identically.
export function computeSortedRowOrder(
  rows: readonly (readonly CellScalar[])[],
  keyOffset: number,
  ascending: boolean,
): number[] {
  return orderedKeys(
    rows.map((row) => row[keyOffset] ?? null),
    ascending,
  )
}

export function computeSortChanges(
  spec: SortSpec,
  readCell: (address: string) => CellState,
): SortComputedChange[] {
  const bounds = parseRange(spec.range)
  const keyColumn = columnIndex(spec.byColumn)
  if (keyColumn < bounds.startColumn || keyColumn > bounds.endColumn) {
    throw new Error(`Sort column ${spec.byColumn} is outside the range ${spec.range}.`)
  }
  const firstDataRow = bounds.startRow + (spec.hasHeader ? 1 : 0)
  if (firstDataRow >= bounds.endRow) {
    throw new Error('The sort range needs at least two data rows.')
  }

  if ((bounds.endRow - firstDataRow + 1) * (bounds.endColumn - bounds.startColumn + 1) > 200_000)
    throw new Error('Too many sorted cells')
  const rows: Pick<CellState, 'value' | 'rawValue'>[][] = []
  const keys: CellScalar[] = []
  for (let row = firstDataRow; row <= bounds.endRow; row += 1) {
    const cells: Pick<CellState, 'value' | 'rawValue'>[] = []
    for (let column = bounds.startColumn; column <= bounds.endColumn; column += 1) {
      const state = readCell(formatAddress(row, column))
      if (state.formula) {
        throw new Error(
          `The sort range contains a formula at ${formatAddress(row, column)} — sorting would silently re-target its references. Sort values only, or convert formulas to values first.`,
        )
      }
      const rawValue = state.rawValue !== undefined ? state.rawValue : state.value
      cells.push({ rawValue, value: state.value })
      if (column === keyColumn) keys.push(rawValue)
    }
    rows.push(cells)
  }
  return callPivotEngine('domain.computeSortChanges', [
    rows,
    orderedKeys(keys, spec.ascending),
    { firstDataRow, startColumn: bounds.startColumn },
  ]) as SortComputedChange[]
}
