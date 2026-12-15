import { createHash } from 'node:crypto'
import { afterEach, expect, it, vi } from 'vitest'
import * as engine from '../../engine-wasm/src/index'
import { fitsUtf8, structure, structureSamples } from '../src/structure'
import { sha256Hex, Sha256 } from '../src/tree/hash'

// Exercise both hash callers with a small byte budget, without allocating 512 MiB.
vi.mock('../src/structure', async (original) => ({
  ...(await original<typeof import('../src/structure')>()),
  MAX_HASH_BYTES: 8,
}))

afterEach(() => {
  vi.restoreAllMocks()
})

function watchCalls() {
  return vi.spyOn(engine, 'engineInvoke').mockReturnValue(new TextEncoder().encode('null'))
}

it('accepts exactly 64 MiB of UTF-8 and refuses the next byte before invoking WASM', () => {
  const calls = watchCalls()
  const limit = 64 << 20
  const text = '가'.repeat(Math.floor((limit - 2) / 3)) + 'aa'
  const json = JSON.stringify(text)
  expect(Buffer.byteLength(json)).toBe(limit)
  expect(structure('store.decode', json)).toBeNull()
  expect(() => structure('store.decode', json + ' ')).toThrow(RangeError)
  expect(calls).toHaveBeenCalledTimes(1)
})

it('counts paired and unpaired surrogates across UTF-8 scratch chunks', () => {
  for (const tail of ['📖', '\ud83d', '\ud83dA', '\udcd6']) {
    const input = 'a'.repeat(8191) + tail
    const bytes = Buffer.byteLength(input)
    expect(fitsUtf8(input, bytes)).toBe(true)
    expect(fitsUtf8(input, bytes - 1)).toBe(false)
  }
})

it('checks the serialized sample metadata in bytes, including JSON quotes', () => {
  const calls = watchCalls()
  const raw = new Uint8Array(4)
  const text = '가'.repeat(Math.floor((64 << 20) / 3))
  expect(() => structureSamples(raw, text)).toThrow(RangeError)
  expect(calls).not.toHaveBeenCalled()
})

it('passes undefined metadata as JSON null to the engine', () => {
  const calls = watchCalls()
  const raw = new Uint8Array(4)
  expect(structureSamples(raw, undefined)).toBeNull()
  expect(calls).toHaveBeenCalledWith('pdfStructure.samples', [raw, 'null'])
})

it('rejects a multibyte one-shot hash before allocating its encoded bytes', () => {
  const encode = vi.spyOn(TextEncoder.prototype, 'encode')
  expect(() => sha256Hex('가나다')).toThrow(RangeError)
  expect(encode).not.toHaveBeenCalledWith('가나다')
  expect(sha256Hex('가나ab')).toBe(createHash('sha256').update('가나ab').digest('hex'))
})

it('leaves the incremental hash unchanged after a rejected multibyte chunk', () => {
  const hash = new Sha256().update('가')
  const encode = vi.spyOn(TextEncoder.prototype, 'encode')
  expect(() => hash.update('나다')).toThrow(RangeError)
  expect(encode).not.toHaveBeenCalledWith('나다')
  expect(hash.update('📖x').hex()).toBe(createHash('sha256').update('가📖x').digest('hex'))
  expect(() => hash.update(new Uint8Array([1]))).toThrow(RangeError)
  expect(hash.hex()).toBe(sha256Hex('가📖x'))
})

it('rejects unsafe sample renders in WASM and accepts the next valid render', () => {
  const raw = new Uint8Array(4)
  const render = { width: 1, height: 1, heightPt: 1, scale: 1, samples: [] }
  const nested = Array.from({ length: 97 }).reduce<unknown>((value) => [value], 0)
  expect(() => structureSamples(raw, { ...render, extra: nested })).toThrow(/complexity limit/)
  expect(() => structureSamples(raw, { ...render, scale: 1e-310 })).toThrow(/dimensions/)
  expect(structureSamples(raw, render)).toEqual([])
})
