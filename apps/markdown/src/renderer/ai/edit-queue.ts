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
import { queueAnchorRange } from '../editor/aiQueueAnchors'
import { blockIndexRange } from '../editor/ops'
import { redactTextBetween } from '../editor/redact'
import type { ProseNode } from '../editor/redact'

export { EDIT_INSTRUCTION_MAX, EDIT_QUEUE_MAX, truncate }

export interface EditQueueItem {
  qid: string
  instruction: string
  /** text snapshot at annotation time; the label of last resort once the anchor is gone */
  capturedText: string
}

export type ResolvedQueueItem = ResolvedQueueEntry<EditQueueItem, BlockQueueTarget>
type LiveItem = LiveQueueEntry<EditQueueItem, BlockQueueTarget>

/** locate an item's anchor in the current document (block indexes + live excerpt) */
export function resolveQueueItem(editor: Editor, item: EditQueueItem): ResolvedQueueItem {
  const range = queueAnchorRange(editor.state, item.qid)
  if (!range) return { item, target: null }
  const indexes = blockIndexRange(editor.state.doc, range.from, range.to)
  const text = redactTextBetween(editor.getJSON() as ProseNode, range.from, range.to)
    .replace(/\s+/g, ' ')
    .trim()
  const atoms: string[] = []
  editor.state.doc.nodesBetween(range.from, range.to, (node) => {
    if (node.isAtom && !node.isText) atoms.push(node.type.name)
  })
  const block = editor.state.doc.child(indexes.startIndex).type.name
  const excerpt = text || `(${block} block, no text${atoms.length ? `: ${atoms.join(', ')}` : ''})`
  return { item, target: { ...indexes, excerpt } }
}

export function resolveQueue(editor: Editor, items: EditQueueItem[]): ResolvedQueueItem[] {
  return resolveEditQueue(items, (item) => resolveQueueItem(editor, item).target)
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
