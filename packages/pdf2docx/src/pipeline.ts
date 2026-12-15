/**
 * Shared PDF → IR pipeline (P25): the extract → furniture-dedup → analyze →
 * confidence-downgrade loop that used to live inside convertPdfToDocx, split
 * out so the PPTX exporter consumes the exact same IR without duplicating the
 * conversion policy. Pure and synchronous — rebuild layers stay per-format.
 */
import { analyzePage } from './analyze'
import { classifyPages } from './analyze/canvas'
import { detectFurniture, type FurnitureHf, type FurnitureResult } from './analyze/furniture'
import type { ListSeq } from './analyze/passes'
import {
  extractPage,
  PdfLoadError,
  readDocMetadata,
  renderPageByIndexPng,
  renderPageWithoutTextPng,
  withPdfDocumentAsync,
} from './extract'
import type { ExtractedPage, PdfiumModule } from './extract'
import type { IrPage, PageBlock, PageRender, TextBlock } from './ir'
import type { Rect } from './geometry'
import { analyze, pathsOf } from './analyze/engine'
import { recognizeScannedPage, tryOcrScannedPage, type OcrRecognition, type PageOcr } from './ocr'

export interface ConvertOptions {
  /** initialized @embedpdf/pdfium module (see package header comment) */
  pdfium: PdfiumModule
  onProgress?: (page: number, total: number) => void
  /** raster scale for fallback page renders (pixels per point), default 2 */
  renderScale?: number
  /** user password for encrypted PDFs (P22); load failures throw PdfLoadError */
  password?: string
  /**
   * local OCR engine for scanned pages (platform-supplied; see src/ocr.ts).
   * Only pages with NO usable text layer enter the OCR path; every gate
   * failure keeps today's full-page-image fallback.
   */
  ocr?: PageOcr
  /**
   * cell-data mode (xlsx exporter): the output carries data rows, not a page
   * facsimile, so bitmap fallbacks are pure loss. Keeps text covered by
   * vector-illustration regions (no rasterization) and ships text-bearing
   * pages instead of degrading them for layout-fidelity reasons.
   */
  cellData?: boolean
  /**
   * absolute-layout mode (pptx exporter): every block lands at its measured
   * coordinates, so flow-only signals (overlapping blocks) never lower the
   * page confidence, and a graphics-lost page keeps its text editable over a
   * text-free render of the page instead of collapsing to one bitmap.
   */
  absoluteLayout?: boolean
}

/** per-page conversion outcome (P4): lets callers surface degraded/scanned pages */
export interface PageResult {
  /** 1-based page number */
  page: number
  /** 'ok' = fully converted; 'degraded'/'scanned' = exported as a full-page
   * image; 'ocr' = scanned page recovered as editable text via local OCR */
  status: 'ok' | 'degraded' | 'scanned' | 'ocr'
  /** machine-readable degrade reason, e.g. 'bad-tounicode' | 'low-confidence' */
  reason?: string
  /** aggregated layout confidence (absent on scanned pages); on 'ocr' pages
   * this is the recognition confidence */
  confidence?: number
}

/** analyzed document IR plus the bookkeeping both rebuild layers need */
export interface IrDocument {
  irPages: IrPage[]
  warnings: string[]
  pageResults: PageResult[]
  furnitureHf: FurnitureHf[]
}

const DEGRADED_LABEL: Record<string, string> = {
  'bad-tounicode': 'unreliable text encoding (bad ToUnicode map)',
  rotated: 'rotated page',
  'vertical-text': 'vertical or rotated text',
  'low-confidence': 'low layout confidence',
  'content-lost': 'content could not be recovered',
  'graphics-lost': 'graphical content could not be recovered',
}

export function authoredInkBoxes(extracted: ExtractedPage): Rect[] {
  return analyze('ink', { ...extracted, paths: pathsOf(extracted.paths) })
}

function keepTextOverUnderlay(page: IrPage, underlay: PageRender): void {
  page.bgRender = underlay
  delete page.bgColor
  delete page.bgPanels
  delete page.decorImages
  delete page.shapes
  const textOnly = (blocks: PageBlock[]): PageBlock[] =>
    blocks
      .filter((b) => b.kind !== 'image')
      .map((b) => {
        if (b.kind !== 'text' || b.border === undefined) return b
        const { border: _border, ...rest } = b
        return rest
      })
  page.blocks = textOnly(page.blocks)
  for (const section of page.sections ?? []) {
    for (const column of section.columns) column.blocks = textOnly(column.blocks)
  }
}

export function stitchCrossPageParagraphs(pages: IrPage[]): void {
  if (pages.length < 2) return
  const edits = analyze<number[]>(
    'stitches',
    pages.map((page) => ({
      ...page,
      sections: page.sections?.map((s) => ({ columns: s.columns.map(() => ({})) })),
    })),
  )
  for (const i of edits) {
    const prev = pages[i - 1]!
    const cur = pages[i]!
    const tail = prev.blocks.at(-1) as TextBlock
    const head = cur.blocks[0] as TextBlock
    tail.stitchedFromLine = tail.lines.length
    for (const line of head.lines) tail.lines.push(line)
    cur.blocks.shift()
    // the sections tree references the same block objects — drop the head
    // there too, or the rebuild (which prefers sections) emits it twice
    for (const section of cur.sections ?? []) {
      for (const column of section.columns) {
        const at = column.blocks.indexOf(head)
        if (at >= 0) column.blocks.splice(at, 1)
      }
    }
    cur.flowsFromPrev = true
  }
}

/** most pages are scans → the caller should steer the user to an OCR flow */
export function isScannedDocument(pageResults: PageResult[], pages: number): boolean {
  const scannedPages = pageResults.filter((r) => r.status === 'scanned').length
  return pages > 0 && scannedPages > pages / 2
}

export async function extractIrDocument(
  pdf: Uint8Array,
  opts: ConvertOptions,
): Promise<IrDocument> {
  const m = opts.pdfium
  const irPages: IrPage[] = []
  const warnings: string[] = []
  const pageResults: PageResult[] = []
  let furnitureHf: FurnitureHf[] = []

  await withPdfDocumentAsync(
    m,
    pdf,
    async (doc) => {
      const total = m._FPDF_GetPageCount(doc)
      // a document that opens but exposes ZERO pages is unreadable in practice
      // (e.g. PDF 2.0 BrotliDecode page trees PDFium cannot decompress) — a
      // structured rejection beats silently writing an empty output file (P27)
      if (total <= 0) throw new PdfLoadError('corrupt', 0)
      const extractedPages: ExtractedPage[] = []
      for (let i = 0; i < total; i++) {
        extractedPages.push(
          extractPage(m, doc, i, {
            renderScale: opts.renderScale,
            rasterizeVectorRegions: !opts.cellData,
            cellData: opts.cellData,
            deferScannedRender: Boolean(opts.ocr),
          }),
        )
      }

      // P6: the source document renders its headers/footers/page numbers onto
      // every page — detected across pages and dropped (first occurrence kept)
      // so they do not repeat through the rebuilt body text. Absolute layout
      // has no body flow: each slide is its page, so a repeated line stays on
      // every slide.
      const furniture: FurnitureResult = opts.absoluteLayout
        ? { drop: extractedPages.map(() => new Set()), droppedLines: 0, hf: [] }
        : detectFurniture(
            extractedPages.map((p) => ({
              index: p.index,
              heightPt: p.heightPt,
              chars: p.chars,
              skip: p.scanned || p.degraded,
            })),
            // cell-data: repeated lines with no header/footer seat keep every
            // occurrence — deleting data breaks the xlsx promise
            { keepUnemitted: opts.cellData === true },
          )
      if (furniture.droppedLines > 0) {
        warnings.push(
          `headers/footers: ${furniture.droppedLines} repeated line(s) detected across pages and deduplicated`,
        )
      }
      furnitureHf = furniture.hf

      // one ordered-list run state for the whole document: a list split by a
      // page break keeps its numbering when the run continues on the next page
      const listSeq: ListSeq = { next: 0 }
      let prefetchedHi: { index: number; render: PageRender | undefined } | undefined

      for (let i = 0; i < total; i++) {
        const extracted = extractedPages[i]!
        const dropSet = furniture.drop[i]!
        if (dropSet.size > 0) extracted.chars = extracted.chars.filter((c) => !dropSet.has(c))
        const fidelity: { fallback?: string | null } = {}
        let page = analyzePage(extracted, {
          fidelity,
          absoluteLayout: opts.absoluteLayout === true,
          listSeq,
        })
        let graphicsUnderlay = false

        // scanned page + an OCR engine: try to recover editable text; every
        // gate failure keeps the full-page-image fallback below unchanged.
        // Recognition reads a dedicated >=3 px/pt render (~216 dpi) — the
        // scale-2 fallback render costs measurable accuracy on small print.
        // Only an engine that answers later is awaited: with a synchronous one
        // (Electron, CLI) the conversion never yields mid-document.
        let ocrConfidence: number | undefined
        if (page.scanned && opts.ocr) {
          const fallbackScale = opts.renderScale ?? 2
          const hiScale = Math.max(fallbackScale, 3)
          const hiRender =
            prefetchedHi && prefetchedHi.index === i
              ? prefetchedHi.render
              : (renderPageByIndexPng(m, doc, i, hiScale) ?? undefined)
          prefetchedHi = undefined
          // If the scale-3 render failed (e.g. bitmap allocation failure), lazily
          // build the lower-scale fallback render before OCR so both sync and async
          // OCR paths still receive the fallback bitmap and reuse it if OCR declines.
          let fallbackRender: PageRender | undefined = extracted.render
          if (!hiRender && !fallbackRender) {
            fallbackRender = renderPageByIndexPng(m, doc, i, fallbackScale) ?? undefined
          }
          const answer = recognizeScannedPage(extracted, opts.ocr, hiRender ?? fallbackRender)
          let recognition: OcrRecognition | null
          if (answer instanceof Promise) {
            // While an async OCR engine (such as the native OCR helper over worker IPC)
            // runs out-of-process, pre-render the next scanned page so PDFium + PNG work
            // overlaps with OS OCR instead of leaving the worker idle between pages.
            let nextScanned = -1
            for (let j = i + 1; j < total; j++) {
              if (extractedPages[j]!.scanned && !extractedPages[j]!.degraded) {
                nextScanned = j
                break
              }
            }
            if (nextScanned >= 0) {
              prefetchedHi = {
                index: nextScanned,
                render: renderPageByIndexPng(m, doc, nextScanned, hiScale) ?? undefined,
              }
            }
            recognition = await answer
          } else {
            recognition = answer
          }
          const recovered = tryOcrScannedPage(extracted, recognition, listSeq)
          if (recovered) {
            page = recovered.page
            ocrConfidence = recovered.confidence
          } else if (!page.render) {
            page.render =
              fallbackRender ?? renderPageByIndexPng(m, doc, i, fallbackScale) ?? undefined
          }
        }

        if (!page.scanned && !page.degraded) {
          const action = fidelity.fallback
          if (action) {
            const underlay =
              action === 'underlay'
                ? renderPageWithoutTextPng(m, doc, i, opts.renderScale ?? 2)
                : null
            if (underlay) {
              keepTextOverUnderlay(page, underlay)
              graphicsUnderlay = true
            } else {
              page.degraded = true
              page.degradedReason = action === 'underlay' ? 'graphics-lost' : action
              page.blocks = []
              page.sections = undefined
              page.shapes = undefined
              page.render = renderPageByIndexPng(m, doc, i, opts.renderScale ?? 2) ?? undefined
            }
          }
        }

        if (extracted.ocrTextRecovered) {
          warnings.push(
            extracted.ocrImageKept
              ? `page ${i + 1}: graphics-dominant searchable scan, exported as full-page image`
              : `page ${i + 1}: hidden OCR text layer recovered from scanned page image`,
          )
        }

        if (page.ocrRecovered) {
          warnings.push(
            `page ${i + 1}: scanned page, text recovered via local OCR (confidence ${(
              ocrConfidence ?? 0
            ).toFixed(2)})`,
          )
        } else if (page.scanned) {
          warnings.push(`page ${i + 1}: scanned page, exported as full-page image`)
        } else if (page.degraded) {
          const label =
            DEGRADED_LABEL[page.degradedReason ?? ''] ?? page.degradedReason ?? 'unknown'
          warnings.push(`page ${i + 1}: ${label}, exported as full-page image`)
        }
        if (graphicsUnderlay) {
          warnings.push(
            `page ${i + 1}: graphical content could not be recovered, painted as one image behind the text`,
          )
        }
        if ((page.scanned || page.degraded) && !page.render) {
          warnings.push(`page ${i + 1}: fallback render failed, page content dropped`)
        }
        if (extracted.rotatedDropped) {
          warnings.push(
            `page ${i + 1}: ${extracted.rotatedDropped} rotated char(s) dropped (not representable in cells)`,
          )
        }
        if (extracted.vectorRegions.length > 0) {
          warnings.push(
            `page ${i + 1}: ${extracted.vectorRegions.length} vector illustration region(s) rendered as image`,
          )
        }
        if (page.shapes && page.shapes.ignoredPaths > 0) {
          warnings.push(
            `page ${i + 1}: ${page.shapes.ignoredPaths} stray vector path(s) ignored (curves/diagonals outside illustration regions)`,
          )
        }
        if (page.ignoredVerticalDecor) {
          warnings.push(
            `page ${i + 1}: ${page.ignoredVerticalDecor} decorative line(s) ignored (vertical or over the per-page cap)`,
          )
        }
        for (const w of page.warnings ?? []) warnings.push(`page ${i + 1}: ${w}`)

        pageResults.push({
          page: i + 1,
          status: page.ocrRecovered
            ? 'ocr'
            : page.scanned
              ? 'scanned'
              : page.degraded
                ? 'degraded'
                : 'ok',
          ...(page.degraded && page.degradedReason ? { reason: page.degradedReason } : {}),
          ...(page.ocrRecovered && ocrConfidence !== undefined
            ? { confidence: ocrConfidence }
            : page.confidence !== undefined
              ? { confidence: page.confidence }
              : {}),
        })
        irPages.push(page)
        opts.onProgress?.(i + 1, total)
      }

      // P19 canvas classifier: high-confidence slide pages leave the flow path
      // (their blocks emit as absolutely-positioned containers). Conservative
      // by design — document priors only lower the page gate, borderline pages
      // stay flow.
      classifyPages(irPages, readDocMetadata(m, doc))
      // cell-data (xlsx) and absolute layout (pptx) promise page ↔ sheet/slide:
      // stitching would move a page's continuation paragraph onto the previous
      // one and leave its own empty
      if (!opts.cellData && !opts.absoluteLayout) stitchCrossPageParagraphs(irPages)
    },
    opts.password,
  )

  return { irPages, warnings, pageResults, furnitureHf }
}
