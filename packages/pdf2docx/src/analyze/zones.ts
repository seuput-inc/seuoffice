import type { Rect } from '../geometry'
import type { LineUnit } from './passes'
import { tablePass } from './engine'
import type { PageShapes, TableBlock, Stroke } from '../ir'

export interface DetectedZones {
  tables: TableBlock[]
  remainingUnits: LineUnit[]
  /** rule strokes consumed as table inside borders (keep away from decor) */
  consumedStrokes: Set<Stroke>
}

export function detectRuleSeparatedZones(
  units: readonly LineUnit[],
  shapes: PageShapes,
  claimedBoxes: readonly Rect[],
  opts: { pageWidthPt: number; pageHeightPt: number },
): DetectedZones {
  return tablePass('zones', units, shapes, claimedBoxes, opts.pageWidthPt, opts.pageHeightPt)
}
