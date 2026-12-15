/**
 * Range replacements: the only primitive every chapter edit compiles down to,
 * applied by the Rust engine (crates/epub-engine `ranges`). Offsets are UTF-16
 * string offsets into the chapter source, ranges are half-open `[start, end)`.
 * Text outside the replaced ranges is never touched.
 */
import { callEpub } from './engine'

export interface RangeReplacement {
  start: number
  end: number
  text: string
}

/** Sorts by position; insertions at the same offset keep their given order. */
export function sortReplacements(replacements: readonly RangeReplacement[]): RangeReplacement[] {
  return callEpub('sortReplacements', [replacements])
}

/**
 * Returns a description of the first problem (out of bounds, overlapping), or
 * null when the list can be applied to a text of `length` code units.
 */
export function validateReplacements(
  replacements: readonly RangeReplacement[],
  length: number,
): string | null {
  return callEpub('validateReplacements', [replacements, length])
}

/** Applies replacements (all in the coordinates of `source`). Throws on an invalid list. */
export function applyReplacements(
  source: string,
  replacements: readonly RangeReplacement[],
): string {
  return callEpub('applyReplacements', [source, replacements])
}

/**
 * Where an offset of the old text lands after the replacements, or null when a
 * non-empty replaced range covers it. An insertion at the offset itself pushes
 * it forward (the inserted text goes before it).
 */
export function mapOffset(
  offset: number,
  replacements: readonly RangeReplacement[],
): number | null {
  return callEpub('mapOffset', [offset, replacements])
}

/**
 * Composes two edits into one list against the original text: `first` applies
 * to `base`, `second` to the result of `first`. The result applied to `base`
 * gives the same text, and every replacement is trimmed to what really changes,
 * so unchanged bytes stay outside all ranges.
 */
export function composeReplacements(
  base: string,
  first: readonly RangeReplacement[],
  second: readonly RangeReplacement[],
): RangeReplacement[] {
  return callEpub('composeReplacements', [base, first, second])
}
