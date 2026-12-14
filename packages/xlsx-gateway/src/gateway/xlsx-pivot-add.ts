import { type PivotFilterDef } from '../domain/pivot-filters'
import { type PivotFieldGrouping } from '../domain/pivot-grouping'
import { type PivotAggregation, type PivotShowDataAs } from '../domain/pivot-value-modes'

/// Persists pivots created in the editor as native OOXML parts: a cache
/// definition with real sharedItems + records derived from the source range,
/// and a pivotTableDefinition whose location covers the baked output grid.
/// Excel / LibreOffice open the file and see a fully populated pivot cache
/// without having to perform a refresh first.
///
/// The linkage is rels-only: workbook.xml gains a <pivotCaches> entry (via
/// the returned workbook XML — the caller owns that string), the workbook
/// rels point at the cache, the target worksheet rels point at the pivot
/// table part, and the pivot table rels point back at the cache.

export class PivotAddError extends Error {}

export interface PivotArea {
  readonly startRow: number
  readonly startColumn: number
  readonly endRow: number
  readonly endColumn: number
}

/// Grouping rule for one dimension field (fieldIndex points into fieldNames).
export type PivotAddGrouping = { readonly fieldIndex: number } & PivotFieldGrouping

export interface PivotValueSpec {
  /// Source field index; -1 for calculated fields (formula present).
  readonly fieldIndex: number
  readonly agg: PivotAggregation
  /// Optional Excel number format string for this data field (e.g. "#,##0.00")
  readonly numFmt?: string | undefined
  /// "Show values as" mode (ECMA-376 dataField@showDataAs); undefined = normal.
  readonly showDataAs?: PivotShowDataAs | undefined
  /// "Show values as" base field: index into fieldNames, restricted to the
  /// row/column dimension fields; required by the base-field modes.
  readonly baseFieldIndex?: number | undefined
  /// Base item index within the base field's member list (rowLevelItems /
  /// colLevelItems order); required by difference / percentDiff / percentOf.
  readonly baseItemIndex?: number | undefined
  /// Custom caption; undefined = "Sum of <field>".
  readonly name?: string | undefined
  /// Calculated field: formula (references source field names, basic arithmetic)
  /// and the new field name. Written as a <cacheField formula=… databaseField="0">
  /// appended at the end of cacheFields, taking no cache records; agg is fixed to
  /// sum.
  readonly formula?: string | undefined
  readonly calcName?: string | undefined
}

/// One line of a multi-level row layout: a data row (t='data', members cover all
/// levels) or a subtotal row (t='default', members only hold the fixed prefix
/// levels). Each element of members is the member's index within that level's
/// rowLevelItems.
export interface PivotAddRowLine {
  readonly t: 'data' | 'default'
  readonly members: readonly number[]
}

export interface PivotAddition {
  /// Worksheet part that receives the pivot output.
  readonly worksheetPath: string
  /// File name of the source sheet (worksheetSource@sheet).
  readonly sourceSheetName: string
  readonly sourceArea: PivotArea
  /// Baked output area, headers and grand totals included.
  readonly location: PivotArea
  readonly name: string
  /// All source headers in column order — the cacheFields order.
  readonly fieldNames: readonly string[]
  /// Indices into fieldNames for the row dimension levels (outer → inner).
  readonly rowFieldIndices: readonly number[]
  readonly columnFieldIndex?: number | undefined
  /// Indices into fieldNames for report-filter (page) fields.
  readonly pageFieldIndices?: readonly number[] | undefined
  /// Member lists per page field (that field's sharedItems order), parallel to
  /// pageFieldIndices; absent = no items written (filter shows (All)).
  readonly pageLevelItems?: readonly (readonly string[])[] | undefined
  /// Selected member per page field (index into pageLevelItems[p]); null = (All).
  readonly pageItems?: readonly (number | null)[] | undefined
  /// Deduplicated members of the level-0 (outermost) row field; with multiple
  /// levels this equals rowLevelItems[0].
  readonly rowItems: readonly string[]
  /// Deduplicated member lists per row level (i.e. each level's sharedItems
  /// order). When omitted, treated as single-level [rowItems]; required when
  /// there are ≥2 row levels.
  readonly rowLevelItems?: readonly (readonly string[])[] | undefined
  /// Row-by-row layout of the baked output data rows (excluding the header row
  /// and the trailing grand-total row). When omitted, treated as single-level
  /// rowItems expanded one per row; required with ≥2 row levels and must match
  /// the baked grid one-to-one.
  readonly rowLines?: readonly PivotAddRowLine[] | undefined
  readonly columnItems?: readonly string[] | undefined
  /// Multi-level columns: column dimension field indices (outer first). Takes
  /// precedence over columnFieldIndex when provided.
  readonly columnFieldIndices?: readonly number[] | undefined
  /// Deduplicated member lists per column level (required with ≥2 column levels,
  /// symmetric with rowLevelItems).
  readonly colLevelItems?: readonly (readonly string[])[] | undefined
  /// Column-by-column layout of the baked output data columns (excluding the
  /// trailing grand-total column; required with ≥2 column levels, symmetric with
  /// rowLines: data columns cover all levels, default columns are subtotals).
  readonly colLines?: readonly PivotAddRowLine[] | undefined
  /// Grouping rules for dimension fields (date/numeric ranges): the field's
  /// rowLevelItems / colLevelItems are already group labels; cache records are
  /// grouped by the same rule when written.
  readonly groupings?: readonly PivotAddGrouping[] | undefined
  /// Value/label filters: applied to row/column dimension fields; filtered-out
  /// members are marked hidden via rowHiddenItems/colHiddenItems, and layout
  /// lines exclude them.
  readonly filters?: readonly PivotFilterDef[] | undefined
  /// Filter-hidden member indices per row level (rowLevelItems order).
  readonly rowHiddenItems?: readonly (readonly number[])[] | undefined
  /// Filter-hidden member indices per column level (colLevelItems order).
  readonly colHiddenItems?: readonly (readonly number[])[] | undefined
  readonly values: readonly PivotValueSpec[]
}
