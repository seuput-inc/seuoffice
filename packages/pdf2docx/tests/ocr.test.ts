/** Local OCR recovery for scanned pages: policy gates, char synthesis, and
 * the pipeline integration (src/ocr.ts). The engine itself is faked — the
 * real platform engines (Vision helper) are exercised by eval scripts. */
import { parseDocx } from '@seuoffice/docx-engine'
import { describe, expect, it, vi } from 'vitest'
import { convertPdfToDocx } from '../src'
import type { ExtractedPage } from '../src/extract'
import {
  ocrLinesToChars,
  recognizeScannedPage,
  tryOcrScannedPage,
  type OcrEngine,
  type OcrLine,
  type OcrRecognition,
  type PageOcr,
} from '../src/ocr'
import { buildScannedPdf } from './helpers/fixtures'
import { loadPdfium } from './helpers/wasm'

/** normalized line box helper: y measured from the bottom, 0–1 */
const nbox = (x0: number, y0: number, x1: number, y1: number) => ({ x0, y0, x1, y1 })

const CJK_LINE: OcrLine = {
  text: '扫描件文字识别测试',
  confidence: 0.9,
  box: nbox(0.1, 0.85, 0.55, 0.88),
}
const LATIN_LINE: OcrLine = {
  text: 'Recovered by local OCR engine',
  confidence: 0.95,
  box: nbox(0.1, 0.8, 0.6, 0.82),
}

function scannedExtractedPage(over: Partial<ExtractedPage> = {}): ExtractedPage {
  return {
    index: 0,
    widthPt: 612,
    heightPt: 792,
    rotation: 0,
    chars: [],
    images: [],
    paths: [],
    degraded: false,
    scanned: true,
    hasStructTree: false,
    vectorRegions: [],
    badUnicodeRatio: 0,
    render: { data: new Uint8Array([1]), mime: 'image/png', pixelWidth: 612, pixelHeight: 792 },
    ...over,
  }
}

describe('ocrLinesToChars', () => {
  it('synthesizes CJK chars with a shared baseline and em-sized advances', () => {
    const chars = ocrLinesToChars([CJK_LINE], 612, 792)
    expect(chars).toHaveLength(9)
    // all chars share the line baseline
    expect(new Set(chars.map((c) => c.originY)).size).toBe(1)
    // x advances are monotonic and cover the line box
    for (let i = 1; i < chars.length; i++) {
      expect(chars[i]!.box.x0).toBeGreaterThanOrEqual(chars[i - 1]!.box.x0)
    }
    expect(chars[0]!.box.x0).toBeCloseTo(0.1 * 612, 5)
    expect(chars[chars.length - 1]!.box.x1).toBeCloseTo(0.55 * 612, 5)
    // CJK line height ≈ font size
    const lineH = (0.88 - 0.85) * 792
    expect(chars[0]!.fontSize).toBeGreaterThan(lineH * 0.8)
    expect(chars[0]!.fontSize).toBeLessThanOrEqual(lineH)
    expect(chars[0]!.script).toBe('cjk')
  })

  it('emits spaces as real glyphs so word gaps survive the line builder', () => {
    const chars = ocrLinesToChars([LATIN_LINE], 612, 792)
    expect(chars.map((c) => c.text).join('')).toBe('Recovered by local OCR engine')
    const space = chars[9]!
    expect(space.text).toBe(' ')
    expect(space.box.x1).toBeGreaterThan(space.box.x0)
  })

  it('anchors word segments to engine boxes, falls back when partial', () => {
    // two words with a wide real gap: 'ab' at 100..200, 'cd' at 500..600 —
    // the gap must survive as a space glyph spanning it (form label vs value)
    const withBoxes: OcrLine = {
      text: 'ab cd',
      confidence: 1,
      box: nbox(0.1, 0.5, 0.6, 0.52),
      chars: [
        { text: 'a', box: nbox(0.1, 0.5, 0.15, 0.52) },
        { text: 'b', box: nbox(0.14, 0.5, 0.2, 0.52) }, // overlaps 'a' (Vision does this)
        { text: ' ', box: nbox(0, 0, 0, 0) },
        { text: 'c', box: nbox(0.5, 0.5, 0.55, 0.52) },
        { text: 'd', box: nbox(0.55, 0.5, 0.6, 0.52) },
      ],
    }
    const chars = ocrLinesToChars([withBoxes], 1000, 1000)
    expect(chars.map((c) => c.text).join('')).toBe('ab cd')
    // glyph boxes are monotone and non-overlapping despite overlapping input
    for (let i = 1; i < chars.length; i++) {
      expect(chars[i]!.box.x0).toBeGreaterThanOrEqual(chars[i - 1]!.box.x1 - 1e-6)
    }
    // the word gap spans between the segment anchors
    const space = chars[2]!
    expect(space.text).toBe(' ')
    expect(space.box.x0).toBeCloseTo(200, 3)
    expect(space.box.x1).toBeCloseTo(500, 3)

    // a zero-width box on a non-space glyph invalidates the whole set
    const partial: OcrLine = {
      ...withBoxes,
      text: 'ab',
      chars: [
        { text: 'a', box: nbox(0.1, 0.5, 0.15, 0.52) },
        { text: 'b', box: nbox(0, 0, 0, 0) },
      ],
    }
    const fallback = ocrLinesToChars([partial], 1000, 1000)
    expect(fallback).toHaveLength(2)
    // distributed evenly across the whole line box instead (weights equal)
    expect(fallback[1]!.box.x1).toBeCloseTo(600, 3)
  })
})

describe('tryOcrScannedPage gates', () => {
  it('recovers a page from good lines', () => {
    const result = tryOcrScannedPage(scannedExtractedPage(), {
      lines: [CJK_LINE, LATIN_LINE],
      paperShare: 0.95,
    })
    expect(result).not.toBeNull()
    expect(result!.page.ocrRecovered).toBe(true)
    expect(result!.page.scanned).toBe(false)
    expect(result!.page.render).toBeUndefined()
    expect(result!.confidence).toBeCloseTo(0.925, 3)
  })

  it.each<[string, OcrRecognition | null]>([
    ['engine failure', null],
    ['no lines', { lines: [] }],
    ['low mean confidence', { lines: [{ ...CJK_LINE, confidence: 0.4 }] }],
    [
      'too few chars (photo with stray text)',
      { lines: [{ ...CJK_LINE, text: '路牌', confidence: 0.9 }] },
    ],
    ['a photo page (low paper share)', { lines: [CJK_LINE, LATIN_LINE], paperShare: 0.1 }],
    [
      'a photo on a white backdrop (tiny text coverage)',
      {
        lines: [
          { ...CJK_LINE, text: '产品图片说明文字', box: { x0: 0.4, y0: 0.1, x1: 0.48, y1: 0.11 } },
        ],
        paperShare: 0.9,
      },
    ],
  ])('falls back to the bitmap on %s', (_name, recognition) => {
    expect(tryOcrScannedPage(scannedExtractedPage(), recognition)).toBeNull()
  })

  it('drops sub-threshold lines but keeps the rest', () => {
    const result = tryOcrScannedPage(scannedExtractedPage(), {
      lines: [CJK_LINE, { ...LATIN_LINE, confidence: 0.1 }],
    })
    expect(result).not.toBeNull()
    expect(result!.confidence).toBeCloseTo(0.9, 3)
  })
})

describe('recognizeScannedPage', () => {
  const good: OcrRecognition = { lines: [CJK_LINE, LATIN_LINE], paperShare: 0.95 }

  it('awaits an engine answered later', async () => {
    const engine: PageOcr = async () => good
    expect(await recognizeScannedPage(scannedExtractedPage(), engine)).toBe(good)
  })

  it('has no recognition when the engine throws or rejects', async () => {
    const throws: OcrEngine = () => {
      throw new Error('helper crashed')
    }
    const rejects: PageOcr = async () => {
      throw new Error('native OCR request failed')
    }
    expect(await recognizeScannedPage(scannedExtractedPage(), throws)).toBeNull()
    expect(await recognizeScannedPage(scannedExtractedPage(), rejects)).toBeNull()
  })

  it('requires a page render', async () => {
    const engine = vi.fn<OcrEngine>(() => good)
    expect(
      await recognizeScannedPage(scannedExtractedPage({ render: undefined }), engine),
    ).toBeNull()
    expect(engine).not.toHaveBeenCalled()
  })
})

describe('pipeline integration', () => {
  it('converts a scanned page to editable text with an OCR engine', async () => {
    const pdfium = await loadPdfium()
    const engine: OcrEngine = () => ({ lines: [CJK_LINE, LATIN_LINE], paperShare: 0.95 })
    const result = await convertPdfToDocx(await buildScannedPdf(), {
      pdfium,
      renderScale: 1,
      ocr: engine,
    })
    expect(result.pageResults[0]!.status).toBe('ocr')
    expect(result.pageResults[0]!.confidence).toBeCloseTo(0.925, 3)
    expect(result.warnings.some((w) => /recovered via local OCR/.test(w))).toBe(true)
    expect(result.scannedDocument).toBe(false)
    const parsed = await parseDocx(result.docx)
    const text = JSON.stringify(parsed.blocks)
    expect(text).toContain('扫描件文字识别测试')
    expect(text).toContain('Recovered')
    expect(parsed.blocks.filter((b) => b.type === 'image')).toHaveLength(0)
  })

  it('never re-degrades an OCR-recovered page via the P4 confidence floor', async () => {
    // invariant guarded by !page.ocrRecovered in the fidelity floor: however
    // noisy the recognized text scores in the analyze layer, a page reported
    // as 'ocr' must actually ship editable text, never a bitmap fallback
    const noisy = '�'.repeat(12)
    const engine: OcrEngine = () => ({
      lines: [
        { text: noisy, confidence: 0.9, box: nbox(0.1, 0.85, 0.55, 0.88) },
        { text: noisy, confidence: 0.9, box: nbox(0.1, 0.845, 0.55, 0.875) },
        CJK_LINE,
      ],
      paperShare: 0.95,
    })
    const result = await convertPdfToDocx(await buildScannedPdf(), {
      pdfium: await loadPdfium(),
      renderScale: 1,
      ocr: engine,
    })
    expect(result.pageResults[0]!.status).toBe('ocr')
    const parsed = await parseDocx(result.docx)
    // the page must actually BE editable text — no full-page image fallback
    expect(parsed.blocks.filter((b) => b.type === 'image')).toHaveLength(0)
    expect(JSON.stringify(parsed.blocks)).toContain('扫描件文字识别测试')
  })

  it('keeps the bitmap fallback when the engine finds nothing', async () => {
    const pdfium = await loadPdfium()
    const result = await convertPdfToDocx(await buildScannedPdf(), {
      pdfium,
      renderScale: 1,
      ocr: () => null,
    })
    expect(result.pageResults[0]!.status).toBe('scanned')
    const parsed = await parseDocx(result.docx)
    expect(parsed.blocks.filter((b) => b.type === 'image')).toHaveLength(1)
  })

  it('recovers and lazily falls back across multi-page scanned PDFs with an async OCR engine', async () => {
    const { PDFDocument } = await import('pdf-lib')
    const single = await PDFDocument.load(await buildScannedPdf())
    const multi = await PDFDocument.create()
    for (let i = 0; i < 3; i++) {
      const [page] = await multi.copyPages(single, [0])
      multi.addPage(page)
    }
    const bytes = await multi.save()
    const pdfium = await loadPdfium()
    const seenSizes: number[] = []
    let call = 0
    const engine: PageOcr = async (png) => {
      const index = call++
      seenSizes.push(png.length)
      await new Promise((resolve) => setTimeout(resolve, 10))
      if (index === 1) return null
      return {
        lines: [
          {
            text: `Recovered page ${index + 1} text via async OCR`,
            confidence: 0.94,
            box: nbox(0.1, 0.8, 0.7, 0.84),
          },
        ],
        paperShare: 0.95,
      }
    }
    const { extractIrDocument } = await import('../src/pipeline')
    const ir = await extractIrDocument(bytes, { pdfium, renderScale: 1, ocr: engine })
    expect(seenSizes).toHaveLength(3)
    expect(seenSizes.every((len) => len > 0)).toBe(true)
    expect(ir.pageResults.map((r) => r.status)).toEqual(['ocr', 'scanned', 'ocr'])
    // Page 2 fell back lazily and still carries its scale-1 fallback bitmap render.
    expect(ir.irPages[1]!.render?.data.length).toBeGreaterThan(0)
    expect(ir.irPages[0]!.ocrRecovered).toBe(true)
    expect(ir.irPages[2]!.ocrRecovered).toBe(true)
  })

  it('still invokes sync and async OCR with lower-scale render when scale-3 allocation fails', async () => {
    const bytes = await buildScannedPdf()
    const basePdfium = await loadPdfium()
    const failHiRes = () => {
      let lowerScaleAllocations = 0
      const wrapped = new Proxy(basePdfium, {
        get(target, prop, receiver) {
          if (prop === '_FPDFBitmap_Create') {
            return (w: number, h: number, alpha: number) => {
              // Reject scale-3 full-page allocation (~1836x2376), allow scale-1 (~612x792).
              if (w > 1000 || h > 1000) return 0
              lowerScaleAllocations++
              return target._FPDFBitmap_Create(w, h, alpha)
            }
          }
          return Reflect.get(target, prop, receiver)
        },
      })
      return { wrapped, allocations: () => lowerScaleAllocations }
    }
    const { extractIrDocument } = await import('../src/pipeline')

    // Sync OCR recovery path
    const syncCase = failHiRes()
    const syncOcr = vi.fn<OcrEngine>(() => ({ lines: [CJK_LINE, LATIN_LINE], paperShare: 0.95 }))
    const syncIr = await extractIrDocument(bytes, {
      pdfium: syncCase.wrapped,
      renderScale: 1,
      ocr: syncOcr,
    })
    expect(syncOcr).toHaveBeenCalledTimes(1)
    expect(syncIr.pageResults[0]!.status).toBe('ocr')
    expect(syncCase.allocations()).toBe(1)

    // Async OCR recovery path + fallback reuse path
    const asyncRecover = failHiRes()
    const asyncOcr = vi.fn<PageOcr>(async () => ({
      lines: [CJK_LINE, LATIN_LINE],
      paperShare: 0.95,
    }))
    const asyncIr = await extractIrDocument(bytes, {
      pdfium: asyncRecover.wrapped,
      renderScale: 1,
      ocr: asyncOcr,
    })
    expect(asyncOcr).toHaveBeenCalledTimes(1)
    expect(asyncIr.pageResults[0]!.status).toBe('ocr')
    expect(asyncRecover.allocations()).toBe(1)

    const asyncFallback = failHiRes()
    const nullOcr = vi.fn<PageOcr>(async () => null)
    const fallbackIr = await extractIrDocument(bytes, {
      pdfium: asyncFallback.wrapped,
      renderScale: 1,
      ocr: nullOcr,
    })
    expect(nullOcr).toHaveBeenCalledTimes(1)
    expect(fallbackIr.pageResults[0]!.status).toBe('scanned')
    expect(fallbackIr.irPages[0]!.render?.data.length).toBeGreaterThan(0)
    // Lower-scale fallback render must be reused instead of rendered twice.
    expect(asyncFallback.allocations()).toBe(1)
  })

  it('does not misclassify a 1-char editable page as scanned when image bitmap decode fails', async () => {
    const { PDFDocument, StandardFonts } = await import('pdf-lib')
    const { encodeRgbaPng } = await import('../src/extract/png')
    const doc = await PDFDocument.create()
    const page = doc.addPage([612, 792])
    const png = encodeRgbaPng(new Uint8Array([255, 255, 255, 255]), 1, 1)
    const embedded = await doc.embedPng(png)
    page.drawImage(embedded, { x: 0, y: 0, width: 612, height: 792 })
    const font = await doc.embedFont(StandardFonts.Helvetica)
    page.drawText('A', { x: 72, y: 700, size: 12, font })
    const bytes = await doc.save()

    const basePdfium = await loadPdfium()
    const wrapped = new Proxy(basePdfium, {
      get(target, prop, receiver) {
        if (prop === '_FPDFImageObj_GetRenderedBitmap') {
          return () => 0
        }
        return Reflect.get(target, prop, receiver)
      },
    })
    const { extractIrDocument } = await import('../src/pipeline')
    const ocr = vi.fn<PageOcr>(async () => ({ lines: [LATIN_LINE], paperShare: 0.95 }))
    const ir = await extractIrDocument(bytes, { pdfium: wrapped, renderScale: 1, ocr })
    expect(ir.pageResults[0]!.status).toBe('ok')
    expect(ir.irPages[0]!.scanned).toBe(false)
    expect(ocr).not.toHaveBeenCalled()
    expect(JSON.stringify(ir.irPages[0]!.blocks)).toContain('A')
  })

  it('preserves scanned detection and OCR for a clipped scaled Form XObject image', async () => {
    const {
      PDFDocument,
      PDFName,
      pushGraphicsState,
      popGraphicsState,
      concatTransformationMatrix,
      drawObject,
    } = await import('pdf-lib')
    const { encodeRgbaPng } = await import('../src/extract/png')
    const doc = await PDFDocument.create()
    const page = doc.addPage([612, 792])
    const rgba = new Uint8Array(128 * 128 * 4).fill(255)
    const png = encodeRgbaPng(rgba, 128, 128)
    const embedded = await doc.embedPng(png)
    // Embed the 128x128 image at a 1x1 unit matrix inside a Form XObject, then
    // clip and scale the Form XObject so horizontal 10%-35% covers the full 612x792 page.
    const formStream = doc.context.formXObject(
      [
        pushGraphicsState(),
        concatTransformationMatrix(1, 0, 0, 1, 0, 0),
        drawObject('Im0'),
        popGraphicsState(),
      ],
      {
        BBox: [0, 0, 1, 1],
        Resources: { XObject: { Im0: embedded.ref } },
      },
    )
    const formRef = doc.context.register(formStream)
    const formName = page.node.newXObject('Fm0', formRef)
    const contentStream = doc.context.flateStream(
      `q 0 0 612 792 re W n 2448 0 0 792 -244.8 0 cm /${formName.decodeText()} Do Q`,
    )
    page.node.set(PDFName.of('Contents'), doc.context.register(contentStream))
    const bytes = await doc.save()

    const pdfium = await loadPdfium()
    const { extractIrDocument } = await import('../src/pipeline')
    const ocr = vi.fn<PageOcr>(async () => null)
    const ir = await extractIrDocument(bytes, { pdfium, renderScale: 1, ocr })
    expect(ocr).toHaveBeenCalledTimes(1)
    expect(ir.pageResults[0]!.status).toBe('scanned')
    expect(ir.irPages[0]!.scanned).toBe(true)
    expect(ir.irPages[0]!.render?.data.length).toBeGreaterThan(0)
  })
})
