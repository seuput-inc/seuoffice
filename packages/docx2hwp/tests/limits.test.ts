import { expect, it, vi } from 'vitest'
import { docxToHwp, type HwpEngine } from '../src/index'

const parseDocx = vi.hoisted(() => vi.fn())
vi.mock('@seuoffice/docx-engine', () => ({ parseDocx }))

it('rejects oversized bytes before entering the Word parser or Hangul writer', async () => {
  const input = new Uint8Array()
  Object.defineProperty(input, 'byteLength', { value: 256 * 1024 * 1024 + 1 })
  await expect(docxToHwp(input, 'hwpx', {} as HwpEngine)).rejects.toMatchObject({
    code: 'limits_exceeded',
  })
  expect(parseDocx).not.toHaveBeenCalled()
})
