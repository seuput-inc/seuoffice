import type { NewTableGridOptions } from '../../../pptx-engine/src/insert'
import { convert } from '../convert'
import type { Rect } from '../geometry'
import type { TableBlock } from '../ir'

export interface PageMapper {
  rect(box: Rect): { x: number; y: number; cx: number; cy: number }
  len(pt: number): number
  scale: number
}

export function tableGridOptions(block: TableBlock, m: PageMapper): NewTableGridOptions {
  const grid = convert<NewTableGridOptions>('pptxTable', block, m.scale, m.rect(block.box))
  grid.colWidthsEmu = grid.colWidthsEmu.map((n) => m.len(n))
  grid.rowHeightsEmu = grid.rowHeightsEmu.map((n) => m.len(n))
  if (grid.border) grid.border.widthEmu = m.len(grid.border.widthEmu)
  for (const row of grid.cells)
    for (const cell of row) {
      const margin = cell.marginsEmu
      if (margin)
        for (const side of ['l', 'r', 't', 'b'] as const) margin[side] = m.len(margin[side] ?? 0)
    }
  return grid
}
