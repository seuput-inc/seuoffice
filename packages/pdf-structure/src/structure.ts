import { engineInvoke } from '../../engine-wasm/src/index'

const decoder = new TextDecoder()

// Keep document data opaque to the engine protocol, even if a user key
// happens to match a blob or callback descriptor.
export function structure<T>(op: string, args: unknown): T {
  const input =
    op === 'store.decode' && typeof args === 'string' ? args : (JSON.stringify(args) ?? 'null')
  if (input.length > 64 << 20) throw new RangeError('PDF structure input too large')
  const bytes = engineInvoke('pdfStructure.' + op, [input]) as Uint8Array
  return JSON.parse(decoder.decode(bytes)) as T
}

export function structureHash(bytes: Uint8Array): string {
  if (bytes.byteLength > 512 << 20) throw new RangeError('PDF hash input too large')
  return engineInvoke('pdfStructure.hash', [bytes]) as string
}

export function structureSamples<T>(raw: Uint8Array, metadata: unknown): T {
  const regions = JSON.stringify(metadata)
  if (raw.byteLength > 64 << 20 || regions.length > 64 << 20)
    throw new RangeError('PDF sample input too large')
  const bytes = engineInvoke('pdfStructure.samples', [raw, regions]) as Uint8Array
  return JSON.parse(decoder.decode(bytes)) as T
}
