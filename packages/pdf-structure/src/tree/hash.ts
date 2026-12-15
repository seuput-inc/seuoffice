import { fitsUtf8, MAX_HASH_BYTES, structureHash } from '../structure'
const encoder = new TextEncoder()

function encodeChunk(text: string, remaining: number): Uint8Array {
  if (!fitsUtf8(text, remaining)) throw new RangeError('PDF hash input too large')
  return encoder.encode(text)
}

export function sha256Hex(data: Uint8Array | string): string {
  return structureHash(typeof data === 'string' ? encodeChunk(data, MAX_HASH_BYTES) : data)
}

/** PDFium frees image buffers when its callback returns. Snapshot them before hashing. */
export class Sha256 {
  private chunks: Uint8Array[] = []
  private size = 0
  update(data: Uint8Array | string): this {
    const remaining = MAX_HASH_BYTES - this.size
    if (data.length > remaining || this.chunks.length >= 1_000_000)
      throw new RangeError('PDF hash input too large')
    const bytes = typeof data === 'string' ? encodeChunk(data, remaining) : Uint8Array.from(data)
    this.chunks.push(bytes)
    this.size += bytes.length
    return this
  }
  hex(): string {
    const bytes = new Uint8Array(this.size)
    let pos = 0
    for (const chunk of this.chunks) {
      bytes.set(chunk, pos)
      pos += chunk.length
    }
    return structureHash(bytes)
  }
}
