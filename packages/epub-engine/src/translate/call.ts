/**
 * Batching and the model call of the book translation (spec §8): one batch
 * in, one result per unit out, in order.
 *
 * Each unit is sent in the block notation. A unit that comes back with
 * placeholders that do not match its own (checkNotation), empty, or not at
 * all is sent again, together with the other such units of the batch, up to
 * EPUB_TRANSLATION_MAX_RESENDS times; after that it stays in the source
 * language and is recorded as failed with the reason. Units that came back
 * right are not sent again.
 *
 * As in the PDF call: when no answer of the batch could be read at all, the
 * call throws JobUnitFailure (nothing is stored, resuming sends the batch
 * again), and run errors from `send` (rate limit, signed out, …) go to the
 * job engine untouched; it retries or stops.
 *
 * The Rust engine counts tokens, batches, writes each request and reads each
 * answer (crates/epub-engine `translate::call`); the loop that awaits the
 * host's provider stays here.
 *
 * `mode` 'easy' sends the easy instruction (with `mode: 'easy'` on each
 * request) and checks the answers the same way. Every unit is sent, also one
 * already in the target language.
 */
import {
  JobUnitFailure,
  TRANSLATION_MAX_RESENDS,
  type BatchOptions,
  type TranslationBlockResult,
  type TranslationJobItem,
  type TranslationModelCallOptions,
} from '@seuoffice/pdf-structure'
import { callEpub } from '../engine'
import { buildEpubTranslationRequest } from './prompt'
import type { EpubTranslationUnit } from './units'

/** times a batch's wrong units are sent again (spec §8: up to two, as for PDF) */
export const EPUB_TRANSLATION_MAX_RESENDS = TRANSLATION_MAX_RESENDS

/** why a unit stayed in the source language */
export type EpubTranslationFailureReason =
  'placeholder-mismatch' | 'empty-translation' | 'missing-translation'

/** what the model call needs of a unit */
export type EpubTranslationCallUnit = Pick<EpubTranslationUnit, 'text' | 'context'>

/** tokens one unit adds to a batch: its notation text plus the JSON around it */
export function epubUnitTokens(unit: Pick<EpubTranslationUnit, 'text'>): number {
  return callEpub<number>('epubUnitTokens', [{ text: unit.text }])
}

/**
 * Cut units into batches in order (the `batch` of the translation job). A
 * batch closes before the unit that would take it over the budget; a unit
 * over the budget on its own goes alone.
 */
export function batchEpubTranslationItems<B extends Pick<EpubTranslationUnit, 'text'>>(
  items: readonly TranslationJobItem<B>[],
  options: BatchOptions = {},
): TranslationJobItem<B>[][] {
  const batches = callEpub<number[][]>('batchEpubTranslationItems', [
    items.map((item) => item.block.text),
    options.maxTokens ?? null,
  ])
  return batches.map((batch) => batch.map((i) => items[i]!))
}

/** What the engine read of one answer for one unit asked. */
type Read =
  | { status: 'ok'; text: string }
  | { status: 'failed'; reason: EpubTranslationFailureReason }
  | { status: 'missing' }

/**
 * The `callModel` of the book translation job. `send` gets the PDF request
 * shape (system, prompt, lang, attempt, and `mode` for an easy explanation)
 * with the EPUB instruction.
 */
export function createEpubTranslationModelCall<B extends EpubTranslationCallUnit>(
  o: TranslationModelCallOptions,
): (batch: TranslationJobItem<B>[], signal: AbortSignal) => Promise<TranslationBlockResult[]> {
  const maxResends = o.maxResends ?? EPUB_TRANSLATION_MAX_RESENDS
  if (!Number.isInteger(maxResends) || maxResends < 0) {
    throw new RangeError(`epub translation: invalid resend count ${maxResends}`)
  }
  const easy = o.mode === 'easy'
  if (o.mode !== undefined && o.mode !== 'translate' && !easy) {
    throw new TypeError(`epub translation: invalid mode ${JSON.stringify(o.mode)}`)
  }
  return async (batch, signal) => {
    const results: (TranslationBlockResult | undefined)[] = batch.map(() => undefined)
    const reasons: EpubTranslationFailureReason[] = batch.map(() => 'missing-translation')
    let pending = batch.map((_, i) => i)
    let anyParsed = false
    for (let attempt = 0; attempt <= maxResends && pending.length > 0; attempt++) {
      if (signal.aborted) throw signal.reason
      const request = buildEpubTranslationRequest(
        o.lang,
        pending.map((i) => ({ id: String(i + 1), text: batch[i]!.block.text })),
        easy ? 'easy' : 'translate',
      )
      const answer = await o.send(
        { ...request, lang: o.lang, attempt, ...(easy ? { mode: 'easy' as const } : {}) },
        signal,
      )
      const read = callEpub<Read[] | null>('readTranslationAnswer', [
        answer,
        pending.map((i) => ({
          id: String(i + 1),
          text: batch[i]!.block.text,
          context: batch[i]!.block.context,
        })),
      ])
      if (!read) continue
      anyParsed = true
      pending = pending.filter((i, k) => {
        const got = read[k]!
        if (got.status === 'ok') {
          results[i] = { status: 'translated', text: got.text }
          return false
        }
        reasons[i] = got.status === 'missing' ? 'missing-translation' : got.reason
        return true
      })
    }
    if (!anyParsed) throw new JobUnitFailure('unparseable-response')
    return results.map((r, i) => r ?? { status: 'failed', reason: reasons[i]! })
  }
}
