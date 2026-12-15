/// Pivot timelines: a month-granularity date-range filter over one pivot
/// dimension field. The range maps to a member set and rides the same
/// hidden-items mechanism as slicers (applyPivotSlicer). The model runs in the
/// Rust pivot engine (crates/xlsx-pivot, timeline.rs).
import { callPivotEngine } from './pivot-wasm'

/// Months count monotonically from year 0 (`year * 12 + month - 1`), so ranges
/// compare and iterate as plain integers across year boundaries.
export type MonthKey = number

export interface TimelineMember {
  /// fieldItems index (the member's entry position in the pivot cache).
  readonly member: number
  readonly monthKey: MonthKey
}

export interface TimelineDomain {
  readonly members: readonly TimelineMember[]
  readonly minMonth: MonthKey
  readonly maxMonth: MonthKey
}

export function monthKeyOf(value: string | number): MonthKey | null {
  return callPivotEngine('monthKeyOf', [value]) as MonthKey | null
}

export function monthKeyParts(key: MonthKey): { year: number; month: number } {
  return callPivotEngine('monthKeyParts', [key]) as { year: number; month: number }
}

/// Builds the timeline domain for one cache field. Returns null when the field
/// does not qualify as a date field: every non-blank shared item must parse as
/// a date (blank members stay out of the domain — a range hides them, clearing
/// the timeline shows them, matching Excel).
export function timelineDomainOf(
  sharedItems: readonly (string | number | boolean | null)[],
  fieldItems: readonly { readonly x: number | null; readonly hidden: boolean }[],
): TimelineDomain | null {
  return callPivotEngine('timelineDomainOf', [sharedItems, fieldItems]) as TimelineDomain | null
}

/// Member indices selected by an inclusive month range; null range = no filter.
export function timelineSelection(
  domain: TimelineDomain,
  range: { readonly start: MonthKey; readonly end: MonthKey } | null,
): readonly number[] | null {
  return callPivotEngine('timelineSelection', [domain, range]) as readonly number[] | null
}
