import { FormulaExecutedStateType } from '@univerjs/engine-formula'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { fullRecalcApplied, type FormulaCycles } from '../src/renderer/full-recalc-applied'

/** The formula engine's cycle events, driven by the test */
function engine(): {
  cycles: FormulaCycles
  start(force: boolean): void
  end(state: FormulaExecutedStateType): void
  listeners(): number
} {
  const starts = new Set<(force: boolean) => void>()
  const ends = new Set<(state: FormulaExecutedStateType) => void>()
  return {
    cycles: {
      calculationStart: (callback) => {
        starts.add(callback)
        return { dispose: () => starts.delete(callback) }
      },
      calculationEnd: (callback) => {
        ends.add(callback)
        return { dispose: () => ends.delete(callback) }
      },
    },
    start: (force) => [...starts].forEach((callback) => callback(force)),
    end: (state) => [...ends].forEach((callback) => callback(state)),
    listeners: () => starts.size + ends.size,
  }
}

describe('fullRecalcApplied', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('waits for the forced cycle to finish, not for an earlier or a stopped one', async () => {
    const formula = engine()
    let applied: boolean | null = null
    let asked = 0
    void fullRecalcApplied(
      formula.cycles,
      () => true,
      () => (asked += 1),
    ).then((answer) => (applied = answer))

    // a cycle still running from the stream ends, then the forced one is stopped by an edit
    formula.end(FormulaExecutedStateType.SUCCESS)
    formula.start(false)
    formula.end(FormulaExecutedStateType.SUCCESS)
    formula.start(true)
    formula.end(FormulaExecutedStateType.STOP_EXECUTION)
    expect(asked).toBe(1)
    // the edit's own cycle computes only what the edit dirtied: it is not the full one
    formula.start(false)
    formula.end(FormulaExecutedStateType.SUCCESS)
    // no deadline stands in for the result
    await vi.advanceTimersByTimeAsync(60_000)
    expect(applied).toBeNull()

    // the full recalculation asked for again completes; its results land a task later
    formula.start(true)
    formula.end(FormulaExecutedStateType.SUCCESS)
    await vi.advanceTimersByTimeAsync(0)
    expect(applied).toBe(true)
    expect(formula.listeners()).toBe(0)
  })

  it('lets go when the workbook is replaced before the cycle ends', async () => {
    const formula = engine()
    let alive = true
    let applied: boolean | null = null
    void fullRecalcApplied(
      formula.cycles,
      () => alive,
      () => undefined,
    ).then((answer) => (applied = answer))
    formula.start(true)
    alive = false
    formula.end(FormulaExecutedStateType.SUCCESS)
    await vi.advanceTimersByTimeAsync(0)
    expect(applied).toBe(false)
    expect(formula.listeners()).toBe(0)
  })
})
