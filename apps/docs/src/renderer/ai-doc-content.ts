import { BLANK_BULLET_NUM_ID, BLANK_ORDERED_NUM_ID } from '@seuoffice/docx-engine'
import { parseHtmlFragment } from './ai/protocol'
import type { PmNode } from './editor/convert'

/** the parsed fragment flags every node aiChanged (yellow highlight); a boot-time fill is not a reviewable AI edit */
function stripAiChanged(node: PmNode): PmNode {
  const next: PmNode = { ...node }
  if (next.attrs && 'aiChanged' in next.attrs) next.attrs = { ...next.attrs, aiChanged: false }
  if (next.content) next.content = next.content.map(stripAiChanged)
  return next
}

/**
 * Parse queued create_document content into blocks. The docs chat validates
 * the fragment before queueing, but the pdf chat cannot (the parser lives
 * here), so unparseable HTML falls back to plain-text paragraphs instead of
 * silently dropping the content.
 */
export function aiDocContentNodes(html: string): PmNode[] {
  const numIds = { bullet: BLANK_BULLET_NUM_ID, ordered: BLANK_ORDERED_NUM_ID }
  try {
    const nodes = parseHtmlFragment(html, numIds)
    if (nodes.length > 0) return nodes.map(stripAiChanged)
  } catch {
    /* fall through to the plain-text salvage */
  }
  try {
    // textContent glues adjacent blocks in minified markup — reinsert the
    // block structure as blank lines (and cell gaps as spaces) before parsing
    const spaced = html
      .replace(/<\/(?:td|th)>/gi, ' $&')
      .replace(/<\/(?:p|h[1-6]|li|div|pre|blockquote|tr)>/gi, '$&\n\n')
    const text = new DOMParser().parseFromString(spaced, 'text/html').body.textContent ?? ''
    if (!text.trim()) return []
    return parseHtmlFragment(text, numIds).map(stripAiChanged)
  } catch {
    return []
  }
}
