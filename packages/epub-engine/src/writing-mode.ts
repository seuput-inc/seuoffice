/**
 * Vertical writing detection (spec §8 "Vertical books"), by the Rust engine: a
 * book is vertical when its package says so in the `primary-writing-mode`
 * meta, or when any of its stylesheets sets `writing-mode` (or the `-epub-` /
 * `-webkit-` forms) to a `vertical-*` value.
 */
import { callEpub } from './engine'

/** True for `vertical-rl`, `vertical-lr` and any other `vertical-*` value. */
export function isVerticalWritingMode(value: string | null | undefined): boolean {
  return callEpub<boolean>('isVerticalWritingMode', [typeof value === 'string' ? value : null])
}

/** True when a stylesheet sets a vertical writing mode. */
export function cssDeclaresVerticalWriting(css: string): boolean {
  return callEpub<boolean>('cssDeclaresVerticalWriting', [css])
}
