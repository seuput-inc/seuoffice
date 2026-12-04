import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import {
  PDFDocument,
  PDFHexString,
  PDFString,
  StandardFonts,
  beginText,
  endText,
  moveText,
  setFontAndSize,
  showText,
} from 'pdf-lib'
import { describe, expect, it } from 'vitest'
import { subsetTtf } from '../src/main/font-subset'
import { loadPdfium, saveDoc } from '../src/main/text-edit'
import { buildSearchIndex, searchInIndex } from '../src/renderer/search'

/**
 * A search hit in a line that mixes Hangul with Latin letters, digits and
 * spaces must cover the glyphs it found. Placing it by character count put the
 * box about one glyph to the left ('Budget 305' covered '행 Budget 30'),
 * because a Hangul glyph is about one and a half digits wide.
 */

const LINE = '검색어: 예산 집행 Budget 305 확인'
const SIZE = 20
const X0 = 60

/** Korean faces that ship with the repo (design templates, SIL OFL 1.1) */
const FONTS = ['GowunDodum-Regular.ttf', 'GowunBatang-Regular.ttf']
const fontFile = (name: string): Buffer =>
  readFileSync(join(__dirname, '..', '..', '..', 'packages', 'ui', 'template-fonts', name))

/** One line set in a subset of `font`, the way an exporter embeds it (PDFium authors it) */
async function lineFixture(font: Buffer): Promise<Uint8Array> {
  const sub = await subsetTtf(font, LINE)
  const m = (await loadPdfium()) as Awaited<ReturnType<typeof loadPdfium>> & {
    _FPDF_CreateNewDocument(): number
    _FPDFPage_New(doc: number, index: number, w: number, h: number): number
  }
  const doc = m._FPDF_CreateNewDocument()
  const page = m._FPDFPage_New(doc, 0, 595, 842)
  const fp = m._malloc(sub.length)
  m.HEAPU8.set(sub, fp)
  const handle = m._FPDFText_LoadFont(doc, fp, sub.length, 2, 1)
  m._free(fp)
  const obj = m._FPDFPageObj_CreateTextObj(doc, handle, SIZE)
  const t16 = Buffer.from(`${LINE}\0`, 'utf16le')
  const tp = m._malloc(t16.length)
  m.HEAPU8.set(t16, tp)
  expect(m._FPDFText_SetText(obj, tp)).toBeTruthy()
  m._free(tp)
  m._FPDFPageObj_Transform(obj, 1, 0, 0, 1, X0, 700)
  m._FPDFPage_InsertObject(page, obj)
  expect(m._FPDFPage_GenerateContent(page)).toBeTruthy()
  const bytes = saveDoc(m, doc)
  m._FPDF_ClosePage(page)
  m._FPDF_CloseDocument(doc)
  return bytes
}

/** The real left edge of each glyph of the line, from the advances pdf.js draws with */
async function glyphEdges(
  doc: import('pdfjs-dist').PDFDocumentProxy,
  itemX: number,
  itemW: number,
): Promise<number[]> {
  const { OPS } = await import('pdfjs-dist/legacy/build/pdf.mjs')
  const ops = await (await doc.getPage(1)).getOperatorList()
  const widths: number[] = []
  let text = ''
  for (let i = 0; i < ops.fnArray.length; i++) {
    if (ops.fnArray[i] !== OPS.showText) continue
    for (const g of ops.argsArray[i]![0] as ({ unicode: string; width: number } | number)[]) {
      if (typeof g === 'number') continue
      widths.push(g.width)
      text += g.unicode
    }
  }
  expect(text).toBe(LINE)
  const total = widths.reduce((a, b) => a + b, 0)
  const edges = [itemX]
  for (const w of widths) edges.push(edges[edges.length - 1]! + (itemW * w) / total)
  return edges
}

describe('search hits in a line mixing Hangul, Latin and digits', () => {
  for (const name of FONTS) {
    it(`cover the glyphs they found (${name})`, async () => {
      const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs')
      const doc = await getDocument({ data: await lineFixture(fontFile(name)) }).promise
      try {
        const index = await buildSearchIndex(doc)
        expect(index[0]!.text).toBe(LINE)
        const items = index[0]!.items
        expect(items).toHaveLength(1)
        const edges = await glyphEdges(doc, items[0]!.x, items[0]!.w)
        for (const query of ['집행', 'Budget 305', '확인']) {
          const hits = searchInIndex(index, query)
          expect(hits).toHaveLength(1)
          expect(hits[0]!.rects).toHaveLength(1)
          const [x1, , x2] = hits[0]!.rects[0]!
          const start = LINE.indexOf(query)
          const end = start + query.length
          // each edge lands on the real glyph edge: the placement reads the
          // advances the page draws with, not an estimate
          expect(Math.abs(x1 - edges[start]!), `${query} left`).toBeLessThan(SIZE * 0.001)
          expect(Math.abs(x2 - edges[end]!), `${query} right`).toBeLessThan(SIZE * 0.001)
        }
      } finally {
        await doc.loadingTask.destroy()
      }
    })
  }
})

describe('search hits in a fixed-pitch run', () => {
  it('land on the exact glyph cells (Courier 20pt)', async () => {
    const pdf = await PDFDocument.create()
    const page = pdf.addPage([300, 200])
    const courier = await pdf.embedFont(StandardFonts.Courier)
    page.drawText('iiiiiiiiWW', { x: 20, y: 100, size: 20, font: courier })
    const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs')
    const doc = await getDocument({ data: await pdf.save() }).promise
    try {
      const index = await buildSearchIndex(doc)
      const hits = searchInIndex(index, 'WW')
      expect(hits).toHaveLength(1)
      // Courier's glyphs are all 0.6 em: 'WW' starts after eight 12pt cells
      const [x1, , x2] = hits[0]!.rects[0]!
      expect(x1).toBeCloseTo(116, 3)
      expect(x2).toBeCloseTo(140, 3)
    } finally {
      await doc.loadingTask.destroy()
    }
  })
})

/**
 * A CID font whose /W gives the Hangul syllable a full em and Latin letters half
 * of one (the common 1000/500 layout of CJK fonts), set without an embedded
 * program: pdf.js styles it 'sans-serif', so only the widths the page draws
 * with tell where a glyph is.
 */
async function doubleWidthCidFixture(): Promise<Uint8Array> {
  const pdf = await PDFDocument.create()
  const page = pdf.addPage([300, 200])
  const ctx = pdf.context
  // CID 1 is U+AC00, 2 is 'i', 3 is 'W'
  const toUnicode = ctx.register(
    ctx.stream(
      [
        '/CIDInit /ProcSet findresource begin',
        '12 dict begin',
        'begincmap',
        '/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def',
        '/CMapName /Adobe-Identity-UCS def',
        '/CMapType 2 def',
        '1 begincodespacerange',
        '<0000> <FFFF>',
        'endcodespacerange',
        '3 beginbfchar',
        '<0001> <AC00>',
        '<0002> <0069>',
        '<0003> <0057>',
        'endbfchar',
        'endcmap',
        'CMapName currentdict /CMap defineresource pop',
        'end',
        'end',
      ].join('\n'),
    ),
  )
  const descriptor = ctx.register(
    ctx.obj({
      Type: 'FontDescriptor',
      FontName: 'DoubleWidthCid',
      Flags: 32,
      FontBBox: [0, -200, 1000, 800],
      ItalicAngle: 0,
      Ascent: 800,
      Descent: -200,
      CapHeight: 700,
      StemV: 80,
    }),
  )
  const cidFont = ctx.register(
    ctx.obj({
      Type: 'Font',
      Subtype: 'CIDFontType2',
      BaseFont: 'DoubleWidthCid',
      CIDSystemInfo: {
        Registry: PDFString.of('Adobe'),
        Ordering: PDFString.of('Identity'),
        Supplement: 0,
      },
      FontDescriptor: descriptor,
      DW: 1000,
      W: [2, [500, 500]],
    }),
  )
  const type0 = ctx.register(
    ctx.obj({
      Type: 'Font',
      Subtype: 'Type0',
      BaseFont: 'DoubleWidthCid',
      Encoding: 'Identity-H',
      DescendantFonts: [cidFont],
      ToUnicode: toUnicode,
    }),
  )
  const name = page.node.newFontDictionary('DoubleWidthCid', type0)
  page.pushOperators(
    beginText(),
    setFontAndSize(name, 20),
    moveText(20, 100),
    showText(PDFHexString.of(`0001${'0002'.repeat(8)}00030003`)),
    endText(),
  )
  return pdf.save()
}

describe('search hits in a run of a CID font with full- and half-width glyphs', () => {
  it('land where the font widths put the glyphs (1000/500, 20pt)', async () => {
    const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs')
    const doc = await getDocument({ data: await doubleWidthCidFixture() }).promise
    try {
      const index = await buildSearchIndex(doc)
      expect(index[0]!.text).toBe('\uac00iiiiiiiiWW')
      const hits = searchInIndex(index, 'WW')
      expect(hits).toHaveLength(1)
      // one 20pt em for the syllable and eight 10pt half-ems put 'WW' at 20 + 20 + 80
      const [x1, , x2] = hits[0]!.rects[0]!
      expect(x1).toBeCloseTo(120, 3)
      expect(x2).toBeCloseTo(140, 3)
    } finally {
      await doc.loadingTask.destroy()
    }
  })
})
