import { call } from '../engine'

export function parseLength(value: string): number | undefined {
  return call<number | undefined>('parseLength', [value])
}

// The host applies each conversion in place to preserve object identity and
// keep binary fields, non-finite numbers, and explicit undefineds untouched.
export function normalizeLengthUnits(value: unknown, key?: string, parent?: string): unknown {
  if (typeof value === 'string') {
    // Do not copy unrelated payloads such as base64 video into WASM.
    if (!key || !call<boolean>('isLengthKey', [key, parent])) return value
    return parseLength(value) ?? value
  }
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i++) value[i] = normalizeLengthUnits(value[i], key, parent)
    return value
  }
  // picture/media bytes ride along as Uint8Array; Object.keys on those is one key per byte
  if (value && typeof value === 'object' && !ArrayBuffer.isView(value)) {
    const record = value as Record<string, unknown>
    for (const k of Object.keys(record)) record[k] = normalizeLengthUnits(record[k], k, key)
    return value
  }
  return value
}
