/**
 * The default target language of a book translation (spec §8): the UI
 * language, or English when the book is already in the UI language. The
 * book's language is its first `dc:language`; a book that names none (or
 * only `und`) gets pdf-structure's script-based guess from its text, with
 * that guess's limits (every Latin-script book reads as `en`). An easy
 * explanation (`mode` 'easy') defaults to the UI language always, also for a
 * book written in it. The Rust engine decides (crates/epub-engine
 * `translate::language`).
 */
import type { TranslationMode, defaultTargetLanguage } from '@seuoffice/pdf-structure'
import { callEpub, callEpubOptional } from '../engine'
import type { EpubTranslationUnit } from './units'

type TargetLanguage = ReturnType<typeof defaultTargetLanguage>

/** the book's language: the first named `dc:language`, else the guess from `sampleText` */
export function epubBookLanguage(
  languages: readonly string[],
  sampleText: string,
): string | undefined {
  return callEpubOptional<string>('epubBookLanguage', [languages, sampleText])
}

/**
 * The default target: the UI language (normalized to one of the 21), or
 * English when the book's language has the same primary subtag. `mode`
 * 'easy': the UI language, whatever the book's language.
 */
export function defaultEpubTargetLanguage(
  uiLanguage: string,
  bookLanguages: readonly string[],
  sampleText: string,
  mode: TranslationMode = 'translate',
): TargetLanguage {
  return callEpub<TargetLanguage>('defaultEpubTargetLanguage', [
    uiLanguage,
    bookLanguages,
    sampleText,
    mode,
  ])
}

/** the chapter text of the units, in order, up to the guess's sample size */
export function epubSampleText(units: readonly EpubTranslationUnit[]): string {
  return callEpub<string>('epubSampleText', [
    units.map((unit) => ({ page: unit.page, plainText: unit.plainText })),
  ])
}
