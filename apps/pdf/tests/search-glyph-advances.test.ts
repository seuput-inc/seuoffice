import {
  PDFDocument,
  StandardFonts,
  degrees,
  drawObject,
  popGraphicsState,
  pushGraphicsState,
  setCharacterSpacing,
} from 'pdf-lib'
import { OPS } from 'pdfjs-dist/legacy/build/pdf.mjs'
import type { PDFDocumentProxy } from 'pdfjs-dist'
import { describe, expect, it } from 'vitest'
import { buildSearchIndex, searchInIndex } from '../src/renderer/search'

/**
 * Search hits are placed by the advances of the glyphs a page draws, read off
 * its operator list and matched to the text content runs. The match must take
 * the right glyphs for each run, and each glyph's advance must be the one
 * pdf.js draws it with.
 */

/** Helvetica at 20pt: 'i' is 222/1000 em and 'W' 944/1000 */
const I = 4.44
const W = 18.88

async function index(bytes: Uint8Array) {
  const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs')
  const doc = await getDocument({ data: bytes }).promise
  try {
    return await buildSearchIndex(doc)
  } finally {
    await doc.loadingTask.destroy()
  }
}

/** The box of the 'WW' hit on the horizontal line at y 100 */
function wwOnLine(idx: Awaited<ReturnType<typeof index>>): [number, number] {
  const rects = searchInIndex(idx, 'WW')
    .flatMap((hit) => hit.rects)
    .filter((r) => Math.abs(r[1] - 100) < 1)
  expect(rects).toHaveLength(1)
  return [rects[0]![0], rects[0]![2]]
}

describe('placing hits by the glyphs drawn', () => {
  it('does not give a run the glyphs of a rotated run before it with the same text', async () => {
    const pdf = await PDFDocument.create()
    const page = pdf.addPage([300, 300])
    const courier = await pdf.embedFont(StandardFonts.Courier)
    const helvetica = await pdf.embedFont(StandardFonts.Helvetica)
    page.drawText('iiiiiiiiWW', { x: 250, y: 40, size: 20, font: courier, rotate: degrees(90) })
    page.drawText('iiiiiiiiWW', { x: 20, y: 100, size: 20, font: helvetica })
    const [x1, x2] = wwOnLine(await index(await pdf.save()))
    // Helvetica's widths, not Courier's 12pt cells
    expect(x1).toBeCloseTo(20 + 8 * I, 3)
    expect(x2).toBeCloseTo(20 + 8 * I + 2 * W, 3)
  })

  it('keeps the character spacing a form XObject sets inside the form', async () => {
    const pdf = await PDFDocument.create()
    const page = pdf.addPage([300, 300])
    const helvetica = await pdf.embedFont(StandardFonts.Helvetica)
    const ctx = pdf.context
    const form = ctx.register(
      ctx.stream('BT /F1 12 Tf 4 Tc 20 200 Td (form) Tj ET', {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 300, 300],
        Resources: { Font: { F1: helvetica.ref } },
      }),
    )
    page.pushOperators(drawObject(page.node.newXObject('Fm', form)))
    page.drawText('iiiiiiiiWW', { x: 20, y: 100, size: 20, font: helvetica })
    const [x1, x2] = wwOnLine(await index(await pdf.save()))
    // the form's 4 Tc ends with the form (its implicit q ... Q)
    expect(x1).toBeCloseTo(20 + 8 * I, 3)
    expect(x2).toBeCloseTo(20 + 8 * I + 2 * W, 3)
  })

  it('leaves the spacing after the last glyph out of the run (2 Tc)', async () => {
    const pdf = await PDFDocument.create()
    const page = pdf.addPage([300, 300])
    const helvetica = await pdf.embedFont(StandardFonts.Helvetica)
    page.pushOperators(pushGraphicsState(), setCharacterSpacing(2))
    page.drawText('iiiiiiiiWW', { x: 20, y: 100, size: 20, font: helvetica })
    page.pushOperators(popGraphicsState())
    const [x1, x2] = wwOnLine(await index(await pdf.save()))
    // every glyph but the last is followed by 2pt
    expect(x1).toBeCloseTo(20 + 8 * (I + 2), 3)
    expect(x2).toBeCloseTo(20 + 8 * (I + 2) + W + 2 + W, 3)
  })
})

/** A document of one page whose text content and operator list are given */
function fakeDoc(
  items: { str: string; transform: number[]; width: number; fontName: string }[],
  fnArray: number[],
  argsArray: unknown[][],
): PDFDocumentProxy {
  const page = {
    getTextContent: async () => ({ items, styles: {} }),
    getOperatorList: async () => ({ fnArray, argsArray }),
    commonObjs: {
      get: (_id: string, callback: (font: unknown) => void) =>
        callback({ fontMatrix: [0.001, 0, 0, 0.001, 0, 0] }),
    },
    cleanup: () => true,
  }
  return { numPages: 1, getPage: async () => page } as unknown as PDFDocumentProxy
}

/** One horizontal line of 10pt glyphs, 500/1000 em each, at (x, y) */
function line(text: string, x: number, y: number) {
  return {
    ops: [
      [OPS.beginText, []],
      [OPS.setTextMatrix, [[1, 0, 0, 1, x, y]]],
      [OPS.showText, [[...text].map((unicode) => ({ unicode, width: 500 }))]],
      [OPS.endText, []],
    ] as [number, unknown[]][],
    item: { str: text, transform: [10, 0, 0, 10, x, y], width: text.length * 5, fontName: 'F' },
  }
}

describe('matching runs to a page whose glyphs do not match them', () => {
  it('takes time linear in the glyphs', async () => {
    // right-to-left runs come out of pdf.js reversed: no run starts where it is drawn
    const lines = Array.from({ length: 2000 }, (_, n) =>
      line('abcd', 10, 1000 - (n % 100) * 10 + Math.floor(n / 100)),
    )
    const ops: [number, unknown[]][] = [[OPS.setFont, ['F', 10]], ...lines.flatMap((l) => l.ops)]
    const items = lines.map((l) => ({ ...l.item, str: 'dcba' }))
    const doc = fakeDoc(
      items,
      ops.map((o) => o[0]),
      ops.map((o) => o[1]),
    )
    const t0 = performance.now()
    const idx = await buildSearchIndex(doc)
    const elapsed = performance.now() - t0
    expect(idx[0]!.items).toHaveLength(2000)
    expect(idx[0]!.items.every((it) => it.adv === undefined)).toBe(true)
    expect(elapsed).toBeLessThan(150)
  })

  it('keeps finite boxes when pdf.js gives a run or a glyph no width', async () => {
    const good = line('abcd', 10, 100)
    const noGlyphWidth = line('efgh', 10, 80)
    ;(noGlyphWidth.ops[2]![1][0] as { width: number }[])[1]!.width = NaN
    const noRunWidth = line('ijkl', 10, 60)
    noRunWidth.item.width = NaN
    const all = [good, noGlyphWidth, noRunWidth]
    const ops: [number, unknown[]][] = [[OPS.setFont, ['F', 10]], ...all.flatMap((l) => l.ops)]
    const idx = await buildSearchIndex(
      fakeDoc(
        all.map((l) => l.item),
        ops.map((o) => o[0]),
        ops.map((o) => o[1]),
      ),
    )
    // the run that matched lands on its glyphs exactly
    expect(searchInIndex(idx, 'cd')[0]!.rects[0]).toEqual([20, 100, 30, 110])
    // the one with a glyph pdf.js could not measure keeps the estimate, in its own box
    const [x1, , x2] = searchInIndex(idx, 'gh')[0]!.rects[0]!
    expect(Number.isFinite(x1) && Number.isFinite(x2)).toBe(true)
    expect(x1).toBeGreaterThanOrEqual(10)
    expect(x2).toBeLessThanOrEqual(30)
    // and a run with no width places no box at all
    expect(searchInIndex(idx, 'kl')).toEqual([])
  })
})
