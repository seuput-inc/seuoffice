/**
 * Font obfuscation (spec §3 "Resources", §8 "Obfuscated fonts"), by the Rust
 * engine (crates/epub-engine `primitives`).
 *
 * Two schemes exist, and both XOR the start of the font with a key derived
 * from a book identifier, so hiding and revealing are the same operation:
 *
 * - IDPF (OCF "Font Obfuscation", `http://www.idpf.org/2008/embedding`): the
 *   key is the SHA-1 digest of the UTF-8 unique identifier with every XML
 *   whitespace character (U+0020, U+0009, U+000D, U+000A) removed; the first
 *   1040 bytes are XORed with the 20-byte key, repeated.
 * - Adobe (`http://ns.adobe.com/pdf/enc#RC`): the key is the 16 bytes of the
 *   UUID in the identifier (`urn:uuid:` prefix and dashes removed); the first
 *   1024 bytes are XORed with the 16-byte key, repeated.
 *
 * Neither is encryption, which is why they are the only two entries an
 * `encryption.xml` may list for a book to open.
 */
import { callEpub } from './engine'

export const IDPF_FONT_OBFUSCATION = 'http://www.idpf.org/2008/embedding'
export const ADOBE_FONT_OBFUSCATION = 'http://ns.adobe.com/pdf/enc#RC'

/** The two obfuscation algorithms a book may use; any other entry is DRM. */
export type FontObfuscationAlgorithm = typeof IDPF_FONT_OBFUSCATION | typeof ADOBE_FONT_OBFUSCATION

export function isFontObfuscationAlgorithm(value: string): value is FontObfuscationAlgorithm {
  return callEpub<boolean>('isFontObfuscationAlgorithm', [value])
}

/**
 * A new array, never one of `inputs`: the loader hands an input back where the
 * answer has the same bytes.
 */
function fresh(out: Uint8Array | null, ...inputs: Uint8Array[]): Uint8Array | null {
  return out !== null && inputs.includes(out) ? new Uint8Array(out) : out
}

/**
 * The key `algorithm` derives from `identifier`. Null when no key can be made
 * (an Adobe key needs a UUID).
 */
export function fontObfuscationKey(
  algorithm: FontObfuscationAlgorithm,
  identifier: string,
): Uint8Array | null {
  return callEpub('fontObfuscationKey', [algorithm, identifier])
}

/**
 * XORs the algorithm's prefix of `bytes` with a key from `fontObfuscationKey`;
 * returns a new array. Hiding and revealing are the same call.
 */
export function obfuscateFontWithKey(
  bytes: Uint8Array,
  algorithm: FontObfuscationAlgorithm,
  key: Uint8Array,
): Uint8Array {
  return fresh(callEpub('obfuscateFontWithKey', [bytes, algorithm, key]), bytes, key)!
}

/**
 * Hides a font under the key `identifier` gives. Returns a new array, or null
 * when no key can be made from `identifier`.
 */
export function obfuscateFont(
  bytes: Uint8Array,
  algorithm: FontObfuscationAlgorithm,
  identifier: string,
): Uint8Array | null {
  return fresh(callEpub('obfuscateFont', [bytes, algorithm, identifier]), bytes)
}

/**
 * Reveals a font hidden under the key `identifier` gives. The same XOR as
 * `obfuscateFont`, named for the direction the caller means.
 */
export function deobfuscateFont(
  bytes: Uint8Array,
  algorithm: FontObfuscationAlgorithm,
  identifier: string,
): Uint8Array | null {
  return fresh(callEpub('deobfuscateFont', [bytes, algorithm, identifier]), bytes)
}
