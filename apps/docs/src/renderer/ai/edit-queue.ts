import type { Editor } from '@tiptap/core'
import { NodeSelection, TextSelection, type Selection } from '@tiptap/pm/state'
import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  buildBatchQueueInstruction,
  buildQueueEchoSummary,
  liveQueueEntries,
  resolveEditQueue,
  truncateQueueText as truncate,
  type BlockQueueTarget,
  type LiveQueueEntry,
  type ResolvedQueueEntry,
} from '@seuoffice/agent-core'
import { queueAnchorRange } from '../editor/ai-queue-anchors'
import { redactTextBetween } from './redact-view'

export { EDIT_INSTRUCTION_MAX, EDIT_QUEUE_MAX, truncate }

export interface DocsEditQueueItem {
  qid: string
  instruction: string
  /** text snapshot at annotation time; the label of last resort once the anchor is gone */
  capturedText: string
}

export type ResolvedQueueItem = ResolvedQueueEntry<DocsEditQueueItem, BlockQueueTarget>
type LiveItem = LiveQueueEntry<DocsEditQueueItem, BlockQueueTarget>

/** top-level block index range covered by [from, to] */
function blockRangeOfPositions(
  editor: Editor,
  from: number,
  to: number,
): { startIndex: number; endIndex: number } {
  let startIndex = -1
  let endIndex = -1
  let index = 0
  editor.state.doc.forEach((node, offset) => {
    if (offset + node.nodeSize > from && offset < to) {
      if (startIndex === -1) startIndex = index
      endIndex = index
    }
    index++
  })
  if (startIndex === -1) {
    startIndex = editor.state.doc.childCount - 1
    endIndex = startIndex
  }
  return { startIndex, endIndex }
}

/** locate an item's anchor in the current document (block indexes + live excerpt) */
export function resolveQueueItem(editor: Editor, item: DocsEditQueueItem): ResolvedQueueItem {
  const range = queueAnchorRange(editor.state, item.qid)
  if (!range) return { item, target: null }
  const indexes = blockRangeOfPositions(editor, range.from, range.to)
  const text = redactTextBetween(editor.getJSON(), range.from, range.to, ' ')
    .replace(/\s+/g, ' ')
    .trim()
  const node = editor.state.doc.child(indexes.startIndex)
  const kind = (node.attrs.blockType as string | null) || node.type.name
  const excerpt = text || `(${kind} block, no text)`
  return { item, target: { ...indexes, excerpt } }
}

/** Selection that focuses an anchor (NodeSelection for block atoms, TextSelection otherwise). */
export function selectionForAnchor(editor: Editor, qid: string): Selection | null {
  const range = queueAnchorRange(editor.state, qid)
  if (!range) return null
  const doc = editor.state.doc
  const node = doc.nodeAt(range.from)
  if (node && !node.isText && !node.isTextblock && range.to <= range.from + node.nodeSize) {
    return NodeSelection.create(doc, range.from)
  }
  return TextSelection.between(doc.resolve(range.from), doc.resolve(range.to))
}

export function resolveQueue(editor: Editor, items: DocsEditQueueItem[]): ResolvedQueueItem[] {
  return resolveEditQueue(items, (item) => resolveQueueItem(editor, item).target)
}

export function liveItems(resolved: ResolvedQueueItem[]): LiveItem[] {
  return liveQueueEntries(resolved)
}

const blocksLabel = (t: BlockQueueTarget): string =>
  t.startIndex === t.endIndex ? `Block ${t.startIndex}` : `Blocks ${t.startIndex}-${t.endIndex}`

/** Batch instruction handed to the model (bottom-up so earlier block indexes stay stable). */
export function buildQueueInstruction(entries: LiveItem[]): string {
  return buildBatchQueueInstruction(entries, {
    intro:
      'The user marked passages in the document and queued one edit per passage; apply them all now as a single batch.',
    listHeader:
      'Edits to apply (block indexes refer to the current document block list; the list is ordered bottom-up so applying one edit does not shift the indexes of the following ones):',
    compare: (a, b) => b.target.startIndex - a.target.startIndex,
    formatEntry: (entry, i) =>
      `${i}. ${blocksLabel(entry.target)}, target text: "${truncate(entry.target.excerpt, 160)}"\n` +
      `   Requested change: ${entry.item.instruction}`,
    outro:
      'Apply exactly these changes to exactly the listed target passages — verify the quoted target text before rewriting, and re-read with get_document_context if block counts changed unexpectedly. Do not modify content outside the listed targets. Finish with a short summary of what was changed.',
  })
}

/** user-facing echo of a submission, shown as the chat bubble text */
export function buildQueueSummary(header: string, entries: LiveItem[]): string {
  return buildQueueEchoSummary(header, entries)
}
