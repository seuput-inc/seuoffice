import { afterEach, expect, it, vi } from 'vitest'
import * as engine from '../src/index'

afterEach(() => vi.restoreAllMocks())

it('limits the actual UTF-8 frame including JSON escapes, callback slots and blob lengths', () => {
  vi.spyOn(Date, 'now').mockReturnValue(0)
  const send = vi.spyOn(engine, 'engineCall').mockReturnValue({ header: {}, blobs: [] })
  const text = '😀'.repeat(33000)
  const bytes = new Uint8Array(7)
  const label = '한\n"'
  const args = [label, text, bytes, () => null]
  const header = JSON.stringify({
    version: 1,
    cmd: 'invoke',
    fn: 'sample',
    args: [label, { $text: 0 }, { $blob: 1 }, { $cb: 'measure' }],
    nowMs: 0,
    callbacks: { measure: 1 },
  })
  const size = 8 + Buffer.byteLength(header) + 4 + Buffer.byteLength(text) + 4 + bytes.length
  const invoke = (maxRequestBytes: number) =>
    engine.engineInvoke('sample', args, { names: ['', '', '', 'measure'], maxRequestBytes })
  expect(() => invoke(size - 1)).toThrow(RangeError)
  expect(send).not.toHaveBeenCalled()
  invoke(size)
  expect(send).toHaveBeenCalledOnce()
})
