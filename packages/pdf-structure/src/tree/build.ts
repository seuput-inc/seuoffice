import type { IrDocument } from '../../../pdf2docx/src/pipeline'
import type { PageBlock } from '../../../pdf2docx/src/ir'
import { structure } from '../structure'
import type { DocumentInfo, DocumentTree } from './types'
import type { RawBookmark } from './pdfium-doc'
import type { FigurePlan } from './figures'
import { TreePayload } from './payload'

export interface BuildTreeInput {
  ir: IrDocument
  /** analyzed page index → original 1-based page number */
  pageNumbers: number[]
  /** analyzed page index → fingerprint */
  fingerprints: string[]
  /** outline of the SOURCE document (page indexes in source numbering) */
  bookmarks: RawBookmark[]
  info: DocumentInfo
  sourcePageCount: number
  /** analyzed page index → its drawings (figures.ts); absent = none found */
  figures?: FigurePlan[][]
}

/** Replace IR object references with indexes before crossing the WASM boundary. */
export function buildDocumentTree(input: BuildTreeInput): DocumentTree {
  const { ir, figures, ...facts } = input
  const payload = new TreePayload()
  const drawings: unknown[][] = []
  const pages = ir.irPages.map((page, i) => {
    const {
      widthPt,
      heightPt,
      degraded,
      scanned,
      ocrRecovered,
      degradedReason,
      footnotes,
      flowsFromPrev,
      canvas,
      render,
      sections,
    } = page
    const columns = new Map<PageBlock, number>()
    for (const section of sections ?? [])
      for (const column of section.columns)
        for (const block of column.blocks) {
          if (!columns.has(block)) columns.set(block, column.box.x0)
        }
    const ids = new Map(page.blocks.map((b, n) => [b, n]))
    drawings.push(
      (figures?.[i] ?? []).map(({ png, blocks, ...f }) => ({
        ...f,
        mime: 'image/png',
        data: payload.add(png),
        blocks: [...blocks].flatMap((b) => ids.get(b) ?? []),
      })),
    )
    return {
      widthPt,
      heightPt,
      degraded,
      scanned,
      ocrRecovered,
      degradedReason,
      footnotes,
      flowsFromPrev,
      canvas,
      render: render && { ...render, data: payload.add(render.data) },
      multi: (sections?.length ?? 0) > 1 || sections?.some((s) => s.columns.length > 1),
      blocks: page.blocks.map((b) =>
        b.kind === 'image'
          ? { ...b, data: payload.add(b.data) }
          : { ...b, columnX: columns.get(b) },
      ),
    }
  })
  return payload.restore(
    structure<DocumentTree>('tree.build', {
      ...facts,
      pages,
      figures: drawings,
      warnings: ir.warnings,
    }),
  )
}
