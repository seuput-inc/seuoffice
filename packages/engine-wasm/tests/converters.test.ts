import { expect, it } from 'vitest'
import { conversion } from '../src/converters'

// No engine is initialized here. Rejection must precede frame allocation.
const tooLarge = { byteLength: 256 * 1024 * 1024 + 1 } as Uint8Array
for (const kind of ['html', 'docx', 'hwp', 'ppt', 'odt', 'odp'] as const) {
  it(`blocks an oversized ${kind} request before entering WASM`, () => {
    expect(() => conversion(kind, tooLarge)).toThrowError(
      expect.objectContaining({ code: 'limits_exceeded' }),
    )
  })
}
it('counts both streams when parsing a presentation', () => {
  const half = { byteLength: 128 * 1024 * 1024 + 1 } as Uint8Array
  expect(() => conversion('pptParse', half, half)).toThrowError(
    expect.objectContaining({ code: 'limits_exceeded' }),
  )
})
