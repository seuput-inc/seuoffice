/**
 * The book translation instruction and the message for one batch (spec §8),
 * written by the Rust engine (crates/epub-engine `translate::prompt`).
 *
 * The message is the PDF translation's: the blocks go as JSON data between
 * <document_blocks> markers, one entry per block with a short id, and the
 * answer is read as pdf-structure's `parseTranslationOutput` reads it. Only
 * the instruction differs: it describes the EPUB block notation (spec §7)
 * instead of the PDF placeholders. The PDF instruction stays as it is.
 *
 * An easy explanation (`mode` 'easy') has its own instruction: the same
 * notation, block and data rules, pdf-structure's `easyStyleLines` in place
 * of the translation writing rules, and no rule returning a block already in
 * the target language unchanged. Blocks go as whole texts, as for a plain
 * book translation.
 */
import type { TranslationMode, TranslationRequest } from '@seuoffice/pdf-structure'
import { callEpub } from '../engine'

export interface EpubTranslationRequestBlock {
  /** id of the block inside this batch ("1", "2", …) */
  id: string
  /** the block text in the notation */
  text: string
}

/** the system prompt for translating book text into `lang`; `mode` 'easy': for an easy explanation */
export function epubTranslationSystemPrompt(
  lang: string,
  mode: TranslationMode = 'translate',
): string {
  return callEpub<string>('epubTranslationSystemPrompt', [lang, mode])
}

/**
 * the request for one batch (or the blocks of it being sent again); `mode`
 * 'easy': for an easy explanation (the same data, its own instruction)
 */
export function buildEpubTranslationRequest(
  lang: string,
  blocks: readonly EpubTranslationRequestBlock[],
  mode: TranslationMode = 'translate',
): TranslationRequest {
  return callEpub('buildEpubTranslationRequest', [
    lang,
    blocks.map((b) => ({ id: b.id, text: b.text })),
    mode,
  ])
}
