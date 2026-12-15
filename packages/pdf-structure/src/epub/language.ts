/**
 * dc:language for an EPUB (spec §5): guessed from the script of the body
 * text, falling back to the UI language.
 *
 * This is a tunable heuristic, not language identification. Each script maps
 * to the language most books in it are written in, so a French book reads as
 * `en` and a Persian one as `ar`. The conversion dialog lets the user correct
 * it, and callers that know the language pass it explicitly. These public
 * constants mirror the shared script classifier in epub-engine.
 */
import { structure } from '../structure'
import type { DocumentTree } from '../tree/types'
import { languageTag } from './xml'

/** weighted letter count below which the text is too thin to guess from */
export const MIN_LANGUAGE_SCORE = 20
/**
 * weight of one Han / Kana / Hangul character against one letter of an
 * alphabet: a CJK character carries roughly a syllable or a word, so mixed
 * text with embedded English terms still reads as its CJK language
 */
export const CJK_WEIGHT = 2
/** share of kana in Han + kana from which Han text reads as Japanese, not Chinese */
export const KANA_SHARE_FOR_JA = 0.1
/** characters of body text sampled for the guess */
export const LANGUAGE_SAMPLE_CHARS = 100_000

export interface EpubLanguageOptions {
  /** explicit dc:language; skips the guess */
  language?: string
  /** UI language, used when the guess finds no dominant script */
  uiLanguage?: string
}

export function guessLanguageFromText(text: string): string | undefined {
  return (
    structure<string | null>('export.guess', {
      text: text.slice(0, LANGUAGE_SAMPLE_CHARS).replace(/[\uD800-\uDFFF]/gu, '\uFFFD'),
    }) ?? undefined
  )
}

function sampleTree(tree: DocumentTree, include?: (b: { translationOf?: string }) => boolean) {
  function scope<T extends { translationOf?: string }>(b: T) {
    return { ...b, excluded: include ? !include(b) : false }
  }
  return {
    variant: tree.variant,
    targetLanguage: languageTag(tree.targetLanguage),
    blocks: tree.blocks.map((b) => {
      if (b.kind === 'image') return { kind: b.kind, caption: b.caption && scope(b.caption) }
      if (b.kind === 'pageImage') return { kind: b.kind }
      return scope(b)
    }),
    footnotes: tree.footnotes.map((f) => ({ blocks: f.blocks.map(scope) })),
  }
}

export function treeSampleText(
  tree: DocumentTree,
  include?: (b: { translationOf?: string }) => boolean,
): string {
  return structure('export.sample', sampleTree(tree, include))
}

export function epubLanguages(tree: DocumentTree, options: EpubLanguageOptions): string[] {
  return structure('export.languages', {
    tree: sampleTree(tree),
    language: languageTag(options.language),
    uiLanguage: languageTag(options.uiLanguage),
  })
}
