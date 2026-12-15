/**
 * Local OCR recovery for scanned pages (no text layer + a page-covering
 * image). The recognition engine is caller-supplied and platform-specific
 * (macOS Vision, Windows.Media.Ocr, ONNX models…) — this module owns only the
 * conversion policy: confidence gates, coordinate mapping, and PdfChar
 * synthesis, so the recovered lines flow through the exact same layout
 * analysis (columns / tables / paragraphs) as a digital text layer.
 *
 * OCR is strictly additive: pages with a real text layer never enter this
 * path (digital extraction beats recognition), and any doubt — engine
 * failure, too little text, low confidence, empty analysis — falls back to
 * today's behavior, the full-page bitmap export.
 */
import { analyzePage, type ListSeq } from './analyze'
import type { ExtractedPage } from './extract'
import type { Rect } from './geometry'
import type { IrPage, PdfChar } from './ir'
import { convert } from './convert'

/** one recognized character; box normalized to 0–1, origin bottom-left, y up */
export interface OcrChar {
  text: string
  box: Rect
}

/** one recognized text line */
export interface OcrLine {
  text: string
  /** engine confidence, 0–1 */
  confidence: number
  /** normalized box (0–1 of page size, origin bottom-left, y up) */
  box: Rect
  /** per-char boxes when the engine provides them (better geometry) */
  chars?: OcrChar[]
}

/** one page's recognition output */
export interface OcrRecognition {
  lines: OcrLine[]
  /**
   * near-white pixel share of the page render (0–1), when the engine can
   * measure it. Document scans are paper-dominated; photos are not — below
   * the gate the page stays an image even if it contains incidental text
   * (signs, UI labels, captions).
   */
  paperShare?: number
}

/**
 * Synchronous recognition engine: page render PNG in, recognition out.
 * `null` means the engine is unavailable or failed — the page falls back to
 * its bitmap. A helper-binary engine uses spawnSync.
 */
export type OcrEngine = (
  png: Uint8Array,
  page: { widthPt: number; heightPt: number },
) => OcrRecognition | null

/**
 * The recognition the conversion pipeline awaits: a synchronous engine, or
 * one answered later (native OCR asked by message from a worker).
 */
export type PageOcr = (
  png: Uint8Array,
  page: { widthPt: number; heightPt: number },
) => OcrRecognition | null | Promise<OcrRecognition | null>

export function ocrLinesToChars(lines: OcrLine[], widthPt: number, heightPt: number): PdfChar[] {
  return convert('ocrChars', lines, widthPt, heightPt)
}

export interface OcrPageResult {
  page: IrPage
  /** mean line confidence of the kept lines */
  confidence: number
}

/**
 * Recognise a scanned page: synchronously with a synchronous engine, as a
 * promise with one that answers later. A throw or a rejection is no
 * recognition: the page keeps its bitmap fallback.
 *
 * @param hiRender optional higher-resolution render fed to the engine only
 * (recognition quality rises with dpi; the fallback render stays as-is)
 */
export function recognizeScannedPage(
  extracted: ExtractedPage,
  engine: PageOcr,
  hiRender?: { data: Uint8Array },
): OcrRecognition | null | Promise<OcrRecognition | null> {
  const render = hiRender ?? extracted.render
  if (!render) return null
  let answer: OcrRecognition | null | Promise<OcrRecognition | null>
  try {
    answer = engine(render.data, { widthPt: extracted.widthPt, heightPt: extracted.heightPt })
  } catch {
    return null
  }
  return answer instanceof Promise ? answer.catch(() => null) : answer
}

/**
 * Recover a scanned page's text from its recognition. Returns the
 * re-analyzed page, or null when any gate fails (caller keeps the bitmap
 * fallback exactly as before).
 */
export function tryOcrScannedPage(
  extracted: ExtractedPage,
  recognition: OcrRecognition | null,
  listSeq?: ListSeq,
): OcrPageResult | null {
  if (!recognition) return null
  const recovered = convert<[PdfChar[], number] | null>(
    'ocr',
    recognition,
    extracted.widthPt,
    extracted.heightPt,
  )
  if (!recovered) return null
  const [chars, meanConfidence] = recovered
  const synthetic: ExtractedPage = {
    ...extracted,
    chars,
    // the page-covering scan bitmap is superseded by the recovered text; other
    // artwork on a scanned page lives inside that bitmap, so nothing to keep
    images: [],
    paths: [],
    scanned: false,
    degraded: false,
    degradedReason: undefined,
    render: undefined,
    bgRender: undefined,
    textLost: false,
    badUnicodeRatio: 0,
  }
  const page = analyzePage(synthetic, { listSeq })
  if (page.scanned || page.degraded) return null
  page.ocrRecovered = true
  return { page, confidence: meanConfidence }
}
