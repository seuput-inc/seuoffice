import { describe, expect, it, vi } from 'vitest'
import {
  EDIT_QUEUE_MAX,
  buildBlockQueueInstruction,
  buildQueueEchoSummary,
  createEditQueueStore,
  groupQueueEntriesByIndex,
  liveQueueEntries,
  resolveEditQueue,
  truncateQueueText,
} from '../src/edit-queue'

describe('edit-queue', () => {
  it('resolves live items, orders block instructions bottom-up, and formats echo summaries', () => {
    const items = [
      { id: '1', instruction: 'Fix intro' },
      { id: '2', instruction: 'Deleted target' },
      { id: '3', instruction: 'Tighten conclusion' },
    ]
    const targets: Record<
      string,
      { startIndex: number; endIndex: number; excerpt: string } | null
    > = {
      '1': { startIndex: 0, endIndex: 1, excerpt: 'Introduction paragraph' },
      '2': null,
      '3': { startIndex: 8, endIndex: 8, excerpt: 'Conclusion sentence' },
    }

    const resolved = resolveEditQueue(items, (it) => targets[it.id] ?? null)
    const live = liveQueueEntries(resolved)
    expect(live).toHaveLength(2)

    const prompt = buildBlockQueueInstruction(live)
    // Bottom-up: block 8 must appear before blocks 0..1
    expect(prompt.indexOf('[block 8]')).toBeLessThan(prompt.indexOf('[blocks 0..1]'))

    const echo = buildQueueEchoSummary('Queued edits:', live)
    expect(echo).toContain('1. Introduction paragraph — Fix intro')
    expect(echo).toContain('2. Conclusion sentence — Tighten conclusion')
    expect(truncateQueueText('abcdef', 3)).toBe('abc…')
  })

  it('groups entries by ascending index and enforces store capacity & notifications', () => {
    const grouped = groupQueueEntriesByIndex(
      [
        { slide: 3, id: 'a' },
        { slide: 1, id: 'b' },
        { slide: 3, id: 'c' },
      ],
      (x) => x.slide,
    )
    expect(grouped).toEqual([
      { index: 1, entries: [{ slide: 1, id: 'b' }] },
      {
        index: 3,
        entries: [
          { slide: 3, id: 'a' },
          { slide: 3, id: 'c' },
        ],
      },
    ])

    const store = createEditQueueStore({ maxItems: 2, maxInstructionLength: 10 })
    const listener = vi.fn()
    const unsub = store.subscribe(listener)

    expect(EDIT_QUEUE_MAX).toBe(10)
    expect(store.enqueue({ id: '1', instruction: '   ' })).toBe(false)
    expect(store.enqueue({ id: '1', instruction: '0123456789EXTRA' })).toBe(true)
    expect(store.getItems()[0]!.instruction).toBe('0123456789')
    expect(store.enqueue({ id: '2', instruction: 'second' })).toBe(true)
    expect(store.isFull).toBe(true)
    expect(store.enqueue({ id: '3', instruction: 'overflow' })).toBe(false)

    expect(store.updateInstruction('2', 'updated')).toBe(true)
    expect(store.getItems()[1]!.instruction).toBe('updated')
    expect(store.remove('1')).toBe(true)
    expect(store.size).toBe(1)

    unsub()
    store.clear()
    expect(store.size).toBe(0)
    expect(listener).toHaveBeenCalledTimes(4)
  })
})
