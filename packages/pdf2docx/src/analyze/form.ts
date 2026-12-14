import type { Rect } from '../geometry'
import type { LineUnit } from './passes'
import { tablePass, analyze } from './engine'
import type { PageShapes, TableBlock, Stroke } from '../ir'

export interface DetectedFormTables {
  tables: TableBlock[]
  /** units that stay in the regular flow */
  remainingUnits: LineUnit[]
}

export function detectFormTables(
  units: readonly LineUnit[],
  shapes: PageShapes,
  excludeBoxes: readonly Rect[] = [],
): DetectedFormTables {
  const { tables, remainingUnits } = tablePass('form', units, shapes, excludeBoxes)
  return { tables, remainingUnits }
}

export function detectCheckboxSquares(strokes: readonly Stroke[]): Rect[] {
  return analyze('checkboxes', strokes)
}
