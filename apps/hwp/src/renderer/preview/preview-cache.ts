/**
 * A small LRU for rendered pages. Pages on the screen are pinned: the cache may
 * hold at most `max` pages, but it never evicts one being looked at.
 *
 * JavaScript's `Map` preserves insertion order, so delete+set moves an entry to
 * the most-recently-used tail in O(1) without array index scans or splices.
 */
export class LruPages<T> {
  private readonly values = new Map<number, T>()
  private readonly pinned = new Set<number>()

  constructor(
    private readonly max: number,
    private readonly dispose: (key: number, value: T) => void,
  ) {
    if (max < 1) throw new Error('the page cache needs room for at least one page')
  }

  get size(): number {
    return this.values.size
  }

  has(key: number): boolean {
    return this.values.has(key)
  }

  /** Read without updating recency order (avoids mutating LRU on every React render). */
  peek(key: number): T | undefined {
    return this.values.get(key)
  }

  get(key: number): T | undefined {
    const value = this.values.get(key)
    if (value === undefined) return undefined
    this.values.delete(key)
    this.values.set(key, value)
    return value
  }

  set(key: number, value: T): void {
    const previous = this.values.get(key)
    if (previous !== undefined) {
      this.dispose(key, previous)
      this.values.delete(key)
    }
    this.values.set(key, value)
    this.trim()
  }

  /** The pages on the screen; they are not evicted until unpinned. */
  pin(keys: readonly number[]): void {
    this.pinned.clear()
    for (const key of keys) this.pinned.add(key)
    this.trim()
  }

  delete(key: number): void {
    const value = this.values.get(key)
    if (value === undefined) return
    this.values.delete(key)
    this.dispose(key, value)
  }

  clear(): void {
    for (const [key, value] of this.values) this.dispose(key, value)
    this.values.clear()
    this.pinned.clear()
  }

  private trim(): void {
    if (this.values.size <= this.max) return
    for (const key of this.values.keys()) {
      if (this.values.size <= this.max) return
      if (!this.pinned.has(key)) this.delete(key)
    }
  }
}
