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
const HEAD_B64_CHARS = 96 * 1024

const cache = new Map<string, ImageDpi | undefined>()

/** Max cached entries; oldest inserted key is evicted once the cap is reached. */
export const IMAGE_DPI_CACHE_MAX = 256

/**
 * Compact cache key for a data URL: input length plus FNV-1a hash of the head.
 * The dpi tag lives in the header the renderer reads, so hashing only that region
 * keeps the key exact while bounding the cost for multi-megabyte URLs.
 */
export function cacheKeyFor(dataUrl: string): string {
  const comma = dataUrl.indexOf(',')
  const end = Math.min(dataUrl.length, (comma < 0 ? 0 : comma + 1) + HEAD_B64_CHARS)
  return renderCall('imageCacheKey', [dataUrl.slice(0, end), dataUrl.length])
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
  const key = cacheKeyFor(dataUrl)
  if (cache.has(key)) {
    // Refresh recency so eviction drops the least recently used entry.
    const cached = cache.get(key)
    cache.delete(key)
    cache.set(key, cached)
    return cached
  }
  const end = dataUrl.indexOf(',') + 1 + HEAD_B64_CHARS
  const dpi = renderCall<ImageDpi | undefined>('imageDpiFromDataUrl', [dataUrl.slice(0, end)])
  if (cache.size >= IMAGE_DPI_CACHE_MAX) {
    const oldest = cache.keys().next()
    if (!oldest.done) cache.delete(oldest.value)
  }
  cache.set(key, dpi)
  return dpi
}

/** Declared resolution of a PNG or JPEG; undefined when the header carries none. */
export function imageDpiFromBytes(b: Uint8Array): ImageDpi | undefined {
  return renderCall('imageDpiFromBytes', [b])
}

export interface ImageSize {
  w: number
  h: number
}

export function imageSizeFromBytes(b: Uint8Array): ImageSize | undefined {
  return renderCall('imageSizeFromBytes', [b])
}

export function jpegSize(b: Uint8Array): ImageSize | undefined {
  return renderCall('jpegSize', [b])
}
