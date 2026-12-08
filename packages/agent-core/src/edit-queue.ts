/**
 * Shared selection/element-scoped batch edit queue primitives and observable
 * store, replacing duplicated queue caps, resolution filtering, bottom-up batch
 * instruction formatting, and page grouping across docs, markdown, html, slides.
 */

export const EDIT_QUEUE_MAX = 10
export const EDIT_INSTRUCTION_MAX = 500

export interface BaseEditQueueItem {
  readonly id: string
  readonly instruction: string
}

export interface ResolvedQueueEntry<TItem, TTarget> {
  readonly item: TItem
  readonly target: TTarget | null
}

export interface LiveQueueEntry<TItem, TTarget> {
  readonly item: TItem
  readonly target: TTarget
}

export interface BlockQueueTarget {
  readonly startIndex: number
  readonly endIndex: number
  readonly excerpt: string
}

export interface BatchInstructionOptions<TItem, TTarget> {
  readonly intro: string
  readonly listHeader: string
  readonly outro: string
  /** Optional sort comparator (e.g. bottom-up by descending index). */
  readonly compare?: (
    a: LiveQueueEntry<TItem, TTarget>,
    b: LiveQueueEntry<TItem, TTarget>,
  ) => number
  readonly formatEntry: (entry: LiveQueueEntry<TItem, TTarget>, ordinal: number) => string
}

/** Truncate text with an ellipsis when exceeding `max` characters. */
export function truncateQueueText(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}…` : text
}

/** Resolve every queued item against the live document via caller-supplied resolver. */
export function resolveEditQueue<TItem, TTarget>(
  items: readonly TItem[],
  resolve: (item: TItem) => TTarget | null,
): ResolvedQueueEntry<TItem, TTarget>[] {
  return items.map((item) => ({ item, target: resolve(item) }))
}

/** Keep only entries whose anchor still resolves in the live document. */
export function liveQueueEntries<TItem, TTarget>(
  resolved: readonly ResolvedQueueEntry<TItem, TTarget>[],
): LiveQueueEntry<TItem, TTarget>[] {
  const live: LiveQueueEntry<TItem, TTarget>[] = []
  for (const entry of resolved) {
    if (entry.target !== null) live.push({ item: entry.item, target: entry.target })
  }
  return live
}

/** Build a structured multi-item model prompt from resolved live queue entries. */
export function buildBatchQueueInstruction<TItem, TTarget>(
  entries: readonly LiveQueueEntry<TItem, TTarget>[],
  options: BatchInstructionOptions<TItem, TTarget>,
): string {
  const ordered = options.compare ? [...entries].sort(options.compare) : [...entries]
  const lines = ordered.map((entry, idx) => options.formatEntry(entry, idx + 1))
  return [options.intro, '', options.listHeader, ...lines, '', options.outro].join('\n')
}

/** Build the user-visible chat echo summary for a submitted edit queue. */
export function buildQueueEchoSummary<
  TItem extends { readonly instruction: string },
  TTarget extends { readonly excerpt?: string },
>(
  header: string,
  entries: readonly LiveQueueEntry<TItem, TTarget>[],
  formatLine?: (entry: LiveQueueEntry<TItem, TTarget>, ordinal: number) => string,
): string {
  const lines = entries.map((entry, index) => {
    if (formatLine) return formatLine(entry, index + 1)
    const excerpt = entry.target.excerpt ? `${truncateQueueText(entry.target.excerpt, 24)} — ` : ''
    return `${index + 1}. ${excerpt}${entry.item.instruction}`
  })
  return `${header}\n${lines.join('\n')}`
}

/**
 * Standard bottom-up block-range batch instruction (matches docs & markdown
 * verbatim: bottom-up ordering keeps earlier block indices stable during edits).
 */
export function buildBlockQueueInstruction<TItem extends { readonly instruction: string }>(
  entries: readonly LiveQueueEntry<TItem, BlockQueueTarget>[],
): string {
  return buildBatchQueueInstruction(entries, {
    intro:
      'Apply each of the following scoped edits to the specified block range(s). Process them in the given bottom-up order so earlier block indices do not shift.',
    listHeader: 'Queued edits:',
    compare: (a, b) => b.target.startIndex - a.target.startIndex,
    formatEntry: ({ item, target }, ordinal) => {
      const range =
        target.startIndex === target.endIndex
          ? `block ${target.startIndex}`
          : `blocks ${target.startIndex}..${target.endIndex}`
      const quote = target.excerpt ? ` ("${truncateQueueText(target.excerpt, 80)}")` : ''
      return `${ordinal}. [${range}]${quote}: ${item.instruction}`
    },
    outro:
      'Leave all blocks outside these ranges untouched unless an instruction explicitly requires adjusting them.',
  })
}

/** Group entries by an ascending integer index (e.g. slide page grouping). */
export function groupQueueEntriesByIndex<T>(
  entries: readonly T[],
  keyOf: (entry: T) => number,
): Array<{ index: number; entries: T[] }> {
  const map = new Map<number, T[]>()
  for (const entry of entries) {
    const key = keyOf(entry)
    let bucket = map.get(key)
    if (!bucket) {
      bucket = []
      map.set(key, bucket)
    }
    bucket.push(entry)
  }
  return [...map.entries()]
    .sort((a, b) => a[0] - b[0])
    .map(([index, bucket]) => ({ index, entries: bucket }))
}

/** Framework-agnostic observable edit queue store. */
export interface EditQueueStore<TItem extends BaseEditQueueItem> {
  getItems(): readonly TItem[]
  readonly size: number
  readonly isFull: boolean
  enqueue(item: TItem): boolean
  updateInstruction(id: string, instruction: string): boolean
  remove(id: string): boolean
  clear(): void
  subscribe(listener: (items: readonly TItem[]) => void): () => void
}

export function createEditQueueStore<TItem extends BaseEditQueueItem>(options?: {
  readonly maxItems?: number
  readonly maxInstructionLength?: number
}): EditQueueStore<TItem> {
  const maxItems = options?.maxItems ?? EDIT_QUEUE_MAX
  const maxLen = options?.maxInstructionLength ?? EDIT_INSTRUCTION_MAX
  let items: TItem[] = []
  const listeners = new Set<(items: readonly TItem[]) => void>()

  const emit = (): void => {
    const snapshot = items
    for (const listener of listeners) listener(snapshot)
  }

  return {
    getItems: () => items,
    get size(): number {
      return items.length
    },
    get isFull(): boolean {
      return items.length >= maxItems
    },
    enqueue(item) {
      if (items.length >= maxItems) return false
      const trimmed = item.instruction.trim().slice(0, maxLen)
      if (!trimmed) return false
      items = [...items, { ...item, instruction: trimmed }]
      emit()
      return true
    },
    updateInstruction(id, instruction) {
      const trimmed = instruction.trim().slice(0, maxLen)
      if (!trimmed) return false
      let changed = false
      items = items.map((item) => {
        if (item.id !== id) return item
        changed = true
        return { ...item, instruction: trimmed }
      })
      if (changed) emit()
      return changed
    },
    remove(id) {
      const next = items.filter((item) => item.id !== id)
      if (next.length === items.length) return false
      items = next
      emit()
      return true
    },
    clear() {
      if (items.length === 0) return
      items = []
      emit()
    },
    subscribe(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
  }
}
