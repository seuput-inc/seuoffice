import { callPivotEngine } from './pivot-wasm'
import type { ChartGridValue, ParsedChartData } from './chart-visual'

/// Excel's Insert → Recommended Charts, heuristic edition: rank chart kinds
/// by the shape of the selected data. Pure so it unit-tests without Univer.

export type RecommendedKind =
  'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | 'scatter' | 'radar' | 'combo'

export type RecommendReason =
  'time' | 'proportion' | 'correlation' | 'comparison' | 'manyPoints' | 'longLabels' | 'mixedScales'

export interface ChartRecommendations {
  parsed: ParsedChartData
  items: { kind: RecommendedKind; reason: RecommendReason }[]
}

export function hasNumericYearAxis(parsed: ParsedChartData): boolean {
  return callPivotEngine('domain.hasNumericYearAxis', [parsed]) as boolean
}

export function recommendCharts(
  values: readonly (readonly ChartGridValue[])[],
): ChartRecommendations | null {
  return callPivotEngine('domain.recommendCharts', [values]) as ChartRecommendations | null
}
