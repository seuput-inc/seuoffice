import { analyze } from './engine'

export interface ConfidenceSignals {
  /** share of U+FFFD / private-use code points among the page's text chars */
  badUnicodeRatio: number
  /** confidences of the page's stream (borderless) tables */
  streamTableConfidences: readonly number[]
  /** analysis-layer warning count for the page */
  warningCount: number
}

export const PAGE_CONFIDENCE_MIN = 0.5

export const isFlowOnlyWarning = (warning: string): boolean => analyze('flowWarning', warning)

export function pageConfidence(s: ConfidenceSignals): number {
  return analyze('confidence', s.badUnicodeRatio, s.streamTableConfidences, s.warningCount)
}
