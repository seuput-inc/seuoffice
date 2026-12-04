import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { followPendingRecalcWindow, followRecalcWindow } from '../src/renderer/univer-sync'
import type { LazyWorkbookState } from '../src/renderer/univer-state'

const read = { startRow: 0, endRow: 60, startColumn: 0, endColumn: 20 }
const scrolled = { startRow: 400, endRow: 460, startColumn: 0, endColumn: 20 }

/// A streamed workbook on the sidecar recalc, its last run partial and anchored at the top
function followingState(): LazyWorkbookState {
  return {
    formulaMode: false,
    closure: { status: 'unavailable' },
    editJournal: { structuralOps: new Map(), cells: new Map() },
    loadedRanges: new Map([['sheet-1', scrolled]]),
    recalc: {
      timer: null,
      failures: 0,
      engineOverBudget: false,
      follow: new Map([['sheet-1', { anchorRow: 0, complete: false, window: read }]]),
      running: false,
      lastRunAt: 0,
      windowPending: null,
      windowTimer: null,
    },
  } as unknown as LazyWorkbookState
}

describe('a recalc window the grid loads while a run holds it back', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.setSystemTime(100_000)
  })
  afterEach(() => vi.useRealTimers())

  const runtime = {} as never
  const quiet = () => undefined

  // The grid scrolled to rows the run in flight did not read: the window was dropped, and the
  // rows kept the file's raw cache until some later scroll
  it('runs once for it as soon as the run in flight ends', () => {
    const state = followingState()
    const ref = { current: state }
    state.recalc.running = true
    state.recalc.lastRunAt = Date.now() - 10_000
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', scrolled)
    expect(state.recalc.timer).toBeNull()

    // what the run's end does
    state.recalc.running = false
    followPendingRecalcWindow(runtime, ref, quiet)
    expect(state.recalc.timer).not.toBeNull()
    expect(state.recalc.windowPending).toBeNull()
  })

  it('runs once for it as soon as the cooldown after a run ends', () => {
    const state = followingState()
    const ref = { current: state }
    state.recalc.lastRunAt = Date.now() - 1000
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', scrolled)
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', scrolled)
    expect(state.recalc.timer).toBeNull()

    vi.advanceTimersByTime(1999)
    expect(state.recalc.timer).toBeNull()
    vi.advanceTimersByTime(1)
    expect(state.recalc.timer).not.toBeNull()
    expect(state.recalc.windowPending).toBeNull()
    expect(state.recalc.windowTimer).toBeNull()
  })

  // The grid shows A (read), moves to B (a run for B starts), and comes back to A while it runs:
  // A matched the last run's window and was dropped, then the run for B left A on raw cache
  it('runs once for a window the grid returns to while a run reads another', () => {
    const state = followingState()
    const ref = { current: state }
    state.recalc.running = true
    state.recalc.lastRunAt = Date.now() - 10_000
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', { ...read, endRow: 40 })
    expect(state.recalc.windowPending).toBe('sheet-1')

    // the run for B ends: it followed B
    state.recalc.follow.set('sheet-1', { anchorRow: 400, complete: false, window: scrolled })
    state.loadedRanges.set('sheet-1', { ...read, endRow: 40 })
    state.recalc.running = false
    followPendingRecalcWindow(runtime, ref, quiet)
    expect(state.recalc.timer).not.toBeNull()
  })

  it('does not run again for the window the run in flight reads', () => {
    const state = followingState()
    const ref = { current: state }
    state.recalc.running = true
    state.recalc.lastRunAt = Date.now() - 10_000
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', scrolled)

    state.recalc.follow.set('sheet-1', { anchorRow: 400, complete: false, window: scrolled })
    state.recalc.running = false
    followPendingRecalcWindow(runtime, ref, quiet)
    expect(state.recalc.timer).toBeNull()
    expect(state.recalc.windowPending).toBeNull()
  })

  it('leaves a window the last run read alone', () => {
    const state = followingState()
    const ref = { current: state }
    followRecalcWindow(runtime, ref, quiet, 'sheet-1', { ...read, endRow: 40 })
    expect(state.recalc.timer).toBeNull()
    expect(state.recalc.windowPending).toBeNull()
  })
})
