/// PivotChart data assembly: turns a pivot definition + the output area's current
/// values into the categories/series needed for chart creation. series/cat point
/// at output-area cells (absolute A1 references), so after a pivot refresh writes
/// the output area back, the chart in Excel follows the references.
///
/// Trade-offs aligned with Excel's PivotChart semantics:
///  - Only data rows/columns (t="data") are used; subtotals and grand totals do
///    not enter the chart (Excel doesn't draw them either);
///  - Cell references are only written when the data rows are contiguous in the
///    output area, otherwise we fall back to literal data (multi-level layouts
///    with interleaved subtotal rows cannot be expressed as one range reference);
///  - Oversized pivots are cut to the first 500 data rows and 20 series;
///  - Excel recognition as a PivotChart comes from chartSpace <c:pivotSource>
///    (see resolveChartPivotSource in gateway/xlsx-drawing-add), which the
///    renderer binds via the visual's pivotTablePath; this module only shapes
///    the plotted data, which Excel's own PivotCharts also cache as plain c:ser.
///
/// The assembly runs in the Rust pivot engine (crates/xlsx-pivot, chart.rs).
import type { PivotDefinition } from '../gateway/xlsx-pivot'
import { callPivotEngine } from './pivot-wasm'

export interface PivotChartBounds {
  readonly startRow: number
  readonly startColumn: number
  readonly endRow: number
  readonly endColumn: number
}

export interface PivotChartSeries {
  readonly name: string
  readonly categories: readonly string[]
  readonly values: readonly number[]
  readonly valuesRef?: string | undefined
  readonly categoriesRef?: string | undefined
}

export interface PivotChartData {
  readonly title: string
  readonly series: readonly PivotChartSeries[]
  /// True when truncated (for user hints); references/data remain consistent.
  readonly truncated: boolean
}

type OutputCell = string | number | boolean | null | undefined

/// Assembles chart data from the pivot definition + current output-area values.
/// bounds is the 0-based area of outputRef; outputValues are the area's complete
/// values (header row / label columns included).
export function buildPivotChartData(
  definition: PivotDefinition,
  sheetName: string,
  bounds: PivotChartBounds,
  outputValues: readonly (readonly OutputCell[])[],
): PivotChartData {
  return callPivotEngine('buildPivotChartData', [
    definition,
    sheetName,
    bounds,
    outputValues,
  ]) as PivotChartData
}
