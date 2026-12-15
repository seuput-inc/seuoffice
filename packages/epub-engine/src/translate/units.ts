/**
 * Translation units of a book (spec §8): every editable block of the chosen
 * chapters, in the block notation with ruby readings left out, and the book's
 * title (`dc:title`) and contents labels (`nav` and `toc.ncx`).
 *
 * A unit carries where it came from (a chapter block, or the titles and
 * contents entries that share its text), so the translated book can be
 * rebuilt from the stored results. Units are plain data: they can cross a
 * process boundary.
 *
 * Left out, as in the PDF translation: blocks and labels without a letter
 * (numbers, pictures alone). Chapters that are read-only are left out whole
 * and reported: broken chapters (not well-formed XML, or text that is not
 * valid in its encoding) and fixed-layout ones. The Rust engine makes them
 * (crates/epub-engine `translate::units`, `translate::book_units`).
 */
import type { InlineRun } from '@seuoffice/pdf-structure'
import type { TranslationBlockKey } from '@seuoffice/pdf-structure/store'
import { chapterRef, type OpenChapter } from '../blocks'
import { callEpub } from '../engine'
import type { NotationContext } from '../notation'
import { bookHandle } from '../open'
import type { EpubBook } from '../types'

/** the `page` of title and contents units (chapter blocks carry their spine index) */
export const EPUB_METADATA_PAGE = -1

/** where a unit's text is in the book */
export type EpubUnitSource =
  /** a block of a chapter: the spine index, the chapter's zip path and the block id of `openChapter` */
  | { kind: 'block'; spineIndex: number; path: string; blockId: string }
  /** the `index`-th `dc:title` (`metadata.titles`) */
  | { kind: 'title'; index: number }
  /** the `index`-th entry of the nav `toc` list, as `navTocEntries` lists them */
  | { kind: 'nav'; index: number }
  /** the `index`-th NCX navPoint, as `ncxEntries` lists them */
  | { kind: 'ncx'; index: number }

/**
 * One unit to translate. It fills the job engine's `TranslationSourceBlock`:
 * `runs` is one text run holding the notation text (so the store key follows
 * the formatting too), `page` the spine index (EPUB_METADATA_PAGE for title
 * and contents units).
 */
export interface EpubTranslationUnit {
  runs: InlineRun[]
  pageFingerprint: string
  page: number
  /** the unit's store key */
  key: TranslationBlockKey
  /** the notation text sent to the model */
  text: string
  /** the text without notation, for language guessing */
  plainText: string
  /** what a returned notation must match (no placeholders for title and contents) */
  context: NotationContext
  /** a chapter block: one source; title and contents: every place with this text */
  sources: EpubUnitSource[]
}

/** a chosen chapter whose blocks stay in the source language */
export interface EpubSkippedChapter {
  index: number
  path: string
  reason: 'broken' | 'fixed-layout'
}

export interface EpubTranslationUnits {
  /** title and contents units first, then the chapters' blocks in spine order */
  units: EpubTranslationUnit[]
  skipped: EpubSkippedChapter[]
}

export interface EpubTranslationUnitOptions {
  /** spine indices (`spine.items[].index`) to translate; default every chapter */
  chapters?: Iterable<number>
}

/** the units of one open chapter, keyed by its path */
export function chapterTranslationUnits(
  map: OpenChapter,
  chapter: { index: number; path: string },
): EpubTranslationUnit[] {
  return callEpub('chapterTranslationUnits', [
    chapterRef(map),
    { index: chapter.index, path: chapter.path },
  ])
}

/** the labels title and contents units are made of */
export interface EpubMetadataLabels {
  /** every `dc:title`, in order */
  titles: readonly string[]
  /** the nav `toc` entries' titles, in `navTocEntries` order */
  nav: readonly string[]
  /** the NCX navPoints' labels, in `ncxEntries` order */
  ncx: readonly string[]
}

/**
 * One unit per distinct label text (whitespace collapsed), listing every
 * place it appears, so the same label is translated once and the same way
 * everywhere. Labels are plain text: the unit text only escapes `&`, `<`, `>`.
 */
export function metadataTranslationUnits(labels: EpubMetadataLabels): EpubTranslationUnit[] {
  return callEpub('metadataTranslationUnits', [
    { titles: labels.titles, nav: labels.nav, ncx: labels.ncx },
  ])
}

/** @internal The engine handle of an open book; throws for any other object. */
export function openHandle(book: EpubBook): number {
  const handle = bookHandle(book)
  if (handle === null) throw new Error('the book was not opened by openEpub, or is closed')
  return handle
}

/**
 * The contents labels of both tables of contents a book may carry: the EPUB 3
 * nav `toc` and the NCX (the spine's `toc` item, else the first NCX in the
 * manifest). A missing or unreadable one gives no labels.
 */
export async function epubTocLabels(book: EpubBook): Promise<{ nav: string[]; ncx: string[] }> {
  return callEpub('epubTocLabels', [openHandle(book)])
}

/**
 * The translation units of a book: title and contents, then the editable
 * blocks of the chosen chapters in spine order. Chapters are read from the
 * book as it is stored (save before translating). A chapter file listed twice
 * in the spine gives its units once.
 */
export async function epubTranslationUnits(
  book: EpubBook,
  options: EpubTranslationUnitOptions = {},
): Promise<EpubTranslationUnits> {
  const chapters = options.chapters === undefined ? null : [...options.chapters]
  return callEpub('epubTranslationUnits', [openHandle(book), chapters])
}
