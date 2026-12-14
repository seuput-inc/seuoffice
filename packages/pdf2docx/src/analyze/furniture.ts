import { analyze } from './engine'
import type { PdfChar } from '../ir'

export interface FurniturePage {
  index: number
  heightPt: number
  chars: readonly PdfChar[]
  skip?: boolean
}

export interface FurnitureHf {
  band: 'top' | 'bottom'
  /** representative text; HF_PAGE_MARK marks the PAGE field position */
  text: string
  pageNo: boolean
  fontSizePt: number
  fontFamily: string
  bold: boolean
  italic: boolean
  /** hex RRGGBB */
  color: string
  /** representative ink span (pt, page coords) */
  x0: number
  x1: number
  /** baseline distance from the hugged page edge (pt) */
  edgeDistPt: number
  /** the slot repeats on the document's first text page too */
  coversFirstPage: boolean
}

export interface FurnitureResult {
  /** chars to drop, per input page (same order); empty sets where nothing matched */
  drop: Array<Set<PdfChar>>
  /** dropped line count (for the conversion warning) */
  droppedLines: number
  /** slots re-emittable as real docx headers/footers (P17) */
  hf: FurnitureHf[]
}

export const HF_PAGE_MARK = '\uE001'

export function detectFurniture(
  pages: readonly FurniturePage[],
  { keepUnemitted = false }: { keepUnemitted?: boolean } = {},
): FurnitureResult {
  const result = analyze<Omit<FurnitureResult, 'drop'> & { drop: number[][] }>(
    'furniture',
    pages.map((p) => ({ ...p, degraded: p.skip })),
    keepUnemitted,
  )
  return {
    ...result,
    drop: result.drop.map((ids, i) => new Set(ids.map((id) => pages[i]!.chars[id]!))),
  }
}
