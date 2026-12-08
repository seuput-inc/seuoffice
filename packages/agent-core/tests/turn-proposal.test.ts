import { describe, expect, it, vi } from 'vitest'
import {
  NO_TURN_PROPOSAL,
  RunEndedError,
  RunHoldGuard,
  StrandedRunError,
  createTurnProposalStore,
  isPendingProposal,
} from '../src/turn-proposal'

describe('turn-proposal store', () => {
  it('transitions none -> pending -> applied/stale and cleans up on reject', async () => {
    let allowAccept = true
    const rejected = vi.fn()

    const store = createTurnProposalStore<number, { steps: number }, { foreign: number }, string>({
      hold: async (steps) =>
        steps === 0 ? null : steps < 0 ? 'stranded' : { payload: { steps }, meta: { foreign: 0 } },
      accept: async (payload) =>
        allowAccept ? { ok: true, result: `applied:${payload.steps}` } : { ok: false },
      reject: rejected,
    })

    expect(store.getState()).toEqual(NO_TURN_PROPOSAL)
    expect(await store.hold(0)).toEqual(NO_TURN_PROPOSAL)

    const held = await store.hold(3)
    expect(isPendingProposal(held)).toBe(true)

    const applied = await store.accept()
    expect(applied).toEqual({ kind: 'applied', state: NO_TURN_PROPOSAL, result: 'applied:3' })
    expect(store.getState()).toEqual(NO_TURN_PROPOSAL)

    // Diverged document -> stale
    await store.hold(2)
    allowAccept = false
    const stale = await store.accept()
    expect(stale?.kind).toBe('stale')
    expect(store.getState()).toEqual({ kind: 'stale', payload: { steps: 2 } })

    await store.reject()
    expect(rejected).toHaveBeenCalledWith({ steps: 2 })
    expect(store.getState()).toEqual(NO_TURN_PROPOSAL)

    // Stranded revert
    expect(await store.hold(-1)).toEqual({ kind: 'stranded' })
  })
})

describe('RunHoldGuard', () => {
  it('locks, holds, guards stale generations, and marks stranded failures', async () => {
    const locks: boolean[] = []
    let strandNext = false
    const guard = new RunHoldGuard<string, string>({
      setRunLock: async (locked) => {
        locks.push(locked)
        return { ok: true }
      },
      captureBaseline: async () => 'base-1',
      takeOut: async (base) => ({ stranded: strandNext, proposal: `from:${base}` }),
    })

    const g1 = guard.begin()
    await guard.lock(g1)
    const outcome = await guard.hold(g1)
    expect(outcome).toEqual({ stranded: false, proposal: 'from:base-1' })
    expect(locks).toEqual([true, false])
    expect(guard.getPhase()).toBe('idle')

    const g2 = guard.begin()
    await expect(guard.lock(g1)).rejects.toBeInstanceOf(RunEndedError)
    strandNext = true
    await guard.lock(g2)
    await guard.hold(g2)
    expect(guard.getPhase()).toBe('stranded')
    expect(() => guard.begin()).toThrow(StrandedRunError)

    guard.resetStranded()
    expect(guard.getPhase()).toBe('idle')
  })
})
