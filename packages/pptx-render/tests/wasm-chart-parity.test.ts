import type { ChartModel } from '@seuoffice/pptx-engine'
import { it, expect } from 'vitest'
import { buildChartNode } from '../src/build-chart'
import { HeuristicMetrics } from '../src/metrics'
import { buildChartNode as reference } from '../../../tools/pptx-diff/reference/render/build-chart'
import { HeuristicMetrics as ReferenceMetrics } from '../../../tools/pptx-diff/reference/render/metrics'
import { GATE_METRICS } from '../../../tools/pptx-diff/parity/gate-host'

const box = {
  x: 0,
  y: 0,
  w: 612,
  h: 393,
  centerX: 306,
  centerY: 196.5,
  rotationDeg: 0,
  flipH: false,
  flipV: false,
}
const vp = { widthPx: 1280, heightPx: 720, scale: 1 }
const series = [
  { name: 'Alpha', values: [4, 7, 3, 9], marker: true },
  { name: 'Beta', values: [3, 2, 8, 1] },
]
const categories = ['Q1', 'Q2', 'Q3', 'Q4']
const data = { series, categories }
const stage = { rotX: 15, rotY: 20, gapDepthPct: 150, serAxLabels: true }
const models: ChartModel[] = [
  {
    kind: 'line',
    ...data,
    legendPos: 't',
    title: 'Quarterly results',
    valAxis: { gridColor: '#123456', gridDash: true },
  },
  { kind: 'bar', ...data, barDir: 'bar', legendPos: 'r', dataLabels: true },
  { kind: 'bar', ...data, barDir: 'col', grouping: 'percentStacked', dataLabels: true },
  {
    kind: 'bar',
    categories,
    series: [
      { values: [-3, 5, 8, 1] },
      { values: [2, 1, 3, 4], plotKind: 'line', secondaryAxis: true },
    ],
    valAxis2: { title: 'Right' },
  },
  { kind: 'area', ...data, grouping: 'stacked', catAxis: { reversed: true } },
  { kind: 'pie', categories, series: [{ values: [4, 3, 2, 1] }], legendPos: 'b' },
  { kind: 'bar', ...data, bar3D: { ...stage, rAngAx: true, depthPct: 100 } },
  { kind: 'area', ...data, area3D: stage },
  {
    kind: 'line',
    ...data,
    dataTable: { showKeys: true, horzBorder: true, vertBorder: true, outline: true },
  },
  {
    kind: 'pie',
    categories,
    series: [{ values: [4, 3, 2, 1] }],
    ofPie: { splitPos: 2, secondPieSize: 75, gapWidth: 150 },
  },
  { kind: 'line', ...data, valAxis: { logBase: 10, minorGridAuto: true }, legendPos: 'r' },
  { kind: 'radar', ...data, radarStyle: 'filled' },
  { kind: 'scatter', ...data, scatterStyle: 'lineMarker' },
  { kind: 'funnel', categories, series: [{ values: [8, 6, 4, 2] }] },
  {
    kind: 'sunburst',
    categories,
    series: [{ values: [4, 3, 2, 1] }],
    sunburst: { levels: [categories, ['H1', 'H1', 'H2', 'H2']], sizes: [4, 3, 2, 1] },
  },
]
it.each(models)(
  'preserves the $kind drawing for native and host text measurements (%#)',
  (model) => {
    for (const [metrics, original] of [
      [new HeuristicMetrics(), new ReferenceMetrics()],
      [GATE_METRICS, GATE_METRICS],
    ] as const) {
      const expected = reference('r', 's', model, box, vp, original)
      expect(expected).not.toBeNull()
      expect(buildChartNode('r', 's', model, box, vp, metrics)).toEqual(expected)
    }
  },
)
