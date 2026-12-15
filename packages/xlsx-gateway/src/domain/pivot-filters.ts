/// Shared model for pivot filters: label filters (by row/column field member
/// label) and value filters (by a data field's aggregate). Creation (baking) and
/// refresh (layout rebuild) share the same matching semantics: members failing
/// the filter are marked hidden (pivotField item@h), and their source rows are
/// dropped from all aggregates (incl. subtotals/grand totals). The matching
/// runs in the Rust pivot engine (crates/xlsx-pivot, filters.rs).
import { callPivotEngine } from './pivot-wasm'

/// Label filter: member label equals/contains/begins-with the given text
/// (case-insensitive).
export interface PivotLabelFilter {
  readonly kind: 'label'
  /// The filtered row/column dimension field (cache-field index).
  readonly field: number
  readonly op: 'equal' | 'contains' | 'beginsWith'
  readonly value: string
}

/// Value filter: filters the field's members by their aggregate on dataField
/// (top N / greater than a threshold / closed interval). Aggregate first, then
/// filter.
export interface PivotValueFilter {
  readonly kind: 'value'
  /// The filtered row/column dimension field (cache-field index).
  readonly field: number
  /// The data field it measures (dataFields index, OOXML iMeasureFld).
  readonly dataField: number
  readonly op: 'top' | 'greaterThan' | 'between'
  /// top: keep the count members with the largest aggregates.
  readonly count?: number | undefined
  /// greaterThan: aggregate > from; between: from ≤ aggregate ≤ to.
  readonly from?: number | undefined
  readonly to?: number | undefined
}

export type PivotFilterDef = PivotLabelFilter | PivotValueFilter

/// Label matching (case-insensitive).
export function matchesLabelFilter(filter: PivotLabelFilter, memberLabel: string): boolean {
  return callPivotEngine('matchesLabelFilter', [filter, memberLabel]) as boolean
}

/// Value filtering: given each member's aggregate (null = the member has no
/// aggregatable data and is never kept), returns the set of kept member keys.
/// top takes the first count in descending value order (ties keep the input
/// order, matching member display order).
export function allowedByValueFilter<Key>(
  filter: PivotValueFilter,
  totals: readonly { readonly key: Key; readonly total: number | null }[],
): Set<Key> {
  // the engine answers the kept positions in the order the set takes them
  const kept = callPivotEngine('allowedByValueFilter', [
    filter,
    totals.map((entry) => entry.total),
  ]) as number[]
  return new Set(kept.map((index) => totals[index]!.key))
}

/// Validates that a filter description deserialized from OOXML / IPC is within
/// the supported range.
export function isValidPivotFilter(filter: unknown): filter is PivotFilterDef {
  return callPivotEngine('isValidPivotFilter', [filter]) as boolean
}
