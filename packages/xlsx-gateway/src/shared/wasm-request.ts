const MAX_REQUEST_BYTES = 64 * 1024 * 1024

/** Bound the serialized workbook request before handing it to a WASM host. */
export function assertWasmRequestSize(request: string | Uint8Array): void {
  if (request.length > MAX_REQUEST_BYTES) throw new Error('Workbook request too large.')
  // Each UTF-16 unit needs at most three UTF-8 bytes, even for a lone surrogate.
  if (typeof request !== 'string' || request.length * 3 <= MAX_REQUEST_BYTES) return

  const encoder = new TextEncoder()
  const scratch = new Uint8Array(64 * 1024)
  let remaining = MAX_REQUEST_BYTES
  for (let offset = 0; offset < request.length;) {
    // One extra unit lets encodeInto see both halves of a pair at the edge.
    // It consumes only complete code points that fit in the scratch buffer.
    const chunk = request.slice(offset, offset + scratch.length + 1)
    const { read, written } = encoder.encodeInto(chunk, scratch)
    remaining -= written
    if (remaining < 0) throw new Error('Workbook request too large.')
    offset += read
  }
}
