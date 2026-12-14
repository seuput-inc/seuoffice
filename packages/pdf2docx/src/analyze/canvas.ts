import { analyze } from './engine'
import type { IrPage, TextBlock } from '../ir'

export interface DocMeta {
  producer?: string
  creator?: string
}

export interface CanvasDocPrior {
  slideProducer: boolean
  /** share of pages with typical slide geometry (16:9 / 4:3 landscape) */
  slideSizeShare: number
  /** median per-page character count (whitespace excluded) */
  medianPageChars: number
  /** share of page joints that read like one flowing paragraph */
  continuityShare: number
  /** page-level canvas points required (lower = stronger prior) */
  pointsNeeded: number
}

export type PageLayoutClass = 'flow' | 'canvas' | 'scan'

export function isSlideProducer(meta: DocMeta): boolean {
  return analyze('slideProducer', meta)
}

export function isTexProducer(meta: DocMeta): boolean {
  return analyze('texProducer', meta)
}

export function isBeamerPageSize(widthPt: number, heightPt: number): boolean {
  return analyze('beamer', widthPt, heightPt)
}

export function isSlideSizedPage(widthPt: number, heightPt: number): boolean {
  return analyze('slideSize', widthPt, heightPt)
}

export function isSlideAspect(widthPt: number, heightPt: number): boolean {
  return analyze('slideAspect', widthPt, heightPt)
}

export function computeCanvasPrior(pages: IrPage[], meta: DocMeta): CanvasDocPrior {
  return analyze('prior', pages, meta)
}

export function classifyPage(page: IrPage, prior: CanvasDocPrior): PageLayoutClass {
  return analyze('classify', page, prior)
}

export function isNewsletterStrongPage(page: IrPage): boolean {
  return analyze('newsletter', page)
}

export function classifyPages(pages: IrPage[], meta: DocMeta): CanvasDocPrior {
  const { flags, prior } = analyze<{ flags: boolean[]; prior: CanvasDocPrior }>(
    'classifyPages',
    pages,
    meta,
  )
  pages.forEach((page, i) => {
    if (flags[i]) page.canvas = true
  })
  // footnotes were lifted off the page bottom for the flow path; a canvas
  // page (whether slide- or newsletter-admitted) pins blocks absolutely, so
  // the note text must return to the page — and its body anchors must not
  // reference a note that no longer exists in footnotes.xml. Word supplied
  // the numbering for w:footnoteReference anchors (their text was collapsed
  // to ''), so the marker digits are restored as literal superscript text and
  // prepended to the note body; anchors inside TABLE CELLS are cleared too.
  for (const page of pages) {
    if (page.canvas !== true || page.footnotes === undefined) continue
    const markerOf = new Map(page.footnotes.map((f) => [f.id, f.marker]))
    for (const f of page.footnotes) {
      const span = f.blocks[0]?.lines[0]?.spans[0]
      if (f.marker !== undefined && span !== undefined) span.text = `${f.marker} ${span.text}`
      page.blocks.push(...f.blocks)
    }
    const textBlocks: TextBlock[] = []
    for (const b of page.blocks) {
      if (b.kind === 'text') textBlocks.push(b)
      else if (b.kind === 'table')
        for (const row of b.rows) for (const cell of row) textBlocks.push(...cell.blocks)
    }
    for (const b of textBlocks) {
      for (const line of b.lines)
        for (const span of line.spans) {
          if (span.noteRef === undefined) continue
          const marker = markerOf.get(span.noteRef)
          if (span.text === '' && marker !== undefined) span.text = marker
          delete span.noteRef
        }
    }
    delete page.footnotes
  }
  return prior
}
