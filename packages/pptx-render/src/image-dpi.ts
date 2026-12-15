import { utf8Length } from '@seuoffice/engine-wasm'
import { renderCall } from './wasm'
/**
 * Image resolution tag (PNG pHYs / JPEG JFIF density, EXIF X/YResolution when JFIF
 * declares none) read from a base64 data URL or raw bytes.
 * PowerPoint sizes a:tile cells by this tag (measured: a 128px 75dpi JFIF texture tiles
 * at 1.71in, a 1460px 150dpi PNG at 9.73in); untagged bitmaps fall back to 144dpi.
 */

export interface ImageDpi {
  x: number
  y: number
}

/** Only the header region is decoded: pHYs precedes IDAT and JFIF's APP0 is at offset 2. */
const DPI_HEAD_BYTES = 96 * 1024
const ASPECT_HEAD_BYTES = 87_382
const MAX_PREFIX_BYTES = 4096
const MAX_IMAGE_BYTES = 32 * 1024 * 1024

function readImage<T>(name: string, bytes: Uint8Array): T {
  if (bytes.byteLength > MAX_IMAGE_BYTES) throw new RangeError('Image exceeds 32 MiB')
  return renderCall(name, [bytes])
}

// Limit the comma search too: a missing or late delimiter must not turn the
// entire URL into a prefix. Only the original length travels past the head.
export function imageHeader(dataUrl: string, aspect = false) {
  const comma = dataUrl.slice(0, MAX_PREFIX_BYTES + 1).indexOf(',')
  const prefix = comma < 0 ? dataUrl : dataUrl.slice(0, comma)
  if (prefix.length > MAX_PREFIX_BYTES || utf8Length(prefix) > MAX_PREFIX_BYTES) {
    throw new RangeError('Image URL prefix exceeds 4096 UTF-8 bytes')
  }
  const start = comma + 1
  const head = dataUrl.slice(start, start + DPI_HEAD_BYTES)
  const payload = aspect ? head.slice(0, ASPECT_HEAD_BYTES) : head
  if (utf8Length(head) > DPI_HEAD_BYTES || (aspect && utf8Length(payload) > ASPECT_HEAD_BYTES)) {
    throw new RangeError('Image URL header exceeds the UTF-8 byte limit')
  }
  const key = renderCall<string>('imageCacheKey', [
    dataUrl.slice(0, start + head.length),
    dataUrl.length,
  ])
  return { key, url: dataUrl.slice(0, start + payload.length) }
}

const cache = new Map<string, ImageDpi | undefined>()

/** Max cached entries; oldest inserted key is evicted once the cap is reached. */
export const IMAGE_DPI_CACHE_MAX = 256

/**
 * Compact cache key for a data URL: input length plus FNV-1a hash of the head.
 * The dpi tag lives in the header the renderer reads, so hashing only that region
 * keeps the key exact while bounding the cost for multi-megabyte URLs.
 */
export function cacheKeyFor(dataUrl: string): string {
  return imageHeader(dataUrl).key
}

/** Current number of cached entries (test helper). */
export function imageDpiCacheSize(): number {
  return cache.size
}

/** Current cache keys in insertion order (test helper). */
export function imageDpiCacheKeys(): string[] {
  return [...cache.keys()]
}

/** Empty the cache (test helper). */
export function clearImageDpiCache(): void {
  cache.clear()
}

export function imageDpiFromDataUrl(dataUrl: string | undefined): ImageDpi | undefined {
  if (!dataUrl) return undefined
  const { key, url } = imageHeader(dataUrl)
  if (cache.has(key)) {
    // Refresh recency so eviction drops the least recently used entry.
    const cached = cache.get(key)
    cache.delete(key)
    cache.set(key, cached)
    return cached
  }
  const dpi = renderCall<ImageDpi | undefined>('imageDpiFromDataUrl', [url])
  if (cache.size >= IMAGE_DPI_CACHE_MAX) {
    const oldest = cache.keys().next()
    if (!oldest.done) cache.delete(oldest.value)
  }
  cache.set(key, dpi)
  return dpi
}

/** Declared resolution of a PNG or JPEG; undefined when the header carries none. */
export function imageDpiFromBytes(b: Uint8Array): ImageDpi | undefined {
  return readImage('imageDpiFromBytes', b)
}

export interface ImageSize {
  w: number
  h: number
}

export function imageSizeFromBytes(b: Uint8Array): ImageSize | undefined {
  return readImage('imageSizeFromBytes', b)
}

export function jpegSize(b: Uint8Array): ImageSize | undefined {
  return readImage('jpegSize', b)
}
