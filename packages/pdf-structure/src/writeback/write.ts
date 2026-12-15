/**
 * writeTranslatedPdf: a copy of the source PDF with each translated block's
 * text written over its own place (spec §8, translated PDF).
 *
 * Three steps. Reading (the source opened read-only): every page's text
 * objects are tied to their tree blocks, scanned pages get their OCR lines,
 * colors are sampled. Planning: fonts are found and subset, each block's
 * translation is wrapped and fitted into its boxes. Writing (the source
 * opened again): the planned objects are removed, scan lines painted over,
 * the translation drawn, and the result saved as a new document. The input
 * bytes are only ever copied.
 */
import { PdfLoadError, withPdfDocument } from '../../../pdf2docx/src/extract'
import { encodeRgbaPng } from '../../../pdf2docx/src/extract/png'
import { translationUnits } from '../translate/result'
import { textUnits } from '../tree/derive'
import { TreePayload } from '../tree/payload'
import { PageRangeError } from '../tree/extract'
import type { Rect } from '../tree/types'
import { structure, structureSamples } from '../structure'
import { readShapeBounds, readTextObjects } from './analyze'
import { checkedFont, createSubsetter, defaultWritebackFontLocator } from './font'
import { writeBilingualPdf } from './bilingual'
import {
  FPDF_FILLMODE_ALTERNATE,
  FPDF_FONT_TRUETYPE,
  FPDF_TEXTRENDERMODE_FILL_STROKE,
  PageFrame,
  asWritebackPdfium,
  renderPageBitmap,
  saveDocument,
  utf16Ptr,
  type PageBitmap,
  type Rgb,
  type WritebackPdfium,
} from './pdfium'

import {
  MIN_FONT_SCALE,
  WritebackEncryptedError,
  type WritebackOptions,
  type WritebackResult,
  type WritebackReport,
} from './types'
const OCR_RENDER_SCALE = 3
const SAMPLE_RENDER_SCALE = 2
const BOLD_STROKE_EM = 0.03

interface Request {
  page: number
  active: boolean
  kept: unknown
  scan: boolean
}
interface SampledPart {
  sample?: { required: boolean; ink: Rect; backgrounds: Rect[] }
  paints: { rect: Rect; color: Rgb }[]
  color: Rgb
  scan: boolean
}
interface Reading {
  page: number
  space?: unknown
  kept?: unknown
  parts: [string, (SampledPart | string)[]][]
}

/** Sample all scan and form regions with one bitmap transfer per page. */
function sampleColors(reading: Reading, bitmap: () => PageBitmap | null): void {
  const pending = reading.parts.flatMap(([, parts]) =>
    parts.flatMap((part, i) =>
      typeof part === 'string' || !part.sample ? [] : [{ part, sample: part.sample, parts, i }],
    ),
  )
  if (!pending.length) return
  const b = bitmap()
  if (!b) {
    for (const { sample, parts, i, part } of pending) {
      if (sample.required) parts[i] = 'text-in-form'
      delete part.sample
    }
    return
  }
  const { rgba, ...dimensions } = b
  const colors = structureSamples<[Rgb, Rgb[]][]>(rgba, {
    ...dimensions,
    samples: pending.map((p) => p.sample),
  })
  pending.forEach(({ part, sample }, i) => {
    const [ink, backgrounds] = colors[i]!
    part.paints = sample.backgrounds.map((rect, j) => ({ rect, color: backgrounds[j]! }))
    part.scan = true
    part.color = ink
    delete part.sample
  })
}

function readPage(m: WritebackPdfium, page: number, req: Request, o: WritebackOptions): Reading {
  const frame = new PageFrame(m, page)
  const extent = { x0: 0, y0: 0, x1: frame.widthPt, y1: frame.heightPt }
  let bitmap: PageBitmap | null | undefined
  let reading: Reading
  if (req.scan) {
    bitmap = o.ocr ? renderPageBitmap(m, page, frame, OCR_RENDER_SCALE) : null
    let lines: unknown = []
    if (o.ocr && bitmap) {
      const png = encodeRgbaPng(bitmap.rgba, bitmap.width, bitmap.height)
      try {
        lines = o.ocr(png, { widthPt: frame.widthPt, heightPt: frame.heightPt })?.lines ?? []
      } catch {
        lines = []
      }
    }
    reading = structure('writeback.scan', { ...req, extent, lines })
  } else {
    reading = structure('writeback.read', {
      ...req,
      extent,
      ...readTextObjects(m, page, frame),
      shapes: readShapeBounds(m, page, frame),
    })
  }
  sampleColors(reading, () => (bitmap ??= renderPageBitmap(m, page, frame, SAMPLE_RENDER_SCALE)))
  reading.page = req.page
  return reading
}

function readPages(
  m: WritebackPdfium,
  pdf: Uint8Array,
  requests: Request[],
  o: WritebackOptions,
): Reading[] {
  return withPdfDocument(m, pdf, (doc) =>
    requests.map((req) => {
      checkAbort(o.signal)
      if (req.kept || !req.active) return { page: req.page, kept: req.kept, parts: [] }
      const page = m._FPDF_LoadPage(doc, req.page - 1)
      if (!page) throw new Error(`could not load page ${req.page}`)
      try {
        return readPage(m, page, req, o)
      } finally {
        m._FPDF_ClosePage(page)
      }
    }),
  )
}

interface DrawLine {
  text: string
  x: number
  y: number
  size: number
  color: Rgb
  bold: boolean
  face: number
}

interface PageOps {
  remove: number[]
  paints: { rect: Rect; color: Rgb }[]
  lines: DrawLine[]
}

function abortError(signal: AbortSignal): Error {
  const reason: unknown = signal.reason
  if (reason instanceof Error) return reason
  const err = new Error('translated PDF writing aborted')
  err.name = 'AbortError'
  return err
}

function checkAbort(signal: AbortSignal | undefined): void {
  if (signal?.aborted) throw abortError(signal)
}

/** page count of the source, refusing encrypted documents */
function openSource(m: WritebackPdfium, pdf: Uint8Array): number {
  try {
    return withPdfDocument(m, pdf, (doc) => {
      if (m._FPDF_GetSecurityHandlerRevision(doc) !== -1) throw new WritebackEncryptedError()
      const count = m._FPDF_GetPageCount(doc)
      if (count <= 0) throw new PdfLoadError('corrupt', 0)
      return count
    })
  } catch (err) {
    if (err instanceof PdfLoadError && err.code === 'password-required') {
      throw new WritebackEncryptedError()
    }
    throw err
  }
}

/**
 * Write the translation into a copy of `pdf`. Throws WritebackEncryptedError
 * for an encrypted source and PdfLoadError when it cannot be opened.
 */
export async function writeTranslatedPdf(
  pdf: Uint8Array,
  o: WritebackOptions,
): Promise<WritebackResult> {
  checkAbort(o.signal)
  const m = asWritebackPdfium(o.pdfium)
  if (o.translated.variant !== 'translated' || !o.translated.targetLanguage) {
    throw new TypeError('`translated` must be a translated tree (buildTranslatedTree)')
  }
  const lang = o.translated.targetLanguage
  if (pdf.length > 512 << 20) throw new RangeError('writeback input too large')
  const pageCount = openSource(m, pdf)
  if (o.pages) {
    const bad = o.pages.filter((p) => !Number.isInteger(p) || p < 1 || p > pageCount)
    if (bad.length > 0) throw new PageRangeError(pageCount, `page ${bad.join(', ')}`)
  }
  const selected = new Set(o.pages ?? o.tree.pages.map((p) => p.page))

  const { units, requests } = structure<{ units: unknown; requests: Request[] }>(
    'writeback.index',
    {
      ...new TreePayload().encode(o.tree),
      selected: [...selected],
      lang,
      count: pageCount,
      units: translationUnits(o.tree, { pages: selected }),
      translated: textUnits(o.translated),
    },
  )
  const readings = readPages(m, pdf, requests, o)
  const ready = structure<{ writable: { text: string }[] }>('writeback.prepare', {
    units,
    readings: readings.map(({ page, kept, parts }) => ({ page, kept, parts })),
  })
  const { writable } = ready
  // fonts: one face for everything when one covers it, else per block
  const locate = o.fontLocator ?? defaultWritebackFontLocator
  const faces: Buffer[] = []
  const faceText: string[] = []
  const faceOf = new Map<{ text: string }, number>()
  let fontBytes = 0
  const faceIndex = (bytes: Buffer): number => {
    let i = faces.indexOf(bytes)
    if (i < 0) {
      fontBytes += bytes.length
      if (faces.length >= 512 || bytes.length > 36 << 20 || fontBytes > 128 << 20)
        throw new RangeError('writeback font limit exceeded')
      i = faces.push(bytes) - 1
      faceText.push('')
    }
    return i
  }
  const allText = [
    ...new Set([
      ...writable
        .map((w) => w.text)
        .join('')
        .replace(/\n/g, ''),
    ]),
  ].join('')
  const shared = allText ? checkedFont(locate(allText, lang), allText) : null
  for (const w of writable) {
    const text = w.text.replace(/\n/g, '')
    const bytes = shared ?? checkedFont(locate(text, lang), text)
    if (!bytes) continue
    const i = faceIndex(bytes)
    faceOf.set(w, i)
    faceText[i] += text
  }
  checkAbort(o.signal)
  const subset = faces.length > 0 ? await createSubsetter(o.hbSubsetWasm) : null
  const embedded: (Buffer | null)[] = faces.map((f, i) => {
    try {
      return subset!(f, [...new Set(faceText[i]! + ' ')].join(''))
    } catch {
      return null
    }
  })

  const fonts = faces.map((f, i) =>
    embedded[i]
      ? structure('writeback.metrics', {
          bytes: f.toString('base64'),
          text: [...new Set(faceText[i])].join(''),
        })
      : null,
  )
  const { ops, report } = structure<{ ops: [number, PageOps][]; report: WritebackReport }>(
    'writeback.finish',
    {
      ready,
      fonts,
      faces: writable.map((w) => faceOf.get(w)),
      floor: o.minFontScale ?? MIN_FONT_SCALE,
      lang,
      widths: o.tree.pages.map((p) => [p.page, p.widthPt]),
      spaces: readings.filter((r) => r.space).map((r) => [r.page, r.space]),
    },
  )
  const written = writePages(
    m,
    pdf,
    requests.map((r) => r.page),
    new Map(ops),
    embedded,
    o,
  )
  checkAbort(o.signal)
  return { pdf: o.bilingual ? writeBilingualPdf(m, pdf, written) : written, report }
}

// ── writing ──

function writePages(
  m: WritebackPdfium,
  pdf: Uint8Array,
  pages: number[],
  ops: Map<number, PageOps>,
  embedded: (Buffer | null)[],
  o: WritebackOptions,
): Uint8Array {
  return withPdfDocument(m, pdf, (doc) => {
    const fonts = new Map<number, number>()
    const fontFor = (face: number): number => {
      let font = fonts.get(face)
      if (font === undefined) {
        const bytes = embedded[face]!
        const ptr = m._malloc(bytes.length)
        if (!ptr) throw new Error('PDFium font allocation failed')
        try {
          m.HEAPU8.set(bytes, ptr)
          font = m._FPDFText_LoadFont(doc, ptr, bytes.length, FPDF_FONT_TRUETYPE, 1)
        } finally {
          m._free(ptr)
        }
        if (!font) throw new Error('PDFium could not load the embedded font')
        fonts.set(face, font)
      }
      return font
    }
    let done = 0
    for (const pageNo of pages) {
      checkAbort(o.signal)
      const op = ops.get(pageNo)
      if (op) writePage(m, doc, pageNo, op, fontFor)
      done++
      o.onProgress?.(done, pages.length, pageNo)
    }
    checkAbort(o.signal)
    return saveDocument(m, doc)
  })
}

function writePage(
  m: WritebackPdfium,
  doc: number,
  pageNo: number,
  op: PageOps,
  fontFor: (face: number) => number,
): void {
  const page = m._FPDF_LoadPage(doc, pageNo - 1)
  if (!page) throw new Error(`could not load page ${pageNo}`)
  try {
    const frame = new PageFrame(m, page)
    const handles: number[] = []
    const count = m._FPDFPage_CountObjects(page)
    if (count > 250_000) throw new RangeError('too many PDF page objects')
    for (let i = 0; i < count; i++) handles.push(m._FPDFPage_GetObject(page, i))
    for (const i of op.remove) {
      const obj = handles[i]
      if (obj && m._FPDFPage_RemoveObject(page, obj)) m._FPDFPageObj_Destroy(obj)
    }
    for (const { rect, color } of op.paints) {
      const r = frame.rectToUser(rect)
      const path = m._FPDFPageObj_CreateNewRect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0)
      if (!path) continue
      m._FPDFPageObj_SetFillColor(path, color[0], color[1], color[2], 255)
      m._FPDFPath_SetDrawMode(path, FPDF_FILLMODE_ALTERNATE, 0)
      m._FPDFPage_InsertObject(page, path)
    }
    const [a, b, c, d] = frame.textAxes()
    const matrix = m._malloc(24)
    if (!matrix) throw new Error('PDFium matrix allocation failed')
    try {
      for (const line of op.lines) {
        const obj = m._FPDFPageObj_CreateTextObj(doc, fontFor(line.face), line.size)
        if (!obj) throw new Error('PDFium could not create a text object')
        let text = 0
        try {
          text = utf16Ptr(m, line.text)
          if (!m._FPDFText_SetText(obj, text))
            throw new Error('PDFium could not set the translated text')
        } catch (err) {
          m._FPDFPageObj_Destroy(obj)
          throw err
        } finally {
          if (text) m._free(text)
        }
        const [e, f] = frame.toUser(line.x, line.y)
        m.HEAPF32.set([a, b, c, d, e, f], matrix >> 2)
        m._FPDFPageObj_SetMatrix(obj, matrix)
        const [r, g, bl] = line.color
        m._FPDFPageObj_SetFillColor(obj, r, g, bl, 255)
        if (line.bold) {
          m._FPDFTextObj_SetTextRenderMode(obj, FPDF_TEXTRENDERMODE_FILL_STROKE)
          m._FPDFPageObj_SetStrokeColor(obj, r, g, bl, 255)
          m._FPDFPageObj_SetStrokeWidth(obj, line.size * BOLD_STROKE_EM)
        }
        m._FPDFPage_InsertObject(page, obj)
      }
    } finally {
      m._free(matrix)
    }
    if (!m._FPDFPage_GenerateContent(page)) throw new Error(`could not rewrite page ${pageNo}`)
  } finally {
    m._FPDF_ClosePage(page)
  }
}
