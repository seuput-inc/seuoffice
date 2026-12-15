/// Recomputes a pivot table's DATA AREA from fresh source values, keeping the
/// file's recorded layout (rowItems/colItems), grows the layout with new source
/// categories, and applies slicer selections. The computation runs in the Rust
/// pivot engine (crates/xlsx-pivot: engine.rs, grow.rs); this file shapes its
/// answers into the definitions the app holds.
import type {
  PivotDefinition,
  PivotFieldItem,
  PivotLayoutLine,
  PivotSharedItem,
} from '../gateway/xlsx-pivot'
import { callPivotEngine, PivotRefreshError } from './pivot-wasm'

/// A refresh the recorded layout cannot take: layout drift — new or renamed
/// categories in the source — fails closed instead of a silently truncated
/// refresh.
export { PivotRefreshError }

export interface PivotRecomputeResult {
  /// Data-area grid (rows × columns), positioned at (firstDataRow,
  /// firstDataCol) inside outputRef. null = leave the cell blank.
  readonly data: readonly (readonly (number | null)[])[]
}

type SourceCell = string | number | boolean | null | undefined

/// sourceValues: the worksheetSource range INCLUDING its header row.
export function recomputePivotData(
  definition: PivotDefinition,
  sourceValues: readonly (readonly SourceCell[])[],
): PivotRecomputeResult {
  return callPivotEngine('recomputePivotData', [definition, sourceValues]) as PivotRecomputeResult
}

// ─── Automatic layout growth ────────────────────────────────────────────────

export interface PivotGrowth {
  /// The grown definition; when nothing grew, it is the same object passed in.
  readonly definition: PivotDefinition
  readonly grown: boolean
}

type Growth =
  | { readonly grown: false }
  | {
      readonly grown: true
      /// new shared items per field, appended
      readonly additions: readonly (readonly [number, PivotSharedItem[]])[]
      /// the whole item list of each field whose items changed
      readonly fieldItems: readonly (readonly [number, PivotFieldItem[]])[]
      readonly rowLines?: PivotLayoutLine[]
      readonly colLines?: PivotLayoutLine[]
    }

/// Automatic layout growth on refresh: when the source data has categories on
/// axis/report-filter fields that are missing from the cache, refresh is no
/// longer rejected — new members are appended to sharedItems/fieldItems, and
/// the affected axes' layout lines are rebuilt in per-level fieldItems order
/// (old members keep their order, new members are appended at the end of
/// their level, the standard append-on-refresh order). Label and value filters
/// are applied again, so a grown member or an old one whose aggregate moved may
/// become hidden.
///
/// Cases that still fail closed (PivotRefreshError thrown as-is):
///  - header mismatch / narrowed source range (the source may have moved);
///  - unsupported definitions (calculated fields, value filters, etc.);
///  - compact/outline layouts (data lines not pinning every level) and
///    layouts containing blank lines.
///
/// TODO(OOXML persistence): growth happens only on the in-memory definition;
/// on save we rely on refreshOnLoad so Excel rebuilds the cache and
/// rowItems/colItems, while the location ref expansion is written back
/// separately by PivotRefreshUpdate. Full write-back of sharedItems +
/// rowItems is left for later.
export function growPivotDefinition(
  definition: PivotDefinition,
  sourceValues: readonly (readonly SourceCell[])[],
): PivotGrowth {
  const growth = callPivotEngine('growPivotDefinition', [definition, sourceValues]) as Growth
  if (!growth.grown) return { definition, grown: false }
  const additions = new Map(growth.additions)
  const items = new Map(growth.fieldItems)
  return {
    definition: {
      ...definition,
      fields: definition.fields.map((field, index) => {
        const added = additions.get(index)
        return added ? { ...field, sharedItems: [...field.sharedItems, ...added] } : field
      }),
      fieldItems: definition.fieldItems.map((existing, index) => items.get(index) ?? existing),
      rowLines: growth.rowLines ?? definition.rowLines,
      colLines: growth.colLines ?? definition.colLines,
    },
    grown: true,
  }
}

// ─── Slicers ─────────────────────────────────────────────────────────────────

type Slicing =
  | { readonly changed: false }
  | {
      readonly changed: true
      readonly items: PivotFieldItem[]
      readonly rowLines?: PivotLayoutLine[]
      readonly colLines?: PivotLayoutLine[]
    }

/// Slicer-driven member filtering: unselected members of the filtered field
/// are marked as hidden items and the affected axes' layout lines are rebuilt
/// (rows/columns of hidden members vanish from the layout; reselecting
/// restores combinations from the source data). Like label/value filters,
/// hidden items exclude source rows from every aggregate (including
/// subtotals/grand totals) — equivalent to Excel slicers writing hidden items
/// on the pivotField.
///
/// selectedMembers is a set of fieldItems indices; null = all selected (clear
/// the filter). Note: if the field also carries a label/value filter
/// (definition.filters), the next refresh's filter pass recomputes hidden
/// bits from the filter conditions, overriding the slicer's manual
/// selection — slicers and field filters share the same hidden-items
/// state. Returns the definition passed in when no member changed.
export function applyPivotSlicer(
  definition: PivotDefinition,
  sourceValues: readonly (readonly SourceCell[])[],
  field: number,
  selectedMembers: readonly number[] | null,
): PivotDefinition {
  const slicing = callPivotEngine('applyPivotSlicer', [
    definition,
    sourceValues,
    field,
    selectedMembers,
  ]) as Slicing
  if (!slicing.changed) return definition
  return {
    ...definition,
    fieldItems: definition.fieldItems.map((existing, index) =>
      index === field ? slicing.items : existing,
    ),
    rowLines: slicing.rowLines ?? definition.rowLines,
    colLines: slicing.colLines ?? definition.colLines,
  }
}
