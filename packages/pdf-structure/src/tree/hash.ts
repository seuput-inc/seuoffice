import { structureHash } from '../structure'
const encoder = new TextEncoder()

export function sha256Hex(data: Uint8Array | string): string {
  return structureHash(typeof data === 'string' ? encoder.encode(data) : data)
}

/** PDFium frees image buffers when its callback returns. Snapshot them before hashing. */
export class Sha256 {
  private chunks: Uint8Array[] = []
  private size = 0
  update(data: Uint8Array | string): this {
    if (this.size + data.length > 512 << 20 || this.chunks.length >= 1_000_000)
      throw new RangeError('PDF hash input too large')
    const bytes = typeof data === 'string' ? encoder.encode(data) : Uint8Array.from(data)
    this.size += bytes.length
    if (this.size > 512 << 20) throw new RangeError('PDF hash input too large')
    this.chunks.push(bytes)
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
