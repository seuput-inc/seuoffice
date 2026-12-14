import type { ExtractedPage } from '../extract'
import type { Line } from '../ir'
import { analyze, applyGlyphUpdates } from './engine'

export function analyzeChars(chars: ExtractedPage['chars']): Line[] {
  return analyze('chars', chars)
}

export function calibrateFontSizes(chars: ExtractedPage['chars']): void {
  applyGlyphUpdates(chars, analyze('fontSizes', chars))
}

export function dedupeDoubleDrawnChars(chars: ExtractedPage['chars']): void {
  applyGlyphUpdates(chars, analyze('dedupe', chars))
}

export function normalizeRegionalFontArtifacts(chars: ExtractedPage['chars']): void {
  applyGlyphUpdates(chars, analyze('fonts', chars))
}

export function normalizeCjkDashes(chars: ExtractedPage['chars']): void {
  applyGlyphUpdates(chars, analyze('dashes', chars))
}
