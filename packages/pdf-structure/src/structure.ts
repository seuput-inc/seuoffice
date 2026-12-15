import { engineInvoke } from '../../engine-wasm/src/index'

const decoder = new TextDecoder()
const encoder = new TextEncoder()
const MAX_JSON_BYTES = 64 << 20
export const MAX_HASH_BYTES = 512 << 20

const CHUNK_UNITS = 8192
const scratch = new Uint8Array(3 * CHUNK_UNITS)

// Each UTF-16 unit expands to at most three bytes. Only measure ambiguous
// inputs, keeping surrogate pairs together at scratch buffer boundaries.
export function fitsUtf8(text: string, limit: number): boolean {
  if (text.length > limit) return false
  if (text.length * 3 <= limit) return true
  let remaining = limit
  for (let start = 0; start < text.length;) {
    let end = Math.min(start + CHUNK_UNITS, text.length)
    const last = text.charCodeAt(end - 1)
    if (end < text.length && last >= 0xd800 && last <= 0xdbff) end--
    remaining -= encoder.encodeInto(text.slice(start, end), scratch).written
    if (remaining < 0) return false
    start = end
  }
  return true
}

// Keep document data opaque to the engine protocol, even if a user key
// happens to match a blob or callback descriptor.
export function structure<T>(op: string, args: unknown): T {
  const input =
    op === 'store.decode' && typeof args === 'string' ? args : (JSON.stringify(args) ?? 'null')
  if (!fitsUtf8(input, MAX_JSON_BYTES)) throw new RangeError('PDF structure input too large')
  const bytes = engineInvoke('pdfStructure.' + op, [input]) as Uint8Array
  return JSON.parse(decoder.decode(bytes)) as T
}

export function structureHash(bytes: Uint8Array): string {
  if (bytes.byteLength > MAX_HASH_BYTES) throw new RangeError('PDF hash input too large')
  return engineInvoke('pdfStructure.hash', [bytes]) as string
}

export function structureSamples<T>(raw: Uint8Array, metadata: unknown): T {
  if (raw.byteLength > MAX_JSON_BYTES) throw new RangeError('PDF sample input too large')
  const regions = JSON.stringify(metadata) ?? 'null'
  if (!fitsUtf8(regions, MAX_JSON_BYTES)) throw new RangeError('PDF sample input too large')
  const bytes = engineInvoke('pdfStructure.samples', [raw, regions]) as Uint8Array
  return JSON.parse(decoder.decode(bytes)) as T
}
