import { type PivotAddition } from './xlsx-pivot-add'

export class PivotExpandError extends Error {}

/// Carries the intended new output area for one recomputed pivot.
export interface PivotRefreshUpdate {
  /// xl/pivotCache/pivotCacheDefinitionN.xml
  readonly cachePath: string
  /// xl/worksheets/sheetN.xml — the sheet that hosts the pivot output.
  /// May be omitted when the renderer only knows the sheet name; then
  /// planCellEditsToXlsx resolves it from sheetName before calling
  /// applyPivotLayoutExpansions.
  readonly worksheetPath?: string | undefined
  /// Sheet name used when worksheetPath is absent (one of the two is required).
  readonly sheetName?: string | undefined
  /// New full output ref (including header row + grand-total row/col),
  /// e.g. "F1:G7".  May equal the current ref (no-op), larger, or (after a
  /// layout edit) smaller.
  readonly newOutputRef: string
  /// Layout edit (A3): the full edited layout in the pivot-addition shape.
  /// The pivotTableDefinition and pivotCacheDefinition are regenerated from
  /// it — the original name, cacheId, and records rel id stay; the emptied
  /// records part is rebuilt by Excel via refreshOnLoad. The payload's own
  /// `name` is a renderer placeholder and is ignored.
  readonly relayout?: Omit<PivotAddition, 'worksheetPath'> | undefined
}
