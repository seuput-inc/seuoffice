/**
 * Document tree → per-page structured text for the AI read path (spec §2):
 * headings as `#`, tables as Markdown pipe tables, the notes of a page in a
 * footnotes block at its end, pages kept as pictures as a short marker.
 * Headers, footers and page numbers are not in the tree, so they are not in
 * the text either.
 *
 * The text goes to a model, not to a Markdown file: inline marks (bold,
 * italic, links) are dropped and nothing is escaped except `|` in table
 * cells, so the wording stays as close to the page as the tree allows.
 * Labels are English on purpose (model input, not UI).
 *
 * Pure and environment-free: the app's structure process and the terminal
 * (`pdf read --structured`) share it.
 */
import { structure } from '../structure'
import type { DocumentTree, FootnoteDef, PageImageBlock, TocEntry, TreeBlock } from '../tree/types'

/** one page of structured text */
export interface StructuredTextPage {
  /** 1-based page number in the original document */
  page: number
  text: string
}

/** heads the notes block at the end of a page */
export const FOOTNOTES_LABEL = 'Footnotes:'
/** heads the entries of a printed table of contents (its page has no body blocks) */
export const TOC_LABEL = 'Table of contents:'
/** marks a figure; its caption follows on its own line */
export const FIGURE_MARKER = '[figure]'

/** the line that stands for a page kept as one picture */
export function pageImageNote(page: number, reason: PageImageBlock['reason']): string {
  return structure('structured.image', { page, reason })
}

/** what one page is made of */
export interface StructuredPageInput {
  /** 1-based original page number */
  page: number
  /** the page's blocks in reading order (page breaks are ignored) */
  blocks: readonly TreeBlock[]
  /** notes whose text sits on this page */
  footnotes?: readonly FootnoteDef[]
  /** printed table-of-contents entries on this page */
  toc?: readonly TocEntry[]
  /** printed marker of a note id; defaults to the note's own marker, then the id */
  footnoteMarker?: (id: string) => string
}

// Pixels are unnecessary in the model's text representation.
function textBlocks(blocks: readonly TreeBlock[]) {
  return blocks.map((b) =>
    b.kind === 'image' || b.kind === 'pageImage' ? { ...b, data: undefined } : b,
  )
}

export function formatStructuredPage(input: StructuredPageInput): string {
  const { footnoteMarker, blocks, ...rest } = input
  const page = { ...rest, blocks: textBlocks(blocks) }
  if (!footnoteMarker) return structure('structured.page', page)
  const ids = structure<string[]>('structured.requests', page)
  return structure('structured.page', { ...page, answers: ids.map((id) => footnoteMarker(id)) })
}

export function treeToStructuredText(tree: DocumentTree): StructuredTextPage[] {
  const { pages, blocks, footnotes, toc } = tree
  return structure('structured.tree', { pages, blocks: textBlocks(blocks), footnotes, toc })
}
