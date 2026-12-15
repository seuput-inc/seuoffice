/**
 * Block edits, each expressed as range replacements on the chapter source,
 * made by the Rust engine (crates/epub-engine `edits`).
 *
 * Nothing outside the edited blocks is rewritten: a text edit replaces the
 * block's inner range; split, merge, insert and delete only write the tags at
 * the seams they create. Flowing blocks (p, h1–h6, li, blockquote, div) take
 * every edit; structural text blocks (td, th, figcaption, dt, dd) only take
 * text edits, line breaks and bold/italic.
 */
import { chapterFromWire, chapterRef, type OpenChapter, type WireChapter } from './blocks'
import { callEpub } from './engine'
import type { RangeReplacement } from './ranges'

export type BlockEdit =
  /** Replace the block's text with notation; its placeholders must match. */
  | { op: 'replace'; blockId: string; text: string; dropRuby?: boolean }
  /** Insert a new block of the same tag and attributes (minus id) after this one. */
  | { op: 'insert_after'; blockId: string; text: string }
  /** Delete the block; an id it had survives as an empty span in a flowing sibling. */
  | { op: 'delete'; blockId: string }
  /** Enter: split the block at a plain-text offset. */
  | { op: 'split'; blockId: string; offset: number }
  /** Backspace at the start (`previous`) or Delete at the end (`next`). */
  | { op: 'merge'; blockId: string; with: 'previous' | 'next' }
  /** Shift+Enter: a `br` at a plain-text offset. */
  | { op: 'line_break'; blockId: string; offset: number }
  /** Ctrl+B / Ctrl+I on the plain-text range `[start, end)`. */
  | { op: 'toggle_mark'; blockId: string; mark: 'bold' | 'italic'; start: number; end: number }

export type EditRefusalCode =
  | 'unknown-block'
  | 'not-flowing'
  | 'invalid-notation'
  | 'no-neighbour'
  | 'no-anchor-host'
  | 'bad-offset'
  | 'not-well-formed'

export interface EditRefusal {
  code: EditRefusalCode
  message: string
}

export type EditReplacements =
  { ok: true; replacements: RangeReplacement[] } | { ok: false; refusal: EditRefusal }

export type EditResult =
  | { ok: true; map: OpenChapter; replacements: RangeReplacement[]; created: string[] }
  | { ok: false; refusal: EditRefusal }

/** The new map an edit answers: the one given when nothing changed. */
function mapAfter(
  given: OpenChapter,
  wire: (WireChapter & { source: string }) | null,
): OpenChapter {
  return wire === null ? given : (chapterFromWire(wire.source, wire) as OpenChapter)
}

/** The replacements one edit makes on `map.source`, or why it is refused. */
export function blockEditReplacements(map: OpenChapter, edit: BlockEdit): EditReplacements {
  return callEpub('blockEditReplacements', [chapterRef(map), edit])
}

/**
 * Applies one edit: the new block map (ids carried over, new blocks with
 * fresh ids listed in `created`) and the replacements that made it.
 */
export function applyBlockEdit(map: OpenChapter, edit: BlockEdit): EditResult {
  const result = callEpub<
    | {
        ok: true
        map: (WireChapter & { source: string }) | null
        replacements: RangeReplacement[]
        created: string[]
      }
    | { ok: false; refusal: EditRefusal }
  >('applyBlockEdit', [chapterRef(map), edit])
  if (!result.ok) return result
  return { ...result, map: mapAfter(map, result.map) }
}

/**
 * Applies edits in order, all or nothing. Block ids in later edits refer to
 * the chapter as the earlier edits left it. The replacements are composed
 * into one list against the original `map.source`.
 */
export function applyBlockEdits(
  map: OpenChapter,
  edits: readonly BlockEdit[],
):
  | { ok: true; map: OpenChapter; replacements: RangeReplacement[]; created: string[] }
  | { ok: false; index: number; refusal: EditRefusal } {
  const result = callEpub<
    | {
        ok: true
        map: (WireChapter & { source: string }) | null
        replacements: RangeReplacement[]
        created: string[]
      }
    | { ok: false; index: number; refusal: EditRefusal }
  >('applyBlockEdits', [chapterRef(map), edits])
  if (!result.ok) return result
  return { ...result, map: mapAfter(map, result.map) }
}
