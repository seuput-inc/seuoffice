import type { Rect } from '../geometry'
import type { LineUnit } from './passes'
import { tablePass } from './engine'
import type { PageShapes, TableBlock } from '../ir'

export interface DetectedStreamTables {
  tables: TableBlock[]
  /** units that stay in the regular flow */
  remainingUnits: LineUnit[]
}

export interface StreamOptions {
  /** landscape slide: rerun over vast-valley regions with strong-grid gates (P16 E) */
  slideRegions?: boolean
  /** cell-data mode: pair wide-gutter key-value rows across generous leading */
  relaxKeyValue?: boolean
}

export function detectStreamTables(
  units: readonly LineUnit[],
  shapes: PageShapes,
  latticeBoxes: readonly Rect[] = [],
  opts: StreamOptions = {},
): DetectedStreamTables {
  const { tables, remainingUnits } = tablePass(
    'stream',
    units,
    shapes,
    latticeBoxes,
    opts.slideRegions ?? false,
    opts.relaxKeyValue ?? false,
  )
  return { tables, remainingUnits }
}
