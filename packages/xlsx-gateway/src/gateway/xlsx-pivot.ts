/// PivotTable definition reader: parses a pivotTable part plus its
/// pivotCacheDefinition into the layout/fields model the recompute engine
/// consumes. Anything outside the supported envelope lands in `unsupported`
/// (with a reason) instead of producing a silently wrong refresh.

import type { PivotFilterDef } from '../domain/pivot-filters'
import type { PivotFieldGrouping } from '../domain/pivot-grouping'
import type { PivotShowDataAs } from '../domain/pivot-value-modes'
import { callPivotEngine } from '../domain/pivot-wasm'
import { callGateway } from './gateway-wasm'

export class PivotParseError extends Error {}

export type { PivotFieldGrouping } from '../domain/pivot-grouping'
export type { PivotFilterDef, PivotLabelFilter, PivotValueFilter } from '../domain/pivot-filters'

export type PivotSharedItem = string | number | boolean | null

export interface PivotFieldItem {
  /// sharedItems index; null for subtotal/function items.
  readonly x: number | null
  readonly hidden: boolean
}

export interface PivotCacheField {
  readonly name: string
  readonly sharedItems: readonly PivotSharedItem[]
  /// Grouped field (date/numeric ranges): when present, sharedItems are group
  /// labels, and refresh groups raw source values before matching. Stored in our
  /// private pivotTable extLst extension (real <fieldGroup> OOXML persistence: see
  /// the TODO in pivot-grouping).
  readonly grouping?: PivotFieldGrouping | undefined
  /// Calculated field (cacheField@formula): not a source data column, takes no
  /// cache records; value is computed by the formula over the grouped aggregates
  /// of other fields (see pivot-formula).
  readonly formula?: string | undefined
}

export interface PivotLayoutLine {
  /// 'data' rows/cols carry members; 'default' = subtotal, 'grand' = total.
  readonly t: string
  /// members fixed by this line: pivotField item index per axis level,
  /// already propagated across the r-attribute repeats.
  readonly members: readonly (number | null)[]
  /// how many leading axis levels the line fixes (subtotal depth).
  readonly depth: number
  /// data-field index this line renders (multi-value pivots).
  readonly dataField: number
}

export type { PivotShowDataAs } from '../domain/pivot-value-modes'

export interface PivotDataField {
  readonly name: string
  readonly field: number
  readonly subtotal: string
  /// "Show values as" mode; undefined = normal (show the aggregate directly).
  readonly showDataAs?: PivotShowDataAs | undefined
  /// Base field index of the "show values as" calculation (cache-field index,
  /// dataField@baseField); present for the base-field modes.
  readonly baseField?: number | undefined
  /// Base item index within the base field's items (dataField@baseItem);
  /// present for difference / percentDiff / percentOf.
  readonly baseItem?: number | undefined
  /// Formula of a calculated field (present when field points at a cacheField
  /// with a formula): each group first SUMs the referenced source fields, then
  /// evaluates the formula.
  readonly formula?: string | undefined
}

export interface PivotDefinition {
  readonly outputRef: string
  readonly firstDataRow: number
  readonly firstDataCol: number
  readonly fields: readonly PivotCacheField[]
  /// per cache field: axis items (empty for pure data fields).
  readonly fieldItems: readonly (readonly PivotFieldItem[])[]
  /// cache-field indexes; -2 marks the data-field position.
  readonly rowFields: readonly number[]
  readonly colFields: readonly number[]
  readonly rowLines: readonly PivotLayoutLine[]
  readonly colLines: readonly PivotLayoutLine[]
  readonly dataFields: readonly PivotDataField[]
  /// page (report-filter) selections: sharedItems index or null for "all".
  readonly pageFields: readonly { readonly field: number; readonly item: number | null }[]
  /// How the report filters are laid out above the output (location@rowPageCount /
  /// @colPageCount): rows of filters, and filters side by side in a row (each a label
  /// and its item, with a blank column between two). Both 0 without filters; both
  /// absent when the pivot has filters and does not say, so their extent is not known.
  readonly pageRows?: number | undefined
  readonly pageColumns?: number | undefined
  /// Value/label filters (pivotFilters): members that fail the filter are hidden
  /// entries in fieldItems; refresh re-applies them against the source data
  /// (value filters aggregate first, then filter).
  readonly filters: readonly PivotFilterDef[]
  readonly sourceSheet: string
  readonly sourceRef: string
  /// reasons this pivot cannot be recomputed; empty = refresh supported.
  readonly unsupported: readonly string[]
}

export function parsePivotDefinition(
  pivotTableXml: string,
  cacheDefinitionXml: string,
): PivotDefinition {
  try {
    // The relationship test is shared with the formula redaction reader.
    const external = callGateway<boolean>('pivotSourceExternal', [cacheDefinitionXml])
    return callPivotEngine('domain.parsePivotDefinition', [
      pivotTableXml,
      cacheDefinitionXml,
      external,
    ]) as PivotDefinition
  } catch (error) {
    throw new PivotParseError(error instanceof Error ? error.message : String(error))
  }
}
