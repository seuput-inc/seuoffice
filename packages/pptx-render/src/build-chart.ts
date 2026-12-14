import { renderCall } from './wasm'
import type { ChartModel } from '@seuoffice/pptx-engine'
import type { ChartRenderNode } from './render-tree'
import type { PlacedBox, Viewport } from './coords'
import { HeuristicMetrics, type FontMetricsProvider } from './metrics'
import type { MediaResolver } from './fill'

export function buildChartNode(
  id: string,
  sourceId: string,
  model: ChartModel,
  box: PlacedBox,
  vp: Viewport,
  metrics: FontMetricsProvider,
  media?: MediaResolver,
): ChartRenderNode | null {
  const measure =
    metrics.measure === HeuristicMetrics.prototype.measure
      ? undefined
      : metrics.measure.bind(metrics)
  const drawing = renderCall<Omit<ChartRenderNode, 'id' | 'sourceId' | 'type' | 'box'> | undefined>(
    'buildChartNode',
    [model, box, vp.scale, measure, media],
    ['', '', '', 'measure', 'media'],
  )
  return drawing ? { id, sourceId, type: 'chart', box, ...drawing } : null
}

export function rotatedLabelOrigin(
  cx: number,
  y: number,
  w: number,
  size: number,
  inside: boolean,
): { x: number; y: number } {
  return renderCall('rotatedLabelOrigin', [cx, y, w, size, inside])
}

/** Trim to `maxW` with a trailing ellipsis (PowerPoint's rotated-label overflow). */
export function truncateToWidth(
  text: string,
  maxW: number,
  measure: (t: string) => number,
): string {
  return renderCall('truncateToWidth', [text, maxW, measure], ['', '', 'measure'])
}

/** cap="all" upper-cases at display time (PowerPoint keeps the authored text). */
export function applyCaps(text: string, caps: boolean | undefined): string {
  return renderCall('applyCaps', [text, caps])
}

export function logTicks(
  posDataMin: number,
  dataMax: number,
  explicitMin: number | undefined,
  explicitMax: number | undefined,
  base: number,
): { min: number; max: number; ticks: number[] } {
  return renderCall('logTicks', [posDataMin, dataMax, explicitMin, explicitMax, base])
}

/** Minor positions of a log axis: 2..base-1 multiples of every decade inside the range. */
export function logMinors(min: number, max: number, base: number): number[] {
  return renderCall('logMinors', [min, max, base])
}
