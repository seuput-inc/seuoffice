/**
 * Generic AI turn-proposal state machine (`none` / `pending` / `stale` /
 * `stranded`) and generation-guarded live-document run lock (`RunHoldGuard`),
 * capturing the shared hold/accept/reject lifecycle across hwp, sheets, slides.
 */

export type TurnProposalState<TPayload, TMeta = undefined> =
  | { readonly kind: 'none' }
  | { readonly kind: 'pending'; readonly payload: TPayload; readonly meta: TMeta }
  | { readonly kind: 'stale'; readonly payload: TPayload }
  | { readonly kind: 'stranded' }

export const NO_TURN_PROPOSAL: { readonly kind: 'none' } = { kind: 'none' }
export const STRANDED_TURN_PROPOSAL: { readonly kind: 'stranded' } = { kind: 'stranded' }

export type ProposalAcceptResult<TPayload, TAccepted = void> =
  | {
      readonly kind: 'applied'
      readonly state: { readonly kind: 'none' }
      readonly result: TAccepted
    }
  | {
      readonly kind: 'stale'
      readonly state: { readonly kind: 'stale'; readonly payload: TPayload }
    }

export interface TurnProposalBackend<TCommitInput, TPayload, TMeta = undefined, TAccepted = void> {
  /** Revert the run's live edits and return the held payload, `null` if no change, or `'stranded'` on revert failure. */
  hold(input: TCommitInput): Promise<{ payload: TPayload; meta: TMeta } | null | 'stranded'>
  /** Re-apply the held proposal; return `{ ok: false }` if the document diverged (stale). */
  accept(payload: TPayload, meta: TMeta): Promise<{ ok: true; result: TAccepted } | { ok: false }>
  /** Optional cleanup hook when rejecting/discarding a pending or stale proposal. */
  reject?(payload: TPayload): void | Promise<void>
}

export function isPendingProposal<TPayload, TMeta>(
  state: TurnProposalState<TPayload, TMeta>,
): state is { readonly kind: 'pending'; readonly payload: TPayload; readonly meta: TMeta } {
  return state.kind === 'pending'
}

export async function holdTurnProposal<TCommitInput, TPayload, TMeta, TAccepted>(
  backend: TurnProposalBackend<TCommitInput, TPayload, TMeta, TAccepted>,
  input: TCommitInput,
): Promise<TurnProposalState<TPayload, TMeta>> {
  const held = await backend.hold(input)
  if (held === null) return NO_TURN_PROPOSAL
  if (held === 'stranded') return STRANDED_TURN_PROPOSAL
  return { kind: 'pending', payload: held.payload, meta: held.meta }
}

export async function acceptTurnProposal<TCommitInput, TPayload, TMeta, TAccepted>(
  backend: TurnProposalBackend<TCommitInput, TPayload, TMeta, TAccepted>,
  state: TurnProposalState<TPayload, TMeta>,
): Promise<ProposalAcceptResult<TPayload, TAccepted> | null> {
  if (state.kind !== 'pending') return null
  try {
    const res = await backend.accept(state.payload, state.meta)
    if (res.ok) {
      return { kind: 'applied', state: NO_TURN_PROPOSAL, result: res.result }
    }
    return { kind: 'stale', state: { kind: 'stale', payload: state.payload } }
  } catch {
    return { kind: 'stale', state: { kind: 'stale', payload: state.payload } }
  }
}

export async function rejectTurnProposal<TCommitInput, TPayload, TMeta, TAccepted>(
  backend: TurnProposalBackend<TCommitInput, TPayload, TMeta, TAccepted>,
  state: TurnProposalState<TPayload, TMeta>,
): Promise<{ readonly kind: 'none' }> {
  if (state.kind === 'pending' || state.kind === 'stale') {
    await backend.reject?.(state.payload)
  }
  return NO_TURN_PROPOSAL
}

export interface TurnProposalStore<TCommitInput, TPayload, TMeta = undefined, TAccepted = void> {
  getState(): TurnProposalState<TPayload, TMeta>
  hold(input: TCommitInput): Promise<TurnProposalState<TPayload, TMeta>>
  accept(): Promise<ProposalAcceptResult<TPayload, TAccepted> | null>
  reject(): Promise<{ readonly kind: 'none' }>
  reset(): void
  subscribe(listener: (state: TurnProposalState<TPayload, TMeta>) => void): () => void
}

export function createTurnProposalStore<
  TCommitInput,
  TPayload,
  TMeta = undefined,
  TAccepted = void,
>(
  backend: TurnProposalBackend<TCommitInput, TPayload, TMeta, TAccepted>,
): TurnProposalStore<TCommitInput, TPayload, TMeta, TAccepted> {
  let state: TurnProposalState<TPayload, TMeta> = NO_TURN_PROPOSAL
  const listeners = new Set<(next: TurnProposalState<TPayload, TMeta>) => void>()

  const setState = (next: TurnProposalState<TPayload, TMeta>): void => {
    state = next
    for (const listener of listeners) listener(state)
  }

  return {
    getState: () => state,
    async hold(input) {
      const next = await holdTurnProposal(backend, input)
      setState(next)
      return next
    },
    async accept() {
      const res = await acceptTurnProposal(backend, state)
      if (!res) return null
      setState(res.state)
      return res
    },
    async reject() {
      const next = await rejectTurnProposal(backend, state)
      setState(next)
      return next
    },
    reset() {
      if (state.kind === 'none') return
      setState(NO_TURN_PROPOSAL)
    },
    subscribe(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
  }
}

// ---- Generation-guarded live-document run lock (generalized from HWP RunHold) ----

export type RunHoldPhase = 'idle' | 'running' | 'holding' | 'abandoning' | 'stranded'

export class StrandedRunError extends Error {
  constructor(message = 'The previous AI run could not be undone cleanly') {
    super(message)
    this.name = 'StrandedRunError'
  }
}

export class RunEndedError extends Error {
  constructor(message = 'This AI run has already ended') {
    super(message)
    this.name = 'RunEndedError'
  }
}

export interface RunLockBackend<TBaseline, TProposal> {
  setRunLock(locked: boolean): Promise<{ ok: boolean }>
  captureBaseline(): Promise<TBaseline>
  strandRun?(): Promise<unknown>
  takeOut(baseline: TBaseline | null): Promise<{ stranded: boolean; proposal: TProposal }>
}

/**
 * Coordinates locking a live document while an AI turn mutates it, tracking
 * run generations so stale async completions never unlock or corrupt a newer run.
 */
export class RunHoldGuard<TBaseline, TProposal> {
  private phase: RunHoldPhase = 'idle'
  private gen = 0
  private baseline: TBaseline | null = null
  private locked = false

  constructor(private readonly backend: RunLockBackend<TBaseline, TProposal>) {}

  getPhase(): RunHoldPhase {
    return this.phase
  }

  getGeneration(): number {
    return this.gen
  }

  begin(): number {
    if (this.phase === 'stranded') throw new StrandedRunError()
    this.gen += 1
    this.phase = 'running'
    this.baseline = null
    return this.gen
  }

  async lock(gen: number): Promise<void> {
    if (this.phase === 'stranded') throw new StrandedRunError()
    if (gen !== this.gen || this.phase !== 'running') throw new RunEndedError()
    if (this.locked) return
    const res = await this.backend.setRunLock(true)
    if (gen !== this.gen || this.phase !== 'running') {
      if (res.ok) await this.backend.setRunLock(false).catch(() => {})
      throw new RunEndedError()
    }
    if (!res.ok) throw new Error('Could not lock document for AI edit')
    this.locked = true
    this.baseline = await this.backend.captureBaseline()
    if (gen !== this.gen || this.phase !== 'running') {
      await this.unlockSafe()
      throw new RunEndedError()
    }
  }

  async hold(gen: number): Promise<{ stranded: boolean; proposal: TProposal }> {
    if (gen !== this.gen || this.phase !== 'running') throw new RunEndedError()
    this.phase = 'holding'
    const base = this.baseline
    this.baseline = null
    try {
      const outcome = await this.backend.takeOut(base)
      if (outcome.stranded) {
        this.phase = 'stranded'
        await this.backend.strandRun?.().catch(() => {})
      } else {
        this.phase = 'idle'
      }
      return outcome
    } finally {
      await this.unlockSafe()
    }
  }

  async abandon(gen?: number): Promise<void> {
    if (gen !== undefined && gen !== this.gen) return
    if (this.phase === 'idle' || this.phase === 'stranded') return
    this.phase = 'abandoning'
    this.baseline = null
    try {
      await this.unlockSafe()
    } finally {
      if (this.phase === 'abandoning') this.phase = 'idle'
    }
  }

  resetStranded(): void {
    this.phase = 'idle'
    this.baseline = null
    this.locked = false
  }

  private async unlockSafe(): Promise<void> {
    if (!this.locked) return
    this.locked = false
    await this.backend.setRunLock(false).catch(() => {})
  }
}
