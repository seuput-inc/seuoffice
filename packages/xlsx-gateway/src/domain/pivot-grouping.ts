/// Pivot grouped fields (date/numeric ranges): a dimension field's raw values
/// grouped into labels by rule. Creation (baking the grid + writing cache
/// records) and recompute share the same labels, keeping the group-member
/// space self-consistent and round-trippable. The rules run in the Rust pivot
/// engine (crates/xlsx-pivot, grouping.rs).
///
/// TODO(OOXML persistence): ECMA-376 <fieldGroup> + <rangePr> + <groupItems> are
/// not generated yet — grouping params live in a private extension under
/// pivotTableDefinition/extLst (Excel ignores unknown ext, so the file remains
/// valid OOXML; a manual refresh in Excel degrades to grouping by raw values).
/// After reopening the file our engine reads the params back from extLst and can
/// still recompute with grouping.
import { callPivotEngine } from './pivot-wasm'

export type PivotDateUnit = 'year' | 'quarter' | 'month'

export type PivotFieldGrouping =
  | { readonly kind: 'date'; readonly dateUnit: PivotDateUnit }
  | {
      readonly kind: 'range'
      /// Interval step (one bucket per rangeStep); must be positive.
      readonly rangeStep: number
      /// Interval start (default 0): bucket boundaries are rangeStart + k*rangeStep.
      readonly rangeStart?: number | undefined
    }

export type PivotGroupSourceValue = string | number | boolean | null | undefined

/// Result of grouping one value: label is the group label (i.e. the grouped
/// dimension member; blank/unparseable values pass through verbatim as their own
/// group), sort is the in-group sort key (null for pass-through values, sorted
/// last).
export interface PivotGroupValue {
  readonly label: string
  readonly sort: number | null
}

/// Parses a cell date: numbers as Excel serial dates (1900 system, phantom
/// 1900-02-29 included), strings in YYYY-MM-DD / YYYY/M/D by their digits,
/// everything else as Date.parse reads it in local time.
export function parseDateParts(value: string | number): { year: number; month: number } | null {
  return callPivotEngine('parseDateParts', [value]) as { year: number; month: number } | null
}

/// Groups one raw value by the grouping rule. Blanks (null/undefined/'') return
/// an empty label (same blank semantics as ungrouped fields); non-blank values
/// that fail to parse pass through verbatim as labels, keeping problem data
/// visible instead of silently miscounting them into some bucket.
export function groupValue(
  grouping: PivotFieldGrouping,
  value: PivotGroupSourceValue,
): PivotGroupValue {
  return callPivotEngine('groupValue', [grouping, value]) as PivotGroupValue
}

/// The group label of one raw value.
export function groupLabel(grouping: PivotFieldGrouping, value: PivotGroupSourceValue): string {
  return callPivotEngine('groupLabel', [grouping, value]) as string
}

/// Validates that a grouping description deserialized from extLst / IPC is valid.
export function isValidGrouping(grouping: unknown): grouping is PivotFieldGrouping {
  return callPivotEngine('isValidGrouping', [grouping]) as boolean
}
