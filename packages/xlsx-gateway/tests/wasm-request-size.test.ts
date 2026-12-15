import { afterEach, expect, it } from 'vitest'
import { callPivotEngine, setPivotEngineHost } from '../src/domain/pivot-wasm'
import { callGateway, setGatewayHost } from '../src/gateway/gateway-wasm'
import { parseHtmlTables } from '../src/gateway/html-import'

const limit = 64 * 1024 * 1024

function textOfSize(bytes: number): string {
  // Put a supplementary character across a 64 KiB boundary in the gateway JSON.
  const prefix = 'a'.repeat(65533) + '😀'
  const rest = bytes - Buffer.byteLength(prefix)
  return prefix + '한'.repeat(Math.floor(rest / 3)) + 'b'.repeat(rest % 3)
}

afterEach(() => {
  setGatewayHost(null)
  setPivotEngineHost(null)
})

it('rejects oversized Korean XML before the gateway host, accepting exactly 64 MiB', () => {
  const sizes: number[] = []
  setGatewayHost((_name, payload) => {
    sizes.push(Buffer.byteLength(payload))
    return 'true'
  })
  const text = textOfSize(limit - Buffer.byteLength(JSON.stringify([''])))
  expect(() => callGateway('decodeXml', [text + 'x'])).toThrow('Workbook request too large.')
  expect(sizes).toEqual([])
  expect(callGateway('decodeXml', [text])).toBe(true)
  expect(sizes).toEqual([limit])
})

it('checks the UTF-8 envelope for HTML imports before either host runs', () => {
  const sizes: number[] = []
  setGatewayHost((_name, payload) => {
    sizes.push(Buffer.byteLength(payload))
    return '[]'
  })
  setPivotEngineHost((_name, payload) => {
    sizes.push(Buffer.byteLength(payload))
    return '{"ok":[]}'
  })
  const text = textOfSize(limit - Buffer.byteLength(JSON.stringify([[''], []])))
  expect(() => parseHtmlTables(text + 'x')).toThrow('Workbook request too large.')
  expect(sizes).toEqual([])
  expect(parseHtmlTables(text)).toEqual([])
  expect(sizes).toEqual([limit])
})

it('checks every pivot request, including a retry with local calendar data', () => {
  const sizes: number[] = []
  setPivotEngineHost((_name, payload) => {
    sizes.push(Buffer.byteLength(payload))
    return '{"need":[0]}'
  })
  const text = textOfSize(limit - Buffer.byteLength(JSON.stringify([[''], []])))
  expect(() => callPivotEngine('parseDateParts', [text + 'x'])).toThrow(
    'Workbook request too large.',
  )
  expect(sizes).toEqual([])
  expect(() => callPivotEngine('parseDateParts', [text])).toThrow('Workbook request too large.')
  expect(sizes).toEqual([limit])
})
