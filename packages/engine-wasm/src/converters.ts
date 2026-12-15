import { engineCall, EngineError } from './index'

type Converter =
  'docx' | 'html' | 'hwp' | 'ppt' | 'pptChain' | 'pptParse' | 'odp' | 'odt' | 'odfLength'

// The HWP protocol prefixes its input with a one-byte operation.
const limits: Partial<Record<Converter, number>> = {
  html: 8 << 20,
  docx: 64 << 20,
  hwp: (128 << 20) + 1,
}

/** Check before engineCall builds the frame or allocates any WASM memory. */
export function conversion<Header extends object>(
  kind: Converter,
  input: Uint8Array,
  extra?: Uint8Array | null,
) {
  if (input.byteLength + (extra?.byteLength ?? 0) > (limits[kind] ?? 256 * 1024 * 1024))
    throw new EngineError('limits_exceeded', 'limits_exceeded')
  return engineCall<Header>(
    { cmd: 'convertOffice', kind, nowMs: Date.now() },
    extra ? [input, extra] : [input],
  )
}

export function convertOffice(kind: Converter, input: Uint8Array): Uint8Array {
  return conversion(kind, input).blobs[0]!
}
