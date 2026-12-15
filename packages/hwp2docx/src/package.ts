import { convertOffice } from '@seuoffice/engine-wasm/converters'

export const MAX_HWPX_PART_BYTES = 64 * 1024 * 1024
export type HwpConvertErrorCode =
  'unreadable' | 'not-hwpx' | 'hwp-binary' | 'no-body' | 'limits_exceeded'

export class HwpConvertError extends Error {
  constructor(readonly code: HwpConvertErrorCode) {
    super(`hwpx import failed: ${code}`)
    this.name = 'HwpConvertError'
  }
}

export function isHwpBinary(bytes: Uint8Array): boolean {
  return [0xd0, 0xcf, 0x11, 0xe0].every((v, i) => bytes[i] === v)
}

export function checkSize(bytes: Uint8Array): void {
  if (bytes.byteLength > 128 * 1024 * 1024) throw new HwpConvertError('limits_exceeded')
}

const tags = {
  import: 0,
  bitmap: 1,
  font: 2,
  numbering: 3,
  tiptap: 4,
  tiptapFromHwp: 5,
  validateBinary: 6,
} as const

export function invoke(operation: keyof typeof tags, bytes: Uint8Array): Uint8Array {
  checkSize(bytes)
  const frame = new Uint8Array(bytes.byteLength + 1)
  frame[0] = tags[operation]
  frame.set(bytes, 1)
  try {
    return convertOffice('hwp', frame)
  } catch (error) {
    const code = (error as { code?: string }).code
    if (
      code === 'unreadable' ||
      code === 'not-hwpx' ||
      code === 'no-body' ||
      code === 'limits_exceeded'
    )
      throw new HwpConvertError(code)
    throw error
  }
}

export function request<T>(operation: keyof typeof tags, value: string): T {
  if (value.length > 128 * 1024 * 1024) throw new HwpConvertError('limits_exceeded')
  return JSON.parse(
    new TextDecoder().decode(invoke(operation, new TextEncoder().encode(value))),
  ) as T
}
