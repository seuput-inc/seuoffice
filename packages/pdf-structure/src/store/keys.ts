/**
 * Translation block keys (spec §6). Pure: no Node APIs, so environment-free
 * callers (the job engine) can import this file directly.
 *
 * A block's key is the fingerprint of the page it starts on, the hash of its
 * normalized source text, and how many earlier blocks on that page had the
 * same hash. A block stitched across pages belongs to its start page. Running
 * again over a different page range yields the same keys for the same text;
 * a page whose text changed (AI-read) yields new keys.
 */
import { structure } from '../structure'
import type { InlineRun } from '../tree/types'
import type { TextUnit } from '../tree/derive'

export interface TranslationBlockKey {
  /** fingerprint of the page the block starts on */
  pageFingerprint: string
  /** SHA-256 hex of normalizeSourceText(runs) */
  textHash: string
  /** 0-based index of this hash among the blocks of that page */
  occurrence: number
}

/** source text as hashed for the key: NFC, whitespace runs collapsed, trimmed */
export function normalizeSourceText(runs: readonly InlineRun[]): string {
  return structure('store.normalize', runs)
}

/** one key per unit, in the given (reading) order */
export function translationBlockKeys(
  units: readonly Pick<TextUnit, 'runs' | 'pageFingerprint'>[],
): TranslationBlockKey[] {
  return structure(
    'store.keys',
    units.map(({ runs, pageFingerprint }) => ({ runs, pageFingerprint })),
  )
}

/** stable string form, used as the map key of StoredTranslation.blocks */
export function blockKeyString(key: TranslationBlockKey): string {
  return `${key.pageFingerprint}:${key.textHash}:${key.occurrence}`
}
