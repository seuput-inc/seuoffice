import { afterEach, expect, it, vi } from 'vitest'
import { engineInvoke } from '../../engine-wasm/src/index'
import { analyze } from '../src/analyze/engine'
import type { FurnitureHf } from '../src/analyze/furniture'
import { convert } from '../src/convert'
import { encodeRgbaPng } from '../src/extract/png'
import type { IrPage } from '../src/ir'
import { bytesToBase64, pagesToSaveBlocks } from '../src/rebuild'
import { rebuildPptx } from '../src/rebuild-pptx/rebuild'
import { rebuildXlsx } from '../src/rebuild-xlsx/rebuild'

vi.mock('../../engine-wasm/src/index', async (original) => ({
  ...(await original<typeof import('../../engine-wasm/src/index')>()),
  engineInvoke: vi.fn(() => {
    throw new Error('reached WASM')
  }),
}))

const limit = 64 << 20
// Shorter than the UTF-16 limit, longer than the UTF-8 limit.
const large = '한'.repeat(Math.ceil(limit / 3))
const page: IrPage = {
  index: 0,
  widthPt: 612,
  heightPt: 792,
  rotation: 0,
  blocks: [],
  scanned: false,
  degraded: false,
  degradedReason: large,
  hasStructTree: false,
}

afterEach(() => vi.clearAllMocks())

it('checks raw images and the lower base64 limit before calling WASM', () => {
  const bytes = new Uint8Array(2 * limit + 1)
  expect(() => encodeRgbaPng(bytes, 1, 1)).toThrow(/limit/)
  expect(() => bytesToBase64(bytes.subarray(0, limit + 1))).toThrow(/limit/)
  expect(engineInvoke).not.toHaveBeenCalled()
  expect(() => bytesToBase64(bytes.subarray(0, limit))).toThrow('reached WASM')
  expect(() => encodeRgbaPng(bytes.subarray(0, 2 * limit), 1, 1)).toThrow('reached WASM')
})

it('accepts exactly 64 MiB of JSON including quotes and supplementary characters', () => {
  const text = '🚀'.repeat((limit - 4) / 4) + 'ab'
  expect(() => convert('extract.family', text)).toThrow('reached WASM')
  expect(engineInvoke).toHaveBeenCalledOnce()
})

it('limits UTF-8 bytes in conversion and analysis arguments before calling WASM', () => {
  expect(() => convert('extract.family', large)).toThrow(/limit/)
  expect(() => analyze('slideProducer', large)).toThrow(/limit/)
  expect(engineInvoke).not.toHaveBeenCalled()
})

it('limits the DOCX model and serialized page furniture before calling WASM', () => {
  expect(() => pagesToSaveBlocks([page])).toThrow(/limit/)
  const furniture: FurnitureHf = {
    band: 'top',
    text: large,
    pageNo: false,
    fontSizePt: 10,
    fontFamily: 'Arial',
    bold: false,
    italic: false,
    color: '000000',
    x0: 0,
    x1: 1,
    edgeDistPt: 1,
    coversFirstPage: true,
  }
  expect(() => pagesToSaveBlocks([], [furniture])).toThrow(/limit/)
  const half = large.slice(0, Math.floor(large.length / 2))
  expect(() =>
    pagesToSaveBlocks([{ ...page, degradedReason: half }], [{ ...furniture, text: half }]),
  ).toThrow(/limit/)
  expect(engineInvoke).not.toHaveBeenCalled()
})

it('rejects oversized XLSX models and page counts before calling WASM', async () => {
  const pages = Array<IrPage>(4097).fill({ ...page, degradedReason: '' })
  await expect(rebuildXlsx(pages)).rejects.toThrow(/limit/)
  await expect(rebuildXlsx([page])).rejects.toThrow(/limit/)
  expect(engineInvoke).not.toHaveBeenCalled()
  await expect(rebuildXlsx(pages.slice(0, 4096))).rejects.toThrow('reached WASM')
})

it('limits the serialized PPTX model before calling WASM', async () => {
  await expect(rebuildPptx([page])).rejects.toThrow(/limit/)
  expect(engineInvoke).not.toHaveBeenCalled()
})
