/**
 * Transaction executor: plan-then-execute with snapshot rollback (semantics
 * modeled on genpptx's production-proven ops executor).
 *
 * - the WHOLE batch is validated first (plan); dryRun returns the plan and
 *   touches nothing;
 * - atomic (default): snapshot → apply all → any failure restores the snapshot,
 *   the deck is untouched and the failure carries a guided error;
 * - per_op: each op applies independently; failures are collected per index and
 *   skipped, successes stay.
 *
 * Snapshots clone the slides deep and the archive entry map shallow — entry
 * buffers are replaced wholesale, never mutated (the same invariant the
 * app's undo history relies on). Electron-free by design: callable from any
 * executor that holds an OpenedPptx, and testable in plain Node.
 */
import {
  ensureCreationId,
  materializeSlide,
  patchSlideXml,
  type OpenedPptx,
  type Slide,
} from '@seuoffice/pptx-engine'
import { call } from '../engine'
import { opUsage } from '../op-docs'
import {
  assertXmlSafeStrings,
  GuidedError,
  lookup,
  resolveElement,
  resolveSlide,
  slideDurableId,
  type Op,
  type OpRecord,
  type OpContext,
} from './registry'
import { normalizeLengthUnits } from './units'
import { guardWithheld } from './withhold-guard'

/** Resolve the slide the op is about to act on and stamp its durable id onto the
    record. Pre-apply resolution against the live mid-txn state is the truth; a
    numeric target.slide re-resolved after the txn drifts once a later structural
    op shifts pages. Best-effort: part-targeted / deck-level ops carry no stamp. */
function applyStamped(op: Op, ctx: OpContext): OpRecord {
  let slideId: string | undefined
  if (!op.target?.part && op.target?.slide != null) {
    try {
      slideId = slideDurableId(resolveSlide(ctx, op).slide)
    } catch {
      // Non-standard slide addressing (op-specific semantics): leave unstamped.
    }
  }
  if (ctx.withhold) guardWithheld(op, ctx)
  const rec = lookup(op.op).apply(op, ctx)
  return slideId ? { ...rec, slideId } : rec
}

export interface TxnRequest {
  /** atomic: all-or-nothing (default). per_op: independent, failures skip. */
  isolation?: 'atomic' | 'per_op'
  /** Validate and return the plan without touching the deck. */
  dryRun?: boolean
  /**
   * Live parsed parts keyed by part path: part-addressed ops mutate THESE
   * objects (parse-time ids stay stable for the caller's render state) and
   * the flush serializes them. Mutations to seeded objects are not
   * snapshot-restored on rollback — seed only single-op transactions whose
   * ops validate before mutating.
   */
  parts?: Map<string, Slide>
  /** The ops come from an agent: text hidden from AI stays out of reach of the ops (withhold-guard.ts). */
  withhold?: boolean
  ops: Op[]
}

export interface OpFailure {
  index: number
  op: Op
  /** Guided error: states what failed AND how to fix it. */
  error: string
}

export interface TxnResult {
  applied: boolean
  dryRun?: boolean
  records?: OpRecord[]
  /** dry-run: the validated plan, one line per op */
  plan?: string[]
  failures?: OpFailure[]
}

interface Snapshot {
  slides: OpenedPptx['deck']['slides']
  entries: Map<string, unknown>
  size: OpenedPptx['deck']['size']
}

function takeSnapshot(opened: OpenedPptx): Snapshot {
  return {
    slides: structuredClone(opened.deck.slides),
    entries: new Map(opened.archive.entries as Map<string, unknown>),
    size: { ...opened.deck.size },
  }
}

function restoreSnapshot(opened: OpenedPptx, snap: Snapshot): void {
  opened.deck.slides = snap.slides
  opened.deck.size = snap.size
  const entries = opened.archive.entries as Map<string, unknown>
  entries.clear()
  for (const [k, v] of snap.entries) entries.set(k, v)
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

/**
 * Progressive identity hardening for foreign decks: any element an op just
 * rewrote gets an a16:creationId minted into its bytes if it lacks one
 * (idempotent), so its durable id upgrades from the cNvPr fallback to a GUID
 * that survives renumbering. The executor is the single write gateway, which
 * makes this the one choke point; untouched elements keep their exact bytes.
 * Deleted targets and group children (no top-level byte slice) resolve-fail
 * and are skipped. Part-addressed targets harden too — their bytes flush with
 * the part at transaction end.
 */
function hardenTargetIdentity(op: Op, ctx: OpContext): void {
  if (typeof op.target?.el !== 'string') return
  try {
    ensureCreationId(resolveElement(ctx, op, { allowPart: true }).el)
  } catch {
    /* nothing to harden */
  }
}

/** Serialize part-addressed (master/layout) edits back to entries — once per
    transaction — then re-materialize every deck slide: slides resolve
    inherited styles against the chrome, so their models are stale after it
    changes. Rolled-back transactions never reach this (mutations lived only
    in the discarded parse cache). */
function flushTouchedParts(opened: OpenedPptx, ctx: OpContext): void {
  if (ctx.touchedParts.size === 0) return
  const entries = opened.archive.entries as Map<string, unknown>
  for (const part of ctx.touchedParts) {
    const slide = ctx.parts.get(part)
    if (slide) entries.set(part, Buffer.from(patchSlideXml(slide), 'utf8'))
  }
  for (let i = 0; i < opened.deck.slides.length; i++) materializeSlide(opened, i)
}

export function runTxn(opened: OpenedPptx, req: TxnRequest): TxnResult {
  const ops = Array.isArray(req.ops) ? req.ops : []
  const ctx: OpContext = {
    opened,
    parts: new Map(req.parts ?? []),
    touchedParts: new Set(),
    ...(req.withhold ? { withhold: true } : {}),
  }
  const records: OpRecord[] = []
  let snapshot: Snapshot | undefined
  // The live model, entry buffers and op records stay in this closure. The
  // executor schedules operations by index, including re-entrant engine calls.
  function txn(action: string, arg: number | boolean) {
    switch (action) {
      case 'begin':
        ctx.touchedParts.clear()
        if (arg) snapshot = takeSnapshot(opened)
        return
      case 'rollback':
        if (snapshot) restoreSnapshot(opened, snapshot)
        snapshot = undefined
        return
      case 'flush':
        flushTouchedParts(opened, ctx)
        return
    }
    const op = ops[Number(arg)]!
    try {
      if (action === 'apply') {
        records.push(applyStamped(op, ctx))
        hardenTargetIdentity(op, ctx)
        return
      }
      if (typeof op !== 'object' || op === null || typeof op.op !== 'string') {
        throw new GuidedError('each op must be an object with an "op" name field.')
      }
      assertXmlSafeStrings(op)
      normalizeLengthUnits(op)
      lookup(op.op).validate(op, ctx)
      if (ctx.withhold) guardWithheld(op, ctx)
      if (!req.dryRun) return
      return {
        name: op.op,
        target: op.target
          ? {
              slide: String(op.target.slide),
              el: op.target.el ? String(op.target.el) : undefined,
            }
          : undefined,
      }
    } catch (e) {
      return { error: message(e), usage: typeof op?.op === 'string' ? opUsage(op.op) : undefined }
    }
  }
  const request = { count: ops.length, isolation: req.isolation, dryRun: req.dryRun }
  try {
    const result = call<TxnResult>('runTxn', [request, txn], ['request', 'txn'])
    if (result.records) result.records = records
    for (const failure of result.failures ?? []) {
      failure.op = ops.length ? ops[failure.index]! : { op: '(none)' }
    }
    return result
  } catch (error) {
    if (snapshot) restoreSnapshot(opened, snapshot)
    throw error
  }
}
