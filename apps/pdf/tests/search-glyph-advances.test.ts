import {
  PDFDocument,
  PDFHexString,
  PDFString,
  StandardFonts,
  beginText,
  degrees,
  drawObject,
  endText,
  moveText,
  popGraphicsState,
  pushGraphicsState,
  setCharacterSpacing,
  setFontAndSize,
  showText,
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

/**
 * Six right-to-left lines (Hebrew, which pdf.js hands out reversed, so they never
 * match the glyphs drawn) and then '\uac00iiiiiiiiWW', all in one CID font without
 * an embedded program whose /W gives the syllable a full em and every other
 * glyph half of one.
 */
async function rtlThenCidFixture(lines = 6, overlap = false): Promise<Uint8Array> {
  const pdf = await PDFDocument.create()
  const page = pdf.addPage([300, 300])
  const ctx = pdf.context
  // CID 1 is U+AC00, 2 'i', 3 'W', 4 to 7 the Hebrew letters alef to dalet
  const chars = ['AC00', '0069', '0057', '05D0', '05D1', '05D2', '05D3']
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
        `${chars.length} beginbfchar`,
        ...chars.map((u, n) => `<${(n + 1).toString(16).padStart(4, '0')}> <${u}>`),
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
      W: [2, [500, 500, 500, 500, 500, 500]],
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
  const rtl = Array.from({ length: lines }, (_, n) => [
    beginText(),
    setFontAndSize(name, 20),
    // overlapping lines start where the CID line does
    moveText(20, overlap ? 100 : 260 - n * 24),
    showText(PDFHexString.of('0004000500060007')),
    endText(),
  ]).flat()
  page.pushOperators(
    ...rtl,
    beginText(),
    setFontAndSize(name, 20),
    moveText(20, 100),
    showText(PDFHexString.of(`0001${'0002'.repeat(8)}00030003`)),
    endText(),
  )
  return pdf.save()
}

describe('runs after right-to-left runs that do not match', () => {
  it('still get the glyph advances (six RTL lines, then a 1000/500 CID line)', async () => {
    const idx = await index(await rtlThenCidFixture())
    expect(idx[0]!.text).toContain('\uac00iiiiiiiiWW')
    // the syllable is a 20pt em and each 'i' half of one: 'WW' runs 120..140
    const [x1, x2] = wwOnLine(idx)
    expect(x1).toBeCloseTo(120, 3)
    expect(x2).toBeCloseTo(140, 3)
  })

  it('still get them when unmatched runs start at the same origin first (nine overlapping RTL lines)', async () => {
    const idx = await index(await rtlThenCidFixture(9, true))
    const rects = searchInIndex(idx, 'WW').flatMap((hit) => hit.rects)
    expect(rects).toHaveLength(1)
    expect(rects[0]![0]).toBeCloseTo(120, 3)
    expect(rects[0]![2]).toBeCloseTo(140, 3)
  })
})

describe('a page drawn at coordinates no PDF unit can hold', () => {
  it('is indexed at once, its runs on the estimate', async () => {
    // a damaged or hostile page: origin and size far beyond the safe integers
    const huge = 1e20
    const ops: [number, unknown[]][] = [
      [OPS.setFont, ['F', huge]],
      [OPS.beginText, []],
      [OPS.setTextMatrix, [[1, 0, 0, 1, huge, huge]]],
      [OPS.showText, [[...'abcd'].map((unicode) => ({ unicode, width: 500 }))]],
      [OPS.endText, []],
    ]
    const doc = fakeDoc(
      [{ str: 'abcd', transform: [huge, 0, 0, huge, huge, huge], width: 4 * huge, fontName: 'F' }],
      ops.map((o) => o[0]),
      ops.map((o) => o[1]),
    )
    const t0 = performance.now()
    const idx = await buildSearchIndex(doc)
    expect(performance.now() - t0).toBeLessThan(500)
    expect(idx[0]!.text).toBe('abcd')
    expect(idx[0]!.items[0]!.adv).toBeUndefined()
  })
})
