/**
 * Saving a book (spec §6, invariant §12.1), by the Rust engine
 * (crates/epub-engine `save`). The zip is written anew:
 *
 * - `mimetype` first, stored, with no extra field; added when the original
 *   lacks it (its content is kept when it has one);
 * - every other entry in the original archive order, with its original date,
 *   compression method and, when unchanged, its original compressed bytes;
 * - an edited chapter is its original decoded text with only the given range
 *   replacements applied, encoded back with its original encoding and BOM;
 * - an EPUB 3 package document gets its `dcterms:modified` value set to the
 *   save time, as one more range replacement (or one inserted `meta` line).
 *   An EPUB 2 package document is never touched.
 *
 * Nothing is serialised from a tree. When no entry's text would change the
 * result says so and the caller must not write the file at all.
 */
import { callEpub } from './engine'
import { bookHandle, type EpubOpenOptions } from './open'
import type { RangeReplacement } from './ranges'
import type { EpubBook } from './types'

/** Range replacements per entry path, each against that entry's decoded text. */
export type EpubChapterEdits =
  | ReadonlyMap<string, readonly RangeReplacement[]>
  | Readonly<Record<string, readonly RangeReplacement[]>>

export interface EpubSaveOptions extends EpubOpenOptions {
  /** the save time for `dcterms:modified`; the current time when left out */
  now?: () => Date
}

/**
 * Why a save was refused. Nothing is written in any of these cases.
 * - `not-opened`: the original bytes do not open as a book, or the book given
 *   was not opened by `openEpub`
 * - `unknown-entry`: an edit names a path the archive does not have
 * - `broken`: the entry was not well-formed (or not valid in its encoding) to
 *   begin with; such an entry is never edited
 * - `invalid-replacements`: the replacements overlap or fall outside the text
 * - `not-well-formed`: the entry is not well-formed after the replacements
 */
export type EpubSaveRefusalReason =
  'not-opened' | 'unknown-entry' | 'broken' | 'invalid-replacements' | 'not-well-formed'

export type EpubSaveResult =
  /** nothing changed: do not write the file */
  | { ok: true; changed: false }
  | {
      ok: true
      changed: true
      bytes: Uint8Array
      /** archive paths of the edited entries whose text changed, in archive order */
      changedChapters: string[]
    }
  | {
      ok: false
      reason: EpubSaveRefusalReason
      /** the entry the refusal is about; null for `not-opened` */
      path: string | null
      /** English, for the log; not for the screen */
      detail: string
    }

/** `YYYY-MM-DDThh:mm:ssZ` in UTC, as `dcterms:modified` wants it. */
export function formatModifiedTimestamp(date: Date): string {
  return callEpub<string>('formatModifiedTimestamp', [date.getTime()])
}

/**
 * @internal Hides named references XML does not define (`&nbsp;` in a title)
 * behind filler of the same length, so the package can be read for positions only.
 */
export function maskUndefinedEntities(text: string): string {
  return callEpub<string>('maskUndefinedEntities', [text])
}

/**
 * The range replacements that set an EPUB 3 package document's
 * `dcterms:modified` to `timestamp`: the value of each such `meta` that does
 * not refine another element, or one inserted `meta` line at the end of
 * `metadata` when there is none. Null when the package has no `metadata`.
 */
export function modifiedReplacements(
  opfText: string,
  timestamp: string,
): RangeReplacement[] | null {
  return callEpub('modifiedReplacements', [opfText, timestamp])
}

function editEntries(edits: EpubChapterEdits): [string, readonly RangeReplacement[]][] {
  return edits instanceof Map
    ? [...(edits as ReadonlyMap<string, readonly RangeReplacement[]>)]
    : Object.entries(edits as Readonly<Record<string, readonly RangeReplacement[]>>)
}

/**
 * Writes `original` again with the edits applied (see the module comment).
 * `original` is the book's bytes, which pass the zip gate again here, or a
 * book `openEpub` opened (and so gated) already, which is saved from the
 * archive the engine holds for it without opening it again. Neither is ever
 * changed, and both give the same bytes.
 */
export async function saveEpub(
  original: Uint8Array | EpubBook,
  edits: EpubChapterEdits,
  options: EpubSaveOptions = {},
): Promise<EpubSaveResult> {
  const bytes = ArrayBuffer.isView(original) ? original : null
  const handle = bytes === null ? bookHandle(original as EpubBook) : null
  if (bytes === null && handle === null) {
    return {
      ok: false,
      reason: 'not-opened',
      path: null,
      detail: 'the book was not opened by openEpub',
    }
  }
  const now = (options.now ?? (() => new Date()))().getTime()
  return callEpub('saveEpub', [bytes, handle, editEntries(edits), options.limits ?? null, now])
}
