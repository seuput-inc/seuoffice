import { afterAll, beforeAll, expect, it, vi } from 'vitest'
import { setPivotEngineHost } from '@seuoffice/xlsx-gateway/domain/pivot-wasm'
import { callGateway, setGatewayHost } from '@seuoffice/xlsx-gateway/gateway/gateway-wasm'
import { installPivotEngineHost } from '../src/renderer/pivot-engine-host'

const limit = 64 * 1024 * 1024
const allocate = vi.fn((_length: number) => 0)

beforeAll(() => {
  const memory = new WebAssembly.Memory({ initial: limit / 65536 })
  vi.spyOn(WebAssembly.Instance.prototype, 'exports', 'get').mockReturnValue({
    memory,
    seu_alloc: allocate,
    seu_call() {
      const reply = new TextEncoder().encode(JSON.stringify({ Ok: 'true' }))
      new Uint8Array(memory.buffer).set(reply)
      return BigInt(reply.length)
    },
  })
  installPivotEngineHost()
})

afterAll(() => {
  setGatewayHost(null)
  setPivotEngineHost(null)
  vi.restoreAllMocks()
})

// The inner gateway JSON fits in both cases. The renderer escapes its quotes
// again when wrapping it in the sheet-ops request.
function argument(size: number): string {
  const quotes = '"'.repeat(64)
  const json = JSON.stringify([quotes])
  const overhead = Buffer.byteLength(JSON.stringify(['gateway', { fn: 'decodeXml', json }]))
  const padding = size - overhead
  return quotes + '한'.repeat(Math.floor(padding / 3)) + 'a'.repeat(padding % 3)
}

it('rejects a re-escaped request one byte over 64 MiB before allocating in WASM', () => {
  allocate.mockClear()
  const input = argument(limit + 1)
  expect(Buffer.byteLength(JSON.stringify([input]))).toBeLessThan(limit)
  expect(() => callGateway('decodeXml', [input])).toThrow('Workbook request too large.')
  expect(allocate).not.toHaveBeenCalled()
})

it('passes exactly 64 MiB of UTF-8 to the renderer allocator', () => {
  allocate.mockClear()
  expect(callGateway('decodeXml', [argument(limit)])).toBe(true)
  expect(allocate).toHaveBeenCalledExactlyOnceWith(limit)
})
