import { afterEach, expect, it, vi } from 'vitest'
import * as engine from '@seuoffice/engine-wasm'
import { call } from '../src/engine'
import { assertXmlSafeStrings, GuidedError } from '../src/ops/registry'

afterEach(() => vi.restoreAllMocks())

it('counts text and binary blobs together before entering the engine at 64 MiB', () => {
  const send = vi.spyOn(engine, 'engineCall').mockReturnValue({ header: {}, blobs: [] })
  const text = '한'.repeat(128 * 1024)
  const bytes = new Uint8Array(128 * 1024)
  const args = Array(128).fill({ text, bytes })
  expect(() => call('validatePayload', [args])).toThrow(RangeError)
  expect(send).not.toHaveBeenCalled()
  call('validatePayload', [args.slice(1)])
  expect(send).toHaveBeenCalledOnce()
})

it('limits the total UTF-8 bytes of XML fields, including keys and the operation name', () => {
  const chunk = '😀'.repeat(64 * 1024)
  const runs = Array(255).fill(chunk)
  expect(() => assertXmlSafeStrings({ op: 'edit', runs })).not.toThrow()
  expect(() => assertXmlSafeStrings({ op: 'edit', runs, nested: { value: chunk } })).toThrow(
    GuidedError,
  )
  expect(() => assertXmlSafeStrings({ op: chunk, runs })).toThrow(GuidedError)
  expect(() => assertXmlSafeStrings({ op: 'edit', runs, [chunk]: 1 })).toThrow(GuidedError)
})

it('accounts for clipboard base64 expansion only on binary slide parts and still checks XML', () => {
  const chunk = 'A'.repeat(512 * 1024)
  const parts = (count: number) =>
    Object.fromEntries(Array.from({ length: count }, (_, i) => [i, chunk]))
  const paste = (bundle: object) => assertXmlSafeStrings({ op: 'pasteSlide', bundle })
  expect(() => paste({ parts: parts(134) })).not.toThrow()
  expect(() => paste({ parts: parts(100), chain: { parts: parts(72) } })).toThrow(GuidedError)
  expect(() => paste({ parts: parts(100), slideXml: Array(60).fill(chunk) })).toThrow(GuidedError)
  expect(() => paste({ parts: { bad: 'AA\u000bA' } })).toThrow(/XML 1.0/)
  expect(() => paste({ slideXml: Array(129).fill(chunk) })).toThrow(GuidedError)
})
