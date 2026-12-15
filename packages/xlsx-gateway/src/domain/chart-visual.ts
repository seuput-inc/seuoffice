import { callPivotEngine } from './pivot-wasm'
import * as numfmt from 'numfmt'

/// Chart visual built from a data range. Structurally a subset of the shared
/// WorkbookVisualObject so both the demo snapshot and the lazy edit journal
/// can hold it (arrays stay mutable for that assignability).
export interface SheetVisualAnchor {
  fromRow: number
  fromColumn: number
  fromRowOffset: number
  fromColumnOffset: number
  toRow: number
  toColumn: number
  toRowOffset: number
  toColumnOffset: number
}

export type ChartSeriesState = ChartSeriesVisualState

export interface SheetVisual {
  id: string
  sheetId: string
  kind: 'chart'
  anchor: SheetVisualAnchor
  chart: ChartVisualState
}

export type ChartGridValue = string | number | boolean | null | undefined

/// Full chart shape shared by the demo snapshot, the lazy journal, and the
/// renderer's WorkbookVisualObject.chart (structurally identical).
export interface ChartSeriesVisualState {
  name: string
  /// `c:tx` cell reference when the name carries no cached text.
  nameRef?: string | undefined
  categories: string[]
  values: number[]
  /// Blank value-cache slots (`values` holds 0 there); the chart-level
  /// dispBlanksAs decides whether they plot as gaps, zeros, or bridges.
  blanks?: number[] | undefined
  numberFormat?: string | undefined
  /// numCache formatCode of the category (or scatter X) data.
  categoryFormat?: string | undefined
  color?: string | undefined
  trendline?: string | undefined
  valuesRef?: string | undefined
  categoriesRef?: string | undefined
  pointColors?: { index: number; color: string }[] | undefined
  /// Pie: `c:ser/c:explosion`, % of radius every slice moves outward.
  explosionPct?: number | undefined
  /// Pie: per-slice `c:dPt/c:explosion` overrides.
  pointExplosions?: { index: number; pct: number }[] | undefined
  /// spPr/a:ln color; "none" = explicit no line.
  lineColor?: string | undefined
  /// spPr/a:ln/@w in CSS px (EMU / 12700 pt · 96/72).
  lineWidth?: number | undefined
  smooth?: boolean | undefined
  /// c:marker symbol; "none" hides scatter/line markers.
  marker?: string | undefined
  /// First outer multiLvlStrCache level; start/end index the compacted
  /// `categories` (end exclusive).
  categoryGroups?: { label: string; start: number; end: number }[] | undefined
  /// Parent plot group (barChart, lineChart, ...); combo charts draw each
  /// series with its own group's type.
  plot?: string | undefined
  /// Combo Select Data: this series rides the secondary axis pair. Only the
  /// edit pipeline sets it; a reloaded file infers the axis from the group.
  secondaryAxis?: boolean | undefined
}

/// One plot axis keyed by its side (b/t → x, l/r → y).
export interface ChartAxisInfoState {
  title?: string | undefined
  min?: number | undefined
  max?: number | undefined
  majorUnit?: number | undefined
  numFmt?: string | undefined
  majorGridlines: boolean
  /// c:delete — scales its series but is not drawn.
  hidden: boolean
  /// c:scaling/c:orientation val="maxMin".
  reversed: boolean
  /// c:axPos side the axis is drawn on.
  position?: 'l' | 'r' | 't' | 'b' | undefined
  /// Tick label / axis title font sizes in points (c:txPr defRPr sz).
  labelSize?: number | undefined
  labelColor?: string | undefined
  titleSize?: number | undefined
  titleColor?: string | undefined
  /// c:dispUnits divisor; ticks display divided by it.
  displayUnit?: number | undefined
  /// c:dispUnitsLbl text, only when the file draws the label.
  displayUnitLabel?: string | undefined
}

export interface ChartVisualState {
  chartTypes: string[]
  barDirection?: string | undefined
  title: string
  series: ChartSeriesVisualState[]
  legend?: 'none' | 'right' | 'bottom' | 'top' | 'left' | undefined
  axisTitles?:
    { category?: string | null | undefined; value?: string | null | undefined } | undefined
  /// 'category-value-percent' is read-only (all three show* flags on).
  dataLabels?:
    'none' | 'value' | 'percent' | 'category-percent' | 'category-value-percent' | undefined
  dataLabelPosition?: 'center' | 'inside-end' | 'outside-end' | undefined
  dataLabelFormat?: string | undefined
  grouping?: 'clustered' | 'stacked' | 'percentStacked' | 'standard' | undefined
  /// Value-axis major gridlines; absent on pie/doughnut.
  gridlines?: boolean | undefined
  /// Explicit value-axis bounds (`c:scaling`); absent keys mean auto.
  valueAxis?: { min?: number | undefined; max?: number | undefined } | undefined
  /// `c:numFmt` on the category/date axis.
  categoryAxisFormat?: string | undefined
  /// Bar family `c:gapWidth` (percent of one bar width between categories).
  gapWidthPct?: number | undefined
  /// Doughnut `c:holeSize`.
  holeSizePct?: number | undefined
  xAxis?: ChartAxisInfoState | undefined
  yAxis?: ChartAxisInfoState | undefined
  /// Second left/right value axis (combo charts).
  secondaryYAxis?: ChartAxisInfoState | undefined
  /// c:scatterStyle — whether scatter points connect with lines.
  scatterStyle?: string | undefined
  /// Plot-level c:lineChart/c:marker flag; per-series symbols refine it.
  lineMarkers?: boolean | undefined
  /// `c:dispBlanksAs` — how blank cells plot (OOXML defaults to zero).
  dispBlanksAs?: 'gap' | 'zero' | 'span' | undefined
  /// c:title/c:txPr//a:defRPr shorthand.
  titleStyle?: ChartTextStyleState | undefined
  /// c:dLbls/c:txPr//a:defRPr shorthand.
  dataLabelStyle?: ChartTextStyleState | undefined
  /// c:chartSpace/c:spPr fill behind the whole chart (flat color).
  chartAreaFill?: string | undefined
  /// c:plotArea/c:spPr fill behind the plot rectangle (flat color).
  plotAreaFill?: string | undefined
}

export interface ChartTextStyleState {
  size?: number | undefined
  bold?: boolean | undefined
  color?: string | undefined
}

/// Numeric category labels (date serials, percents) render through their
/// source number format instead of the raw number. `locale` picks the
/// weekday/month names numfmt uses (Korean `aaa` must not print "Thu").
export function formatCategoryLabel(
  raw: string,
  format: string | undefined,
  locale?: string,
): string {
  if (format === undefined || format === 'General' || raw.trim() === '') return raw
  const value = Number(raw)
  if (!Number.isFinite(value)) return raw
  try {
    return numfmt.format(format, value, {
      throws: false,
      ...(locale === undefined ? {} : { locale }),
    })
  } catch {
    return raw
  }
}

/// The axis-level `c:numFmt` wins over the first series' numCache formatCode
/// (Excel applies sourceLinked="0" axis formats over the cached ones).
export function chartCategoryFormat(
  chart: Pick<ChartVisualState, 'categoryAxisFormat' | 'series'>,
): string | undefined {
  const axis = chart.categoryAxisFormat
  if (axis !== undefined && axis !== 'General') return axis
  const series = chart.series[0]?.categoryFormat
  return series !== undefined && series !== 'General' ? series : undefined
}

export interface ScatterAxis {
  min: number
  max: number
  ticks: number[]
}

/// Excel-like auto scale for a scatter axis: explicit `c:scaling`
/// bounds win; otherwise 0 (below-zero data pushes further down) up to a
/// nice-step ceiling. Ticks are 5 evenly spaced values.
export function scatterAxisBounds(
  values: readonly number[],
  explicit?: { min?: number | undefined; max?: number | undefined; majorUnit?: number | undefined },
): ScatterAxis {
  return callPivotEngine('domain.scatterAxisBounds', [values, explicit]) as ScatterAxis
}

/// Excel-like value-axis scale. Explicit bounds/unit win. Excel's auto max
/// leaves ~5% headroom above the data: with bumped = span · 1.05, the unit
/// is the smallest 1/2/5×10^n giving at most 10 intervals of bumped, and
/// max = min + unit · ceil(bumped / unit). Calibrated on Excel-rendered
/// refs: 18 → 20 step 2, 148 → 160 step 20, 877 → 1000 step 100, 1000 →
/// 1200 step 200, 289753.76 → 350000 step 50000 (real-run1 + prod corpora).
///
/// `dataMin` is the series minimum, and it is the LAST parameter on purpose:
/// `explicit` already sits in second position at every call site, so
/// inserting a second positional would reinterpret the `c:scaling` object
/// as a minimum. Non-negative data (the default 0) takes the original
/// 0-based scale untouched.
export function valueAxisScale(
  dataMax: number,
  explicit?: { min?: number | undefined; max?: number | undefined; majorUnit?: number | undefined },
  dataMin = 0,
): { min: number; max: number; ticks: number[] } {
  return callPivotEngine('domain.valueAxisScale', [dataMax, explicit, dataMin]) as ScatterAxis
}

/// Excel inserts charts with value labels off; opened single-series
/// bar/column charts upgrade to labelled by default (product decision —
/// diverges from source-file fidelity until the user removes the labels).
export function withDefaultBarLabels(chart: ChartVisualState): ChartVisualState {
  const upgradable =
    chart.chartTypes.length === 1 &&
    chart.chartTypes[0] === 'barChart' &&
    chart.series.length === 1 &&
    chart.grouping !== 'stacked' &&
    chart.grouping !== 'percentStacked' &&
    // Only when the file carries no dLbls at all — an explicit
    // showVal="0" must stay off (fidelity beats the product default).
    chart.dataLabels === undefined
  return upgradable ? { ...chart, dataLabels: 'value' } : chart
}

/// Mirrors WorkbookChartEdit sans chartPath, so charts that only live in
/// memory (demo snapshot, session adds) take the same edits as file charts.
export interface ChartStateEdit {
  title?: string | undefined
  chartType?: 'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | undefined
  seriesColors?: Record<string, string> | undefined
  pointColors?: Record<string, Record<string, string>> | undefined
  legend?: ChartVisualState['legend']
  dataLabels?: ChartVisualState['dataLabels']
  dataLabelPosition?: ChartVisualState['dataLabelPosition']
  dataLabelFormat?: ChartVisualState['dataLabelFormat']
  axisTitles?: ChartVisualState['axisTitles']
  /// Bar/line/area stacking; 'clustered' means side-by-side.
  grouping?: 'clustered' | 'stacked' | 'percentStacked' | undefined
  gridlines?: boolean | undefined
  /// null resets that bound to auto.
  valueAxis?: { min?: number | null | undefined; max?: number | null | undefined } | undefined
  gapWidthPct?: number | undefined
  holeSizePct?: number | undefined
  /// Pie whole-ring explosion (series 0).
  explosionPct?: number | undefined
  /// Pie per-slice explosion overrides (series 0), point index → %.
  pointExplosions?: Record<string, number> | undefined
  series?:
    | {
        index: number
        name?: string | undefined
        values?: number[] | undefined
        categories?: string[] | undefined
        valuesRef?: string | undefined
        categoriesRef?: string | undefined
      }[]
    | undefined
  /// Full series replacement (Select Data dialog / switch row-column):
  /// every existing series drops, these become the chart's series.
  seriesSet?:
    | {
        name: string
        values: number[]
        categories?: string[] | undefined
        valuesRef?: string | undefined
        categoriesRef?: string | undefined
        color?: string | undefined
        /// Combo Select Data: plot group the series joins. A fully-tagged
        /// set re-derives the chart's plot groups (a single family collapses
        /// the combo into a plain chart).
        plot?: ComboPlotFamily | undefined
        /// Combo Select Data: the series rides the secondary axis pair.
        secondaryAxis?: boolean | undefined
      }[]
    | undefined
}

/// Plot families a combo series replacement can group into (the suite's
/// combo model is bars + lines, mirroring Insert Chart).
export type ComboPlotFamily = 'barChart' | 'lineChart'

/// Switch Row/Column: cache-based transpose — old series names become the
/// categories, each old category becomes a series (cell references cannot
/// survive a transpose). Null when there are no categories to pivot on.
export function transposeChartSeries(
  series: readonly ChartSeriesVisualState[],
  seriesLabel: (n: number) => string,
): NonNullable<ChartStateEdit['seriesSet']> | null {
  const names = series.map((entry, index) => entry.name || seriesLabel(index + 1))
  const labels =
    series[0]?.categories
      .slice(0, 24)
      .map((category, index) => category || seriesLabel(index + 1)) ?? []
  return callPivotEngine('domain.transposeChartSeries', [series, names, labels]) as NonNullable<
    ChartStateEdit['seriesSet']
  > | null
}

/// Combo tagging for a full series replacement that carries no plot tags
/// (Switch Row/Column): clustered columns on the primary axes, the last
/// series a line on the secondary axis — Insert Chart's combo shape, so a
/// transposed combo stays a combo instead of degrading to all-bars.
export function comboSeriesSetDefaults(
  entries: NonNullable<ChartStateEdit['seriesSet']>,
): NonNullable<ChartStateEdit['seriesSet']> {
  return entries.map((entry, index) => {
    const line = entries.length >= 2 && index === entries.length - 1
    return {
      ...entry,
      plot: (line ? 'lineChart' : 'barChart') as ComboPlotFamily,
      secondaryAxis: line,
    }
  })
}

/// Chart families whose plot-level data labels the save pipeline can write
/// (mirrors xlsx-chart setDataLabels).
const LABELABLE_PLOTS = new Set(['barChart', 'lineChart', 'areaChart', 'pieChart', 'doughnutChart'])

export function chartSupportsDataLabels(chartTypes: readonly string[]): boolean {
  return chartTypes.some((type) => LABELABLE_PLOTS.has(type))
}

/// Single-plot families whose series set the save pipeline can replace
/// (mirrors xlsx-chart replaceSeries).
const SERIES_REPLACEABLE_PLOTS = new Set([
  'barChart',
  'lineChart',
  'areaChart',
  'pieChart',
  'doughnutChart',
  'radarChart',
  'scatterChart',
])

/// The multi-group combos the save pipeline can rebuild: exactly a bar and a
/// line group, the suite's Insert Chart combo shape. Richer Excel combos
/// (three families, scatter groups, 3D) fail closed.
export function isComboChartTypes(chartTypes: readonly string[]): boolean {
  return (
    chartTypes.length === 2 && chartTypes.includes('barChart') && chartTypes.includes('lineChart')
  )
}

export function chartSupportsSeriesReplace(chartTypes: readonly string[]): boolean {
  if (chartTypes.length === 1) return SERIES_REPLACEABLE_PLOTS.has(chartTypes[0] ?? '')
  return isComboChartTypes(chartTypes)
}

export const CHART_EDIT_TYPES: Record<
  string,
  Pick<ChartVisualState, 'chartTypes' | 'barDirection'>
> = {
  column: { chartTypes: ['barChart'], barDirection: 'col' },
  bar: { chartTypes: ['barChart'], barDirection: 'bar' },
  line: { chartTypes: ['lineChart'] },
  area: { chartTypes: ['areaChart'] },
  pie: { chartTypes: ['pieChart'] },
  doughnut: { chartTypes: ['doughnutChart'] },
}

/// Applies an edit over a chart state (immutably). Both the on-screen
/// preview of pending file-chart edits and the baked edits of in-memory
/// charts run through here, so they cannot drift apart.
export function applyChartStateEdit(
  chart: ChartVisualState,
  edit: ChartStateEdit | undefined,
): ChartVisualState {
  if (!edit) return chart
  const result = callPivotEngine('domain.applyChartStateEdit', [chart, edit]) as ChartVisualState
  // JSON drops undefined properties. A cleared property must still be
  // enumerable for consumers that spread the patch over an earlier chart.
  if (edit.valueAxis !== undefined && result.valueAxis === undefined) result.valueAxis = undefined
  if (edit.chartType !== undefined) {
    for (const series of result.series) {
      series.plot = undefined
      series.secondaryAxis = undefined
    }
  }
  for (const patch of edit.series ?? []) {
    const series = result.series[patch.index]
    if (!series) continue
    if (patch.values !== undefined && series.blanks === undefined) series.blanks = undefined
    if (patch.categories !== undefined && series.categoryGroups === undefined) {
      series.categoryGroups = undefined
    }
  }
  return result
}

export interface ParsedChartData {
  /// Series run along rows (selection at least as wide as tall, Excel's
  /// default). In that orientation hasHeaderRow refers to the first
  /// COLUMN (series names), hasCategoryColumn to the first ROW, and each
  /// series' `column` is its row offset within the selection.
  readonly byRow: boolean
  readonly hasHeaderRow: boolean
  readonly hasCategoryColumn: boolean
  readonly categories: string[]
  /// Offset within the selection along the series axis (for range refs).
  readonly series: { name: string; values: number[]; column: number }[]
  /// The label column's own offset within the selection, when named columns
  /// placed it somewhere other than the conventional first column. Unset for
  /// detected layouts, which always label the first column.
  readonly categoryColumnOffset?: number
}

/// First row with non-numeric labels → header row; first column mostly
/// non-numeric → category column; every other column becomes a series.
/// Excel's default orientation puts the series along the shorter dimension:
/// a selection at least as wide as it is tall charts each ROW as a series.
/// Transposing up front lets the column-wise logic serve both.
export function chartDataFromValues(
  source: readonly (readonly ChartGridValue[])[],
  options?: {
    /// Scatter: the first data vector is the X axis even when numeric,
    /// so it must become the category vector instead of a Y series.
    numericCategoryColumn?: boolean
  },
): ParsedChartData | null {
  return callPivotEngine('domain.chartDataFromValues', [source, options]) as ParsedChartData | null
}

/// Named-columns chart data (#2528): the caller knows the table's shape and
/// names the columns of the dataRange to chart — first the labels, then one
/// series each. Nothing is detected: the first row is the header, every named
/// column after the first is one series (so a table no taller than it is wide
/// still charts per column), and a named column with no numbers is refused
/// rather than silently skipped (with none left the detected layout would
/// chart the labels as the values, the exact guess naming columns avoids).
export function chartDataFromColumns(
  source: readonly (readonly ChartGridValue[])[],
  columns: readonly string[],
  bounds: { startColumn: number; endColumn: number },
): ParsedChartData {
  return callPivotEngine('domain.chartDataFromColumns', [
    source,
    columns,
    bounds,
  ]) as ParsedChartData
}

/// `'Sheet Name'!$B$2:$B$13` (chart `c:f` style) → sheet name + plain range.
/// A range is a cell, a cell range, a whole-column range (`$A:$A`) or a
/// whole-row range (`$1:$1`), the shapes Excel writes into `c:f`. Case
/// is accepted because parseAddress downstream is case-strict, so the range is
/// normalised here. A defined name names no sheet and stays null: rewriting
/// one would need the defined-names table, not a sheet rename.
export function splitSheetRef(ref: string): { sheetName: string; range: string } | null {
  return callPivotEngine('domain.splitSheetRef', [ref]) as {
    sheetName: string
    range: string
  } | null
}

/// Rewrites the sheet-name qualifier of a chart `c:f` reference, keeping the
/// raw range text (with its $ anchors) untouched.
export function renameRefSheet(ref: string, oldName: string, newName: string): string {
  return callPivotEngine('domain.renameRefSheet', [ref, oldName, newName]) as string
}

export interface CellBounds {
  startRow: number
  endRow: number
  startColumn: number
  endColumn: number
}

/// Does a chart series reference overlap an edited area on that sheet?
/// Drives the live chart↔data sync.
export function refIntersects(ref: string, sheetName: string, bounds: CellBounds): boolean {
  return callPivotEngine('domain.refIntersects', [ref, sheetName, bounds]) as boolean
}

export interface BuildChartVisualInput {
  readonly id: string
  readonly sheetId: string
  readonly sheetName: string
  readonly chartType:
    'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | 'scatter' | 'radar' | 'combo'
  readonly dataRange: string
  readonly title?: string | undefined
  readonly anchorCell?: string | undefined
  /// Columns of the dataRange to chart, first the labels then one series each
  /// (#2528). With them nothing is detected: the first row is the header and
  /// each named column is one series. Unset keeps the detected layout.
  readonly columns?: readonly string[] | undefined
  readonly values: readonly (readonly ChartGridValue[])[]
}

/// Shared AI add_chart assembly (demo adapter + lazy visual pipeline): header
/// and category column are detected from the data, matching the ribbon's
/// Insert Chart. The default anchor sits two columns right of the data.
export function buildChartVisual(input: BuildChartVisualInput): SheetVisual {
  return callPivotEngine('domain.buildChartVisual', [input]) as SheetVisual
}
