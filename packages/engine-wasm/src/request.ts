const PROTOCOL_VERSION = 1
const encoder = new TextEncoder()

/** The UTF-8 length of `text`: what `TextEncoder.encodeInto` writes for it. */
export function utf8Length(text: string): number {
  let length = text.length
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i)
    if (unit < 0x80) continue
    // two bytes below U+0800; three for the rest of the plane and for a lone
    // surrogate (written as U+FFFD); a pair is four bytes for its two units
    length += unit < 0x800 ? 1 : 2
    if (unit >= 0xd800 && unit < 0xdc00) {
      const next = text.charCodeAt(i + 1)
      if (next >= 0xdc00 && next < 0xe000) i++
    }
  }
  return length
}

// A bounded invoke prepares the frame before engineCall. Use that same header
// and those same blob lengths for allocation and writing, without serializing twice.
export class RequestFrame {
  readonly header: Uint8Array
  readonly lengths: number[]
  readonly size: number

  constructor(command: object, blobs: readonly (string | Uint8Array)[], maxBytes = Infinity) {
    let size = 8 + 4 * blobs.length
    const check = (bytes: number) => {
      if (bytes > maxBytes - size) throw new RangeError(`Engine request exceeds ${maxBytes} bytes`)
    }
    this.lengths = blobs.map((blob) => {
      check(blob.length)
      const length = typeof blob === 'string' ? utf8Length(blob) : blob.length
      check(length)
      size += length
      return length
    })
    const json = JSON.stringify({ version: PROTOCOL_VERSION, ...command })
    check(json.length)
    if (maxBytes !== Infinity && json.length * 3 > maxBytes - size) check(utf8Length(json))
    this.header = encoder.encode(json)
    this.size = size + this.header.length
  }
}
