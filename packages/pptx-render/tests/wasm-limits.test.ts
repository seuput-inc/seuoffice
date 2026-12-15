import { afterEach, expect, it, vi } from 'vitest'
import * as engine from '@seuoffice/engine-wasm'
import {
  cacheKeyFor,
  imageDpiFromBytes,
  imageDpiFromDataUrl,
  imageSizeFromBytes,
  jpegSize,
} from '../src/image-dpi'
import { imageAspect } from '../src/text-layout'
import { renderCall } from '../src/wasm'

const mib = 1024 * 1024

function observeCalls() {
  return vi.spyOn(engine, 'engineCall').mockReturnValue({ header: {}, blobs: [] })
}

afterEach(() => vi.restoreAllMocks())

it('refuses a model beyond 96 MiB in UTF-8 before entering the engine', () => {
  const send = observeCalls()
  const text = '한'.repeat(128 * 1024)
  const model = new Map([['runs', Array(257).fill(text)]])
  expect(() => renderCall('layoutText', [model])).toThrow(RangeError)
  expect(send).not.toHaveBeenCalled()
  renderCall('layoutText', [new Uint8Array(1), 'ok'])
  expect(send).toHaveBeenCalledOnce()
})

it('bounds raw image views at 32 MiB before the first engine call', () => {
  const send = observeCalls()
  const input = new Uint8Array(32 * mib + 1)
  for (const read of [imageDpiFromBytes, imageSizeFromBytes, jpegSize]) {
    expect(() => read(input)).toThrow(RangeError)
  }
  expect(send).not.toHaveBeenCalled()
  imageSizeFromBytes(input.subarray(1))
  expect(send).toHaveBeenCalledOnce()
})

it('refuses oversized URL prefixes and non-ASCII payloads before cache lookup', () => {
  const send = observeCalls()
  for (const url of [
    'data:' + '한'.repeat(3000) + ';base64,AAAA',
    'data:' + 'x'.repeat(100_000),
    'data:image/png;base64,' + '한'.repeat(96 * 1024),
  ]) {
    for (const read of [cacheKeyFor, imageAspect, imageDpiFromDataUrl]) {
      expect(() => read(url)).toThrow(RangeError)
    }
  }
  expect(send).not.toHaveBeenCalled()
})

it('only sends the bounded cache, aspect and DPI headers of large data URLs', () => {
  const send = observeCalls()
  const prefix = 'data:image/png;base64,'
  const url = prefix + 'A'.repeat(mib)
  imageAspect(url)
  imageDpiFromDataUrl(url)
  const lengths = send.mock.calls.map(([, blobs]) => blobs?.[0]?.length)
  expect(lengths).toEqual([96 * 1024, 87_382, 96 * 1024, 96 * 1024].map((n) => n + prefix.length))
})
