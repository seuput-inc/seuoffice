import { engineInvoke } from '../../engine-wasm/src/index'

const MODEL_LIMIT = 64 << 20
export const MEDIA_LIMIT = 128 << 20

// Check the whole call before the engine allocates its request. UTF-8 uses
// at most three bytes per UTF-16 code unit. Only measure large models exactly,
// using bounded scratch space even when the input is too large.
export function invokePdf(name: string, args: readonly unknown[]): unknown {
  let media = name === 'pdfConvert.docx.base64' ? 64 << 20 : MEDIA_LIMIT
  let units = 0
  for (const arg of args) {
    if (arg instanceof Uint8Array) {
      media -= arg.byteLength
      if (media < 0) throw new Error('PDF media exceeds limit')
    } else if (typeof arg === 'string') {
      units += arg.length
      if (units > MODEL_LIMIT) throw new Error('PDF model exceeds limit')
    }
  }
  if (units * 3 > MODEL_LIMIT) {
    const encoder = new TextEncoder()
    const buffer = new Uint8Array(64 << 10)
    let remaining = MODEL_LIMIT
    for (const arg of args) {
      if (typeof arg !== 'string') continue
      for (let offset = 0; offset < arg.length;) {
        const { read, written } = encoder.encodeInto(
          arg.slice(offset, offset + buffer.length),
          buffer,
        )
        remaining -= written
        if (remaining < 0) throw new Error('PDF model exceeds limit')
        offset += read
      }
    }
  }
  return engineInvoke(name, args)
}

// Send large models as UTF-8 and keep media out of the JSON tree.
export function convert<T>(name: string, ...args: unknown[]): T {
  return invokePdf(
    'pdfConvert.' + name,
    args.map((arg) => (arg instanceof Uint8Array ? arg : JSON.stringify(arg))),
  ) as T
}
