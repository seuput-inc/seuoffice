import { parseDocx, readSections } from '@seuoffice/docx-engine'
import { convertHwpToDocx } from './hwp'
import type { HwpxToDocxResult } from './hwpx-docx'
import { checkSize, request } from './package'
export interface TiptapMark {
  type: string
  attrs?: Record<string, unknown>
}

export interface TiptapNode {
  type: string
  attrs?: Record<string, unknown>
  content?: TiptapNode[]
  marks?: TiptapMark[]
  text?: string
}

/** the first section's sheet, in points: a host lays the editor out on it */
export interface TiptapPage {
  widthPt: number
  heightPt: number
  marginTopPt: number
  marginRightPt: number
  marginBottomPt: number
  marginLeftPt: number
}

export interface TiptapDocument {
  /** Tiptap document JSON (`editor.commands.setContent(doc)`) */
  doc: TiptapNode
  /** docx blocks with no Tiptap counterpart (section/body passthrough parts) */
  skipped: number
  page?: TiptapPage
}

export type HwpToTiptapResult = HwpxToDocxResult & TiptapDocument
export async function convertHwpToTiptap(bytes: Uint8Array): Promise<HwpToTiptapResult> {
  const converted = await convertHwpToDocx(bytes)
  return { ...converted, ...(await docxToTiptap(converted.docx, { hwpOrigin: true })) }
}
export async function docxToTiptap(
  docx: Uint8Array,
  options: { hwpOrigin?: boolean } = {},
): Promise<TiptapDocument> {
  checkSize(docx)
  const parsed = await parseDocx(docx)
  return request(
    options.hwpOrigin === true ? 'tiptapFromHwp' : 'tiptap',
    JSON.stringify({ blocks: parsed.blocks, sheet: readSections(parsed)[0]?.settings }),
  )
}
