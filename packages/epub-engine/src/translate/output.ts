/**
 * The translated and the bilingual book (spec §8 "Result files"), built from
 * the stored book's bytes and the stored translation results. It runs where
 * the original bytes are (the editor's back end, the terminal command); the
 * original is never changed. The Rust engine builds it (crates/epub-engine
 * `translate::output`).
 *
 * The result is written the way a save is: every entry in the original
 * order, `mimetype` first and stored, untouched entries with their original
 * compressed bytes, and the changed text entries edited by range
 * replacements only (nothing is serialised from a tree):
 *
 * - a translated block: its content replaced by the translation (translated
 *   book; ruby readings are not in the translation), or a copy of the block
 *   inserted right after it with no `id` anywhere in it, marked with the
 *   target language and `EPUB_TRANSLATION_CLASS` (bilingual book). A
 *   structural text block (td, th, figcaption, dt, dd) and a list item keep
 *   their place in the table, figure or list instead (a copied li would
 *   renumber an ordered list): the bilingual book appends a line break
 *   and a marked span with the translation inside it;
 * - a translated chapter of the translated book: `lang` and `xml:lang` of its
 *   `html` set to the target, `dir="rtl"` for Arabic and Hebrew;
 * - the package document: titles, `dc:language`, a new `urn:uuid` unique
 *   identifier with the old one kept as `dc:source`, `dcterms:modified`
 *   (EPUB 3) and, for a vertical book going into a language that is not
 *   written vertically, `page-progression-direction="ltr"` on the spine (the
 *   translated chapters then get a style forcing horizontal writing);
 * - the contents labels of the nav and the NCX: the translation only;
 * - obfuscated fonts: revealed with the old key, hidden with the new one.
 *
 * An easy explanation (`mode` 'easy') is built the same way from the easy
 * results. Its titles also carry pdf-structure's `easyExplanationLabel` in
 * the target language, also a title that has no result, so the book does
 * not pass for a plain translation, and its `dc:language` is the target
 * language only, also when the original comes first. A plain build is
 * unchanged.
 *
 * Chapters not chosen, broken or fixed-layout ones, and chapters where no
 * block was translated are copied unchanged. Results may be partial (a
 * stopped job): a block without a result stays as it was and is reported.
 */
import type { TranslationMode } from '@seuoffice/pdf-structure'
import { callEpub } from '../engine'
import type { EpubOpenOptions } from '../open'

export const EPUB_TRANSLATION_CLASS = 'ieum-translation'

export type EpubTranslationOutputKind = 'translated' | 'bilingual'

/**
 * A stored result of one unit, keyed by `epubBlockKeyString(unit.key)`. The
 * store's `StoredTranslation.blocks` entries have this shape.
 */
export interface EpubTranslationOutcome {
  status: 'translated' | 'failed'
  /** the translation in the block notation; required when translated */
  text?: string
  /** why the unit stayed in the source language */
  reason?: string
}

export interface BuildTranslatedEpubOptions extends EpubOpenOptions {
  kind: EpubTranslationOutputKind
  /** target language code (a BCP 47 tag such as `en`, `zh-TW`) */
  lang: string
  /** spine indices that were chosen for translation; default every chapter */
  chapters?: Iterable<number>
  results: ReadonlyMap<string, EpubTranslationOutcome>
  /** the build time for `dcterms:modified`; the current time when left out */
  now?: () => Date
  /** the new identifier's UUID (`xxxxxxxx-xxxx-…`); a random v4 UUID when left out */
  uuid?: () => string
  /**
   * 'easy': the results are an easy explanation's, and the titles carry the
   * easy-explanation marker in `lang`. Default 'translate'.
   */
  mode?: TranslationMode
}

/**
 * Why a block stayed in the source language: the stored reason of a failed
 * result, `not-translated` when there is no result (a stopped job),
 * `placeholder-mismatch` when the stored translation does not fit the block
 * as it is now, `empty-translation` when it has no text.
 */
export type EpubUntranslatedReason =
  'not-translated' | 'placeholder-mismatch' | 'empty-translation' | (string & {})

export interface EpubUntranslatedBlock {
  /** spine index */
  chapter: number
  path: string
  /** the block id of `openChapter` */
  blockId: string
  reason: EpubUntranslatedReason
}

export interface EpubOriginalChapter {
  /** spine index */
  chapter: number
  path: string
  reason: 'not-chosen' | 'broken' | 'fixed-layout'
}

export interface EpubTranslationReport {
  /** chapter blocks that carry their translation */
  translatedBlocks: number
  /** blocks of the chosen chapters left in the source language, in book order */
  untranslatedBlocks: EpubUntranslatedBlock[]
  /** spine items copied as they were, in spine order */
  originalChapters: EpubOriginalChapter[]
}

/**
 * - `not-opened`: the bytes do not open as a book
 * - `fixed-layout`: the whole book is fixed-layout (it is not translated)
 * - `invalid-language`: `lang` is not a language tag
 * - `unknown-chapter`: a chosen index is not a spine index
 * - `broken-package`: the package document cannot be edited (not valid in
 *   its encoding, not readable for positions, no metadata)
 * - `not-well-formed`: an edited entry came out not well-formed (a bug)
 */
export type BuildTranslatedEpubRefusal =
  | 'not-opened'
  | 'fixed-layout'
  | 'invalid-language'
  | 'unknown-chapter'
  | 'broken-package'
  | 'not-well-formed'

export type BuildTranslatedEpubResult =
  | {
      ok: true
      bytes: Uint8Array
      report: EpubTranslationReport
      /** the result book's unique identifier (`urn:uuid:…`) */
      identifier: string
    }
  | {
      ok: false
      reason: BuildTranslatedEpubRefusal
      /** English, for the log; not for the screen */
      detail: string
    }

function randomUuid(): string {
  const crypto = globalThis.crypto
  if (typeof crypto?.randomUUID === 'function') return crypto.randomUUID()
  const b = crypto.getRandomValues(new Uint8Array(16))
  b[6] = (b[6]! & 0x0f) | 0x40
  b[8] = (b[8]! & 0x3f) | 0x80
  const hex = [...b].map((x) => x.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

/**
 * Builds the translated or bilingual book from the stored book's bytes and
 * the stored results (see the module comment). `results` holds the results
 * of `epubTranslationUnits(book, { chapters })` keyed by
 * `epubBlockKeyString(unit.key)`; any subset of them works.
 */
export async function buildTranslatedEpub(
  original: Uint8Array,
  options: BuildTranslatedEpubOptions,
): Promise<BuildTranslatedEpubResult> {
  const now = (options.now ?? (() => new Date()))().getTime()
  const uuid = (options.uuid ?? randomUuid)()
  return callEpub('buildTranslatedEpub', [
    original,
    {
      kind: options.kind,
      lang: options.lang,
      chapters: options.chapters === undefined ? null : [...options.chapters],
      results: [...options.results],
      now,
      uuid,
      mode: options.mode ?? null,
      limits: options.limits ?? null,
    },
  ])
}
