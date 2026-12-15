import { call } from './engine'

/** ST_TextFontSize range (hundredths of a point, 100..400000) in points. */
export const FONT_SIZE_PT_MIN = 1
export const FONT_SIZE_PT_MAX = 4000

/** PowerPoint's grow/shrink ladder (pt); the ribbon size list shows the same values. */
export const FONT_SIZES = [
  8, 9, 10, 10.5, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 40, 44, 48, 54, 60, 66, 72, 80, 88, 96,
]

/** Runs whose size cannot be resolved step from PowerPoint's body default. */
export const DEFAULT_FONT_SIZE_PT = 18

/** Relative size change: 'ladder' = grow/shrink font (⇧⌘> / ⇧⌘<), 'point' = ±1 pt (⌘] / ⌘[). */
export interface FontSizeStep {
  dir: 1 | -1
  mode: 'ladder' | 'point'
}

export function stepFontSizePt(cur: number, dir: 1 | -1): number {
  return applyFontSizeStep(cur, { dir, mode: 'ladder' })
}

export function nudgeFontSizePt(cur: number, dir: 1 | -1): number {
  return applyFontSizeStep(cur, { dir, mode: 'point' })
}

export function applyFontSizeStep(cur: number, step: FontSizeStep): number {
  return call('applyFontSizeStep', [cur, step, FONT_SIZES])
}
