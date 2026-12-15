/**
 * Store keys of a book translation (spec §8). They have the shape of the PDF
 * translation keys (pdf-structure `TranslationBlockKey`) so the same result
 * store and job engine serve both:
 * - the "page fingerprint" of a chapter block is the SHA-256 hex of the
 *   chapter's path inside the package (the store takes only
 *   `[A-Za-z0-9_-]{1,128}` segments, so the path itself cannot be used);
 * - title and contents units share one fixed fingerprint;
 * - the text hash is that of the unit's notation text, normalized as the PDF
 *   keys normalize their source text, so a formatting change is a new key.
 *
 * `epubTranslationKeys` and `epubBlockKeyString` give exactly what
 * pdf-structure's `translationBlockKeys` and `blockKeyString` give (the job
 * engine computes those); they live here because pdf-structure exports its
 * key helpers only from its Node-only store entry. A test holds them equal.
 *
 * Changing any value here loses every stored book translation. The Rust
 * engine computes them (crates/epub-engine `translate::keys`).
 */
import type { InlineRun } from '@seuoffice/pdf-structure'
import type { TranslationBlockKey } from '@seuoffice/pdf-structure/store'
import { callEpub } from '../engine'

/** the text the title and contents fingerprint is made from; never change it */
export const EPUB_METADATA_FINGERPRINT_SOURCE = 'epub-translation:title-and-contents'

/**
 * page fingerprint of every title and contents unit: the SHA-256 hex of
 * EPUB_METADATA_FINGERPRINT_SOURCE, written out so that it is there before
 * the engine starts (a test holds it equal)
 */
export const EPUB_METADATA_FINGERPRINT =
  'adbdedae04b74ed92f1c3502ff314917095d40a772e5fe9a1ff7dccb795a714e'

/** page fingerprint of a chapter: SHA-256 hex of its zip entry path */
export function epubChapterFingerprint(path: string): string {
  return callEpub<string>('epubChapterFingerprint', [path])
}

/**
 * One key per unit, in the given order: fingerprint, text hash (of the text
 * NFC-normalized, whitespace runs collapsed and trimmed, as pdf-structure
 * hashes), and how many earlier units with that fingerprint had the same hash.
 */
export function epubTranslationKeys(
  units: readonly { runs: readonly InlineRun[]; pageFingerprint: string }[],
): TranslationBlockKey[] {
  return callEpub('epubTranslationKeys', [
    units.map((u) => ({ runs: u.runs, pageFingerprint: u.pageFingerprint })),
  ])
}

/** the map key of a block in a stored translation (`StoredTranslation.blocks`) */
export function epubBlockKeyString(key: TranslationBlockKey): string {
  return callEpub<string>('epubBlockKeyString', [key])
}

/** document key of a book: SHA-256 hex of the file bytes */
export async function epubDocumentHash(bytes: Uint8Array): Promise<string> {
  return callEpub<string>('epubDocumentHash', [bytes])
}
