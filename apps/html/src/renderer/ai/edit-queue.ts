import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  buildBatchQueueInstruction,
  buildQueueEchoSummary,
  liveQueueEntries,
  resolveEditQueue,
  truncateQueueText as truncate,
  type LiveQueueEntry,
  type ResolvedQueueEntry,
} from '@seuoffice/agent-core'
import { type ElementEntry, type ParseMap } from '../document/parse-map'
import type { RedactionProjection } from './redact'

export { EDIT_INSTRUCTION_MAX, EDIT_QUEUE_MAX, truncate }

export interface EditQueueItem {
  qid: string
  sid: number
  tag: string
  /** excerpt at annotation time; the label of last resort once the element is gone */
  capturedText: string
  instruction: string
}

export interface QueueTarget {
  sid: number
  tag: string
  excerpt: string
  /** source offset of the start tag, for bottom-up ordering */
  start: number
}

export type ResolvedQueueItem = ResolvedQueueEntry<EditQueueItem, QueueTarget>
export type LiveQueueItem = LiveQueueEntry<EditQueueItem, QueueTarget>

/** sourceText's collapsing, applied to the projection: it keeps entities and inline tags */
function projectedExcerpt(proj: RedactionProjection, entry: ElementEntry): string {
  return proj
    .projectRange(entry.inner[0], entry.inner[1])
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/\s+/g, ' ')
    .trim()
}

/** collapsed text content, or the tag when the element carries none (img, hr, empty div) */
export function excerptOf(proj: RedactionProjection, entry: ElementEntry): string {
  const content = projectedExcerpt(proj, entry)
  return content || `<${entry.tag}>`
}

export function resolveQueueItem(
  proj: RedactionProjection,
  map: ParseMap,
  item: EditQueueItem,
): ResolvedQueueItem {
  const entry = map.bySid.get(item.sid)
  if (!entry || entry.tag !== item.tag) return { item, target: null }
  return {
    item,
    target: {
      sid: entry.sid,
      tag: entry.tag,
      excerpt: excerptOf(proj, entry),
      start: entry.range[0],
    },
  }
}

export function resolveQueue(
  proj: RedactionProjection,
  map: ParseMap,
  items: EditQueueItem[],
): ResolvedQueueItem[] {
  return resolveEditQueue(items, (item) => resolveQueueItem(proj, map, item).target)
}

export function liveItems(resolved: ResolvedQueueItem[]): LiveQueueItem[] {
  return liveQueueEntries(resolved)
}

/** "Send now" from the popover: the instruction pinned to its element so a later selection change cannot redirect it */
export function buildSelectionInstruction(
  target: QueueTarget,
  instruction: string,
  /** the rest of a multiple selection: the same request goes to each of them */
  others: QueueTarget[] = [],
): string {
  if (others.length) {
    const list = [target, ...others].map(
      (t) => `- sid=${t.sid} <${t.tag}> ("${truncate(t.excerpt, 60)}")`,
    )
    return `The user selected ${list.length} elements. Apply this to each of them, addressing each by sid in one apply_ops batch:\n${list.join('\n')}\n${instruction}`
  }
  return `Apply this to the element sid=${target.sid} <${target.tag}> ("${truncate(target.excerpt, 120)}"), addressing it by sid in apply_ops:\n${instruction}`
}

/** Batch instruction handed to the model (bottom-up so earlier source offsets stay stable). */
export function buildQueueInstruction(entries: LiveQueueItem[]): string {
  return buildBatchQueueInstruction(entries, {
    intro:
      'The user marked elements in the page preview and queued one edit per element; apply them all now as a single batch.',
    listHeader:
      'Edits to apply (sid = stable element id from the outline; the list is ordered bottom-up so applying one edit does not disturb the following ones):',
    compare: (a, b) => b.target.start - a.target.start,
    formatEntry: (entry, i) =>
      `${i}. sid=${entry.target.sid} <${entry.target.tag}> "${truncate(entry.target.excerpt, 160)}"\n` +
      `   Requested change: ${entry.item.instruction}`,
    outro:
      'Apply exactly these changes to exactly the listed elements — address each by its sid in apply_ops (read_source sid=N first when you need the exact markup) and batch them into as few apply_ops calls as possible. Do not modify content outside the listed elements. Finish with a short summary of what was changed.',
  })
}

/** user-facing echo of a submission, shown as the chat bubble text */
export function buildQueueSummary(header: string, entries: LiveQueueItem[]): string {
  return buildQueueEchoSummary(header, entries)
}
