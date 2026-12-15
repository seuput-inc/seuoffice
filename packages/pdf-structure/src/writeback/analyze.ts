/**
 * Read-only page analysis for the writeback: which source text objects
 * belong to which tree block, and where scanned text lines sit.
 *
 * Every text object is owned by at most one tree block — the smallest block
 * box holding the object's center — and translated or not, every text block
 * claims its objects, so writing one block never takes another's text away.
 * Objects are recorded by their index in the page's object list, which is
 * stable when the same bytes are opened again for writing.
 */
import { withAlloc } from '../../../pdf2docx/src/extract/pdfium'
import { structure } from '../structure'
import type { Rect } from '../tree/types'
import {
  FPDF_PAGEOBJ_TEXT,
  INVISIBLE_RENDER_MODES,
  objectBounds,
  objectFillColor,
  type PageFrame,
  type Rgb,
  type WritebackPdfium,
} from './pdfium'

export interface TextObjectInfo {
  /** index in the page's top-level object list */
  index: number
  /** display space */
  bounds: Rect
  text: string
  /** median char font size, points */
  size: number
  /** display-space baselines of its chars */
  baselines: number[]
  color: Rgb
  invisible: boolean
  /** chars advance downward, or the text is turned off the horizontal */
  vertical: boolean
}

/** Code point, display origin, scaled size and angle as returned by PDFium. */
type Glyph = [number, number, number, number, number]
interface PageTextObjects {
  objects: (Pick<TextObjectInfo, 'index' | 'bounds' | 'color' | 'invisible'> & {
    glyphs: Glyph[]
  })[]
  formChars: Glyph[]
}

/**
 * Vertical scale of a char's matrix: FPDFText_GetFontSize reports the
 * nominal `Tf` size, and the text and graphics matrices scale it into page
 * space (`1 Tf` under a 12× text matrix is 12pt; browsers print 16 × 0.75).
 * pdf2docx measures sizes the same way.
 */
function charScale(m: WritebackPdfium, textPage: number, index: number, mx: number): number {
  if (!m._FPDFText_GetMatrix(textPage, index, mx)) return 1
  const base = mx >> 2
  const s = Math.hypot(m.HEAPF32[base + 2]!, m.HEAPF32[base + 3]!)
  return s > 0 ? s : 1
}

/** text objects of a page with their text, geometry and paint */
export function readTextObjects(
  m: WritebackPdfium,
  page: number,
  frame: PageFrame,
): PageTextObjects {
  const count = m._FPDFPage_CountObjects(page)
  if (count > 250_000) throw new RangeError('too many PDF page objects')
  const indexOf = new Map<number, number>()
  for (let i = 0; i < count; i++) {
    const obj = m._FPDFPage_GetObject(page, i)
    if (obj && m._FPDFPageObj_GetType(obj) === FPDF_PAGEOBJ_TEXT) indexOf.set(obj, i)
  }

  const acc = new Map<number, { handle: number; glyphs: Glyph[] }>()
  const formChars: Glyph[] = []
  const textPage = m._FPDFText_LoadPage(page)
  if (textPage) {
    try {
      const n = m._FPDFText_CountChars(textPage)
      if (n > 200_000) throw new RangeError('too many PDF page glyphs')
      // two doubles (char origin), then six floats (char matrix)
      withAlloc(m, 40, (p) => {
        const mx = p + 16
        for (let i = 0; i < n; i++) {
          const obj = m._FPDFText_GetTextObject(textPage, i)
          if (!obj) continue
          const cp = m._FPDFText_GetUnicode(textPage, i)

          m._FPDFText_GetCharOrigin(textPage, i, p, p + 8)
          const [x, y] = frame.toDisplay(m.HEAPF64[p >> 3]!, m.HEAPF64[(p >> 3) + 1]!)
          const index = indexOf.get(obj)
          const size = m._FPDFText_GetFontSize(textPage, i) * charScale(m, textPage, i, mx)
          const glyph: Glyph = [
            cp,
            x,
            y,
            size,
            m._FPDFText_GetCharAngle(textPage, i) + frame.angleDelta,
          ]
          if (index === undefined) formChars.push(glyph)
          else {
            const group = acc.get(index) ?? { handle: obj, glyphs: [] }
            group.glyphs.push(glyph)
            acc.set(index, group)
          }
        }
      })
    } finally {
      m._FPDFText_ClosePage(textPage)
    }
  }
  const objects: PageTextObjects['objects'] = []
  for (const [index, { handle, glyphs }] of acc) {
    const bounds = objectBounds(m, handle)
    if (!bounds) continue
    objects.push({
      index,
      bounds: frame.rectToDisplay(bounds),
      glyphs,
      color: objectFillColor(m, handle) ?? [0, 0, 0],
      invisible: INVISIBLE_RENDER_MODES.has(m._FPDFTextObj_GetTextRenderMode(handle)),
    })
  }
  return { objects, formChars }
}

/** display-space bounds of the page's top-level objects other than text (paths, images, forms) */
export function readShapeBounds(m: WritebackPdfium, page: number, frame: PageFrame): Rect[] {
  const out: Rect[] = []
  const count = m._FPDFPage_CountObjects(page)
  for (let i = 0; i < count; i++) {
    const obj = m._FPDFPage_GetObject(page, i)
    if (!obj || m._FPDFPageObj_GetType(obj) === FPDF_PAGEOBJ_TEXT) continue
    const b = objectBounds(m, obj)
    if (b) out.push(frame.rectToDisplay(b))
  }
  return out
}

export interface Owner {
  /** tree block id */
  id: string
  box: Rect
}

export interface CellText {
  key: string
  text: string
  /**
   * the paragraph's share of its cell (the whole cell for a one-paragraph
   * cell), from the cell boxes the PDF analysis found; absent for AI tables
   */
  area?: Rect
}

export interface CellPlacement {
  objects: TextObjectInfo[]
  box: Rect
  /** the paragraph's whole area, for text that needs more room than `box` */
  area?: Rect
}

export function adoptHyphens(
  objects: readonly TextObjectInfo[],
  owners: readonly Owner[],
  owned: Map<string, TextObjectInfo[]>,
): Set<TextObjectInfo> {
  const taken = new Set([...owned.values()].flat())
  const candidates = objects.filter((o) => !taken.has(o))
  const selected = structure<(number | null)[]>('writeback.adopt', { objects: candidates, owners })
  const adopted = new Set<TextObjectInfo>()
  selected.forEach((owner, i) => {
    if (owner === null) return
    const id = owners[owner]!.id
    const o = candidates[i]!
    owned.set(id, [...(owned.get(id) ?? []), o])
    adopted.add(o)
  })
  return adopted
}

export function placeCellsByArea(
  objects: readonly TextObjectInfo[],
  cells: readonly (CellText & { area: Rect })[],
): Map<string, CellPlacement | 'shared'> {
  return new Map(
    structure<[string, CellPlacement | 'shared'][]>('writeback.cells', { objects, cells }),
  )
}
