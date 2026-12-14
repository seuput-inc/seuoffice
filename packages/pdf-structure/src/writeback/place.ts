import { structure } from '../structure'
import type { Rect } from '../tree/types'
import type { Layout, Measurer } from './layout'

export interface PlanBlock {
  /** translation unit key */
  key: string
  text: string
  /** one box per part, display space */
  boxes: Rect[]
  /** page of each box */
  pages: number[]
  /** source size, points */
  size: number
  /** baseline-to-baseline distance as a multiple of the size */
  lineHeight: number
  align: 'left' | 'center'
  font: Measurer
  /** uniform-size group */
  group: string
  /** a single-box block that may grow into free space */
  expandable: boolean
  /**
   * the area the block's ink stays in, a drawing for its labels: it grows
   * inside it, sideways around its center first
   */
  container?: Rect
  /**
   * other box sets to try at each size before a smaller one (a table
   * paragraph's whole area, when its source top leaves too little room)
   */
  alternatives?: Rect[][]
}

export interface PageSpace {
  /** text objects on the page (display space) */
  text: Rect[]
  /** paths, images and forms on the page (display space) */
  shapes: Rect[]
  /** extent of the page's text: a block never grows past it */
  content: Rect
}

export interface Placement {
  layout: Layout
  /** the boxes the layout ran through (grown when it needed room) */
  boxes: Rect[]
}

function advances(font: Measurer, text: string) {
  return {
    ascent: font.ascent,
    descent: font.descent,
    widths: Object.fromEntries([...new Set(text + ' ')].map((c) => [c, font.measure(c)])),
  }
}

export function inkOf(layout: Layout, font: Measurer): Rect[] {
  return structure('writeback.ink', {
    layout,
    font: advances(font, layout.lines.map((l) => l.text).join('')),
  })
}

export function placeBlocks(
  blocks: readonly PlanBlock[],
  spaces: ReadonlyMap<number, PageSpace>,
  floor: number,
): Map<string, Placement | null> {
  const placements = structure<(Placement | null)[]>('writeback.place', {
    blocks: blocks.map((block, font) => ({ ...block, font })),
    fonts: blocks.map((b) => advances(b.font, b.text)),
    spaces: [...spaces],
    floor,
  })
  return new Map(blocks.map((b, i) => [b.key, placements[i] ?? null]))
}
