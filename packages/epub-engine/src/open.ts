/**
 * Opening a book (spec §3), by the Rust engine (crates/epub-engine `open`).
 * The checks run in the spec's order and the first one that fails decides
 * the refusal:
 *
 * 1. the zip gate (metered inflation, then declared sizes)   → `damaged` / `too-large`
 * 2. `META-INF/container.xml` names a package document        → `not-epub`
 * 3. no `rights.xml`; `encryption.xml` lists only obfuscated fonts → `drm`
 * 4. the package document is XML with a manifest and a spine   → `not-epub`
 *
 * The order and compression of the `mimetype` entry are not checked. Nothing
 * is unpacked before the zip gate passes, and chapters are read only when
 * asked for (the spine-built table of contents, used when a book has none,
 * is the one exception).
 *
 * The opened archive stays in the engine, named by a handle the book object
 * holds; `close()` lets it go, and a finalizer does when the object is
 * collected without one.
 */
import { DEFAULT_ZIP_LIMITS, type ZipLimits } from '@seuoffice/zip-gate'
import type { DecodedText } from './encoding'
import { callEpub } from './engine'
import type { EpubBook, EpubBookInfo, EpubOpenResult, EpubRefusalReason } from './types'

/** The limits a book is opened with: the ones the other document engines share. */
export const EPUB_ZIP_LIMITS: ZipLimits = DEFAULT_ZIP_LIMITS

export interface EpubOpenOptions {
  /** zip limits to open with; `EPUB_ZIP_LIMITS` when left out */
  limits?: ZipLimits
  /**
   * Kept for callers written for the TypeScript engine, which read the bytes
   * in place when handed over. The engine always reads its own copy, and
   * never changes the bytes it is given.
   */
  takeOwnership?: boolean
}

/** The engine handle of each book this module opened and has not closed. */
const handles = new WeakMap<EpubBook, number>()

const finalizer =
  typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry<number>((handle) => {
        try {
          callEpub('closeBook', [handle])
        } catch {
          // the engine is gone with the page or process
        }
      })
    : null

/**
 * @internal The engine handle of a book `openEpub` gave out and that is still
 * open; null for any other object.
 */
export function bookHandle(book: EpubBook): number | null {
  return handles.get(book) ?? null
}

/** @internal How many books the engine holds open, for tests of their release. */
export function openBookCount(): number {
  return callEpub<number>('openBookCount', [])
}

function bookFrom(info: EpubBookInfo, handle: number): EpubBook {
  const reading = <T>(fn: string, path: string): Promise<T> => {
    try {
      return Promise.resolve(callEpub<T>(fn, [handle, path]))
    } catch (error) {
      return Promise.reject(error)
    }
  }
  const book: EpubBook = {
    ...info,
    has: (path) => callEpub<boolean>('bookHas', [handle, path]),
    read: (path) => reading<Uint8Array | null>('bookRead', path),
    readText: (path) => reading<DecodedText | null>('bookReadText', path),
    readForRendering: (path) => reading<Uint8Array | null>('bookReadForRendering', path),
    close: () => {
      if (!handles.has(book)) return
      handles.delete(book)
      finalizer?.unregister(book)
      callEpub('closeBook', [handle])
    },
  }
  handles.set(book, handle)
  finalizer?.register(book, handle, book)
  return book
}

/**
 * Opens a book held in memory. Never throws for anything in the file and
 * never changes the bytes it is given.
 */
export async function openEpub(
  input: Uint8Array,
  options: EpubOpenOptions = {},
): Promise<EpubOpenResult> {
  const result = callEpub<
    | { ok: true; handle: number; info: EpubBookInfo }
    | { ok: false; reason: EpubRefusalReason; detail: string }
  >('openEpub', [input, options.limits ?? null])
  if (!result.ok) return result
  return { ok: true, book: bookFrom(result.info, result.handle) }
}
