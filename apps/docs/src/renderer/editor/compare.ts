/**
 * Review → Compare: paragraph-level diff of two documents (the diff itself runs in the engine).
 * Word builds a merged revision document; this lightweight version reports
 * per-paragraph additions / removals / edits for a side panel.
 */
import { paragraphDiff, type Block } from '@seuoffice/docx-engine'
import { inlineToRuns, type PmNode } from './convert'

export interface CompareEntry {
  kind: 'same' | 'removed' | 'added' | 'changed'
  /** paragraph text in the current document */
  left?: string
  /** paragraph text in the compared document */
  right?: string
}

/** visible block -> comparable plain text (tables/objects fall back to previews) */
export function blockTexts(blocks: Block[]): string[] {
  return blocks
    .filter((b) => !b.hidden)
    .map((b) => {
      if (b.runs) return b.runs.map((r) => r.text).join('')
      return b.previewText ?? ''
    })
}

/** Comparable text from the live editor, including paragraphs not yet saved to the DOCX. */
export function editorBlockTexts(doc: PmNode, originalBlocks: Block[]): string[] {
  const originalByIndex = new Map(
    originalBlocks
      .filter((block) => block.docxIndex !== null)
      .map((block) => [block.docxIndex, block]),
  )
  return (doc.content ?? []).map((node) => {
    if (node.type === 'docProtected') return String(node.attrs?.previewText ?? '')
    if (node.type === 'docTable') {
      const original = originalByIndex.get(node.attrs?.docxIndex as number)
      return original?.previewText ?? ''
    }
    return inlineToRuns(node.content ?? [])
      .map((run) => run.text)
      .join('')
  })
}

/**
 * LCS-based paragraph diff; a removal directly followed by an addition merges into 'changed'.
 * The engine computes it (paragraphDiff); this side only names the texts by id and back.
 */
export function compareParagraphs(left: string[], right: string[]): CompareEntry[] {
  // ids keep JavaScript's string equality: the texts themselves never cross,
  // so a lone surrogate cannot become U+FFFD and equal another text
  const ids = new Map<string, number>()
  const idOf = (text: string): number => {
    let id = ids.get(text)
    if (id === undefined) {
      id = ids.size
      ids.set(text, id)
    }
    return id
  }
  const runs = paragraphDiff(left.map(idOf), right.map(idOf))

  const out: CompareEntry[] = []
  let i = 0
  let j = 0
  for (const { kind, count } of runs) {
    for (let k = 0; k < count; k++) {
      if (kind === 'removed') out.push({ kind, left: left[i++] })
      else if (kind === 'added') out.push({ kind, right: right[j++] })
      else out.push({ kind, left: left[i++], right: right[j++] })
    }
  }
  if (i !== left.length || j !== right.length)
    throw new Error(
      `paragraphDiff took ${i} of ${left.length} and ${j} of ${right.length} paragraphs`,
    )
  return out
}

export interface CompareSummary {
  added: number
  removed: number
  changed: number
}

export function summarize(entries: CompareEntry[]): CompareSummary {
  return {
    added: entries.filter((e) => e.kind === 'added').length,
    removed: entries.filter((e) => e.kind === 'removed').length,
    changed: entries.filter((e) => e.kind === 'changed').length,
  }
}
