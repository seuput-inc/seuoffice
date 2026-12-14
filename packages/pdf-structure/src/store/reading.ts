/**
 * Entries of the reading assistant in the result store (reading-assist spec
 * 5.2): passage cards, AI highlight runs and their blocks, and insights.
 * Types and shape checks only; the store reads and writes them (store.ts).
 * Pure: no Node APIs.
 *
 * Layout under `docs/<docHash>/`:
 *
 *   passages/<id>.json
 *   highlights/<runId>/run.json
 *   highlights/<runId>/blocks/<pageFp>/<textHash>.<occurrence>.json
 *   insights/<lang>.json
 *
 * A file holds the entry plus the store's `format`; a run and an insights
 * entry also hold the time of their last write (`savedAt`), which only the
 * migration reads.
 */
import type { TranslationBlockKey } from './keys'
import { structure } from '../structure'

// ── entry types ──

/** an AI explanation or translation of a selected passage, kept beside the page */
export interface PassageCard {
  /** random, unique per document; a path segment */
  id: string
  kind: 'explain' | 'translate'
  /** 1-based original page at creation; found again by pageFingerprint on open */
  page: number
  pageFingerprint: string
  /** PDF user space, the same shape as MarkupInput.quads */
  quads: number[][]
  /** the selected text */
  excerpt: string
  /** hash of the normalized excerpt; the dedup key with pageFingerprint + kind + lang */
  passageHash: string
  /** translate only: target language code */
  lang?: string
  /** the answer */
  text: string
  provider: string
  model: string
  createdAt: number
  /** last write; the newer card wins when a migration meets an existing one */
  savedAt: number
  /** only after a PDF save that contained the note succeeded */
  savedAsNote?: true
}

/** what a caller writes: the store stamps savedAt */
export type PassageCardInput = Omit<PassageCard, 'savedAt'>

export const HIGHLIGHT_PRESET_IDS = ['research', 'contract', 'textbook', 'custom'] as const
export type HighlightPresetId = (typeof HIGHLIGHT_PRESET_IDS)[number]

/** labels per run */
export const HIGHLIGHT_MAX_LABELS = 5

export interface HighlightLabel {
  id: string
  name: string
  /** rgb, each 0-1 */
  color: [number, number, number]
}

/** one AI highlight run: a preset and its labels over the pages the person chose */
export interface HighlightRun {
  /** hash of presetId + the ordered label names; a path segment */
  runId: string
  presetId: HighlightPresetId
  /** 1..HIGHLIGHT_MAX_LABELS */
  labels: HighlightLabel[]
  /** 1-based original pages the person chose; the resume offer reopens the start window with them */
  pages: number[]
  provider: string
  model: string
  createdAt: number
}

export type HighlightSuggestionState = 'pending' | 'accepted' | 'dismissed'

export interface HighlightSuggestion {
  id: string
  labelId: string
  quote: string
  state: HighlightSuggestionState
}

/** the suggestions for one text block; keyed like a translation block */
export interface HighlightBlockEntry {
  key: TranslationBlockKey
  status: 'done' | 'failed'
  suggestions: HighlightSuggestion[]
  savedAt: number
}

/** what a caller writes: the store stamps savedAt */
export type HighlightBlockInput = Omit<HighlightBlockEntry, 'savedAt'>

/** the document overview in one language */
export interface InsightsEntry {
  lang: string
  summary3: [string, string, string]
  summary: string
  terms: { term: string; meaning: string; page: number }[]
  provider: string
  model: string
  createdAt: number
  /** every page whose text was sent */
  pageFingerprints: string[]
}

// ── shape checks ──

export const isSegment = (v: unknown): v is string =>
  typeof v === 'string' && structure<boolean>('store.segment', v)
export function asPassageCard(raw: unknown): PassageCard | null {
  return structure('store.passage', { raw })
}
export function asHighlightRun(raw: unknown): HighlightRun | null {
  return structure('store.run', { raw })
}
export function asHighlightBlock(
  raw: unknown,
  key: TranslationBlockKey,
  states?: Readonly<Record<string, HighlightSuggestionState>>,
): HighlightBlockEntry | null {
  return structure('store.highlight', { raw, key, states })
}
export function asInsights(raw: unknown): InsightsEntry | null {
  return structure('store.insights', { raw })
}
