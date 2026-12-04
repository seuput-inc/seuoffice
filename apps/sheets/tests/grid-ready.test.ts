import { LifecycleStages } from '@univerjs/core'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { whenGridTakesInput, type LifecycleSource } from '../src/renderer/grid-ready'

/** A runtime whose lifecycle stage the test moves, as Univer's boot does */
function runtimeAt(stage: LifecycleStages): {
  runtime: LifecycleSource
  advance(next: LifecycleStages): void
  listeners(): number
} {
  let current = stage
  const callbacks = new Set<(params: unknown) => void>()
  return {
    runtime: {
      univerAPI: {
        getCurrentLifecycleStage: () => current,
        addEvent: (_event, callback) => {
          callbacks.add(callback)
          return { dispose: () => callbacks.delete(callback) }
        },
        Event: { LifeCycleChanged: 'LifeCycleChanged' },
      },
    },
    advance(next) {
      current = next
      for (const callback of [...callbacks]) callback({ stage: next })
    },
    listeners: () => callbacks.size,
  }
}

describe('whenGridTakesInput', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('waits for the Rendered stage, not Ready, and lets go of the event', async () => {
    const boot = runtimeAt(LifecycleStages.Starting)
    let stage: string | null = null
    void whenGridTakesInput(boot.runtime).then((answer) => (stage = answer))
    boot.advance(LifecycleStages.Ready)
    await vi.advanceTimersByTimeAsync(10)
    expect(stage).toBeNull()
    boot.advance(LifecycleStages.Rendered)
    await vi.advanceTimersByTimeAsync(0)
    expect(stage).toBe('rendered')
    expect(boot.listeners()).toBe(0)
  })

  it('answers at once on a grid that has rendered', async () => {
    const boot = runtimeAt(LifecycleStages.Steady)
    let stage: string | null = null
    void whenGridTakesInput(boot.runtime).then((answer) => (stage = answer))
    await Promise.resolve()
    expect(stage).toBe('rendered')
    expect(boot.listeners()).toBe(0)
  })

  // a timed-out wait is not a grid that takes input: the open must not focus it or say so
  it('gives up waiting on a runtime that never renders, and says it timed out', async () => {
    const boot = runtimeAt(LifecycleStages.Ready)
    let stage: string | null = null
    void whenGridTakesInput(boot.runtime, 1000).then((answer) => (stage = answer))
    await vi.advanceTimersByTimeAsync(999)
    expect(stage).toBeNull()
    // the timeout, then the task the answer waits for
    await vi.advanceTimersByTimeAsync(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(stage).toBe('timed_out')
    expect(boot.listeners()).toBe(0)
  })
})
