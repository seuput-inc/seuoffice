/// The pivot layout builder: the output the app bakes into cells and the
/// definition the gateway writes as OOXML, from the source grid. It runs in the
/// Rust pivot engine (crates/xlsx-pivot, layout.rs).
import type { PivotFilterDef } from './pivot-filters'
import type { PivotFieldGrouping } from './pivot-grouping'
import type { PivotAggregation, PivotShowDataAs } from './pivot-value-modes'
import { callPivotEngine, PivotLayoutError, type PivotLayoutErrorCode } from './pivot-wasm'
import type { AddPivotOperation } from './workbook-dsl'

export type PivotScalar = string | number | boolean | null

/// A pivot the builder refuses: its code, and the values of its message.
export { PivotLayoutError, type PivotLayoutErrorCode }

export interface PivotLayoutLabels {
  readonly subtotal: string
  readonly grandTotal: string
}

export interface PivotLayoutValue {
  fieldIndex: number
  agg: PivotAggregation
  numFmt?: string | undefined
  showDataAs?: PivotShowDataAs | undefined
  /** "show values as" base field (a row/column dimension field index) */
  baseFieldIndex?: number | undefined
  /** base item's index within the base field's member list */
  baseItemIndex?: number | undefined
  /** custom caption; absent = "Sum of <field>" */
  name?: string | undefined
  formula?: string | undefined
  calcName?: string | undefined
}

export interface PivotLayoutLine {
  t: 'data' | 'default'
  members: number[]
}

/** The sheet-independent part of a pivot addition: what the OOXML definition needs. Mutable so it feeds the app's journal as-is. */
export interface PivotLayoutDefinition {
  fieldNames: string[]
  rowFieldIndices: number[]
  columnFieldIndex?: number | undefined
  pageFieldIndices?: number[] | undefined
  /** member lists per page field (sharedItems order), parallel to pageFieldIndices */
  pageLevelItems?: string[][] | undefined
  /** selected member per page field (index into pageLevelItems[p]); null = (All) */
  pageItems?: (number | null)[] | undefined
  rowItems: string[]
  rowLevelItems: string[][]
  rowLines: PivotLayoutLine[]
  columnItems?: string[] | undefined
  columnFieldIndices?: number[] | undefined
  colLevelItems?: string[][] | undefined
  colLines?: PivotLayoutLine[] | undefined
  groupings?: ({ fieldIndex: number } & PivotFieldGrouping)[] | undefined
  filters?: PivotFilterDef[] | undefined
  rowHiddenItems?: number[][] | undefined
  colHiddenItems?: number[][] | undefined
  values: PivotLayoutValue[]
}

export interface PivotLayout {
  readonly definition: PivotLayoutDefinition
  /** baked output grid, header rows first, grand total last */
  readonly matrix: readonly (readonly (string | number | null)[])[]
  readonly width: number
  readonly height: number
  /** number formats for value columns (offset from the anchor column); only without column dimensions */
  readonly numberFormats: readonly { readonly columnOffset: number; readonly format: string }[]
}

export type PivotLayoutSpec = Pick<
  AddPivotOperation,
  'rowFields' | 'columnField' | 'pageFields' | 'values' | 'groupings' | 'filters'
>

export { AGG_CAPTIONS } from './pivot-value-modes'

export const PIVOT_SOURCE_ROW_LIMIT = 10_001
export const PIVOT_SOURCE_COL_LIMIT = 200

/**
 * Computes the pivot output the app bakes into cells and the definition the
 * gateway writes as OOXML, from the source grid (header row first). Pure: the
 * app and the CLI both call it, then place the result on a sheet.
 */
export function buildPivotLayout(
  grid: readonly (readonly PivotScalar[])[],
  op: PivotLayoutSpec,
  labels: PivotLayoutLabels = { subtotal: 'Subtotal', grandTotal: 'Grand Total' },
): PivotLayout {
  return callPivotEngine('buildPivotLayout', [grid, op, labels]) as PivotLayout
}

export interface PivotArea {
  readonly startRow: number
  readonly startColumn: number
  readonly endRow: number
  readonly endColumn: number
}

export function pivotOutputArea(
  anchor: { row: number; column: number },
  layout: PivotLayout,
): PivotArea {
  return callPivotEngine('pivotOutputArea', [
    anchor,
    { height: layout.height, width: layout.width },
  ]) as PivotArea
}

export function areasOverlap(a: PivotArea, b: PivotArea): boolean {
  return callPivotEngine('areasOverlap', [a, b]) as boolean
}
