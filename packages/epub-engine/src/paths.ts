/**
 * Zip-safe path handling for hrefs found inside a book (spec §3 "Resources"),
 * by the Rust engine (crates/epub-engine `primitives`).
 *
 * Every href is resolved against the zip entry that contains it. `..` stops at
 * the zip root, so no resolved path can name anything outside the archive, and
 * a target that carries a URL scheme (`https:`, `file:`, `data:`, a drive
 * letter) or is protocol-relative (`//host`) is never a zip entry at all.
 */
import { callEpub } from './engine'

/** A zip entry path plus the fragment that pointed into it. */
export interface ResolvedHref {
  /** normalised zip entry path, without a leading slash */
  path: string
  /** the part after `#`, percent-decoded; null when there was none or it was empty */
  fragment: string | null
}

/** True when `href` points outside the zip: it has a scheme or is protocol-relative. */
export function hasUrlScheme(href: string): boolean {
  return callEpub<boolean>('hasUrlScheme', [href])
}

/** `path` with dot segments and duplicate slashes collapsed; `..` stops at the zip root. */
export function normalizeZipPath(path: string): string {
  return callEpub<string>('normalizeZipPath', [path])
}

/** The directory part of a zip path, with its trailing slash ('' at the root). */
export function directoryOf(path: string): string {
  return callEpub<string>('directoryOf', [path])
}

/** The last segment of a zip path. */
export function fileNameOf(path: string): string {
  return callEpub<string>('fileNameOf', [path])
}

/**
 * Resolves `href`, found in the entry `basePath`, to a zip entry path.
 * Returns null for a target with a scheme. An empty href or a bare fragment
 * names `basePath` itself.
 */
export function resolveHref(basePath: string, href: string): ResolvedHref | null {
  return callEpub('resolveHref', [basePath, href])
}
