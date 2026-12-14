/**
 * Text entries of a book are UTF-8 or UTF-16 (OCF), decoded and encoded by the
 * Rust engine (crates/epub-engine `primitives`). The encoding is taken from a
 * byte order mark, else UTF-8. A BOM stays in the decoded text as U+FEFF so
 * that offsets into the text cover the whole entry and the entry can be
 * written back with the same bytes.
 */
import { callEpub } from './engine'

export type EpubTextEncoding = 'utf-8' | 'utf-16le' | 'utf-16be'

export interface DecodedText {
  text: string
  encoding: EpubTextEncoding
  /**
   * False when the bytes are not valid in `encoding`; `text` then carries
   * replacement characters and must not be written back.
   */
  valid: boolean
}

/** Decodes a text entry, keeping a BOM, and says whether the bytes were valid. */
export function decodeEntryText(bytes: Uint8Array): DecodedText {
  return callEpub('decodeEntryText', [bytes])
}

/** Encodes text in `encoding`; the inverse of `decodeEntryText` for valid text. */
export function encodeEntryText(text: string, encoding: EpubTextEncoding): Uint8Array {
  return callEpub('encodeEntryText', [text, encoding])
}
