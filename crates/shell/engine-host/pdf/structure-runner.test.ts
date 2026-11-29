import { PDFDocument } from 'pdf-lib'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  resetStructureWorker,
  runStructureTree,
  warmStructureWorker,
  type NativeOcrRequest,
} from './structure-runner'
import type { OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'
import { extractDocumentTree } from '../../../../packages/pdf-structure/src/tree/extract'
import { buildScannedPdf } from '../../../../packages/pdf2docx/tests/helpers/fixtures'
import { loadPdfium } from '../../../../packages/pdf2docx/tests/helpers/wasm'
import { pdfStructureService } from '../pdf'

class FakeWorker {
  static latest: FakeWorker
  static created = 0
  onerror: ((event: { message: string }) => void) | null = null
  onmessageerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  terminate = vi.fn()
  postMessage = vi.fn()
  constructor(readonly url: URL) {
    FakeWorker.created++
    FakeWorker.latest = this
  }
}

// A page that is not cross-origin isolated has no shared memory (WKWebView, decision 0041).
beforeEach(() => {
  FakeWorker.created = 0
  vi.stubGlobal('SharedArrayBuffer', undefined)
  vi.stubGlobal('Atomics', undefined)
  vi.stubGlobal('document', { baseURI: 'https://engine-host/' })
  vi.stubGlobal('Worker', FakeWorker)
})
afterEach(() => {
  resetStructureWorker()
  vi.unstubAllGlobals()
})

// the native call and its reply are promise steps: a few microtask turns settle them
const settle = async () => {
  for (let turn = 0; turn < 5; turn++) await Promise.resolve()
}
const ocrRequest = (requestId: number) => ({
  type: 'ocr',
  requestId,
  png: new ArrayBuffer(1),
  page: { widthPt: 100, heightPt: 100 },
})
const repliesOf = (worker: FakeWorker) =>
  worker.postMessage.mock.calls.map(([message]) => message).filter((m) => m.type === 'ocr-reply')

it('answers the worker’s OCR request by message with the native result', async () => {
  const controller = new AbortController()
  const job = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([1]),
    ocr: async () => ({ lines: [], paperShare: 0.75 }),
    onProgress: () => {},
    signal: controller.signal,
  })
  expect(FakeWorker.latest.url.href).toBe('https://engine-host/pdf/structure-worker.js')
  FakeWorker.latest.onmessage?.({ data: ocrRequest(1) })
  await settle()
  expect(repliesOf(FakeWorker.latest)).toEqual([
    { type: 'ocr-reply', requestId: 1, ok: true, result: { lines: [], paperShare: 0.75 } },
  ])
  FakeWorker.latest.onmessage?.({ data: { type: 'result', result: { tree: 1 } } })
  await expect(job).resolves.toEqual({ tree: 1 })
})

it('tells the worker when native OCR rejects', async () => {
  const controller = new AbortController()
  const job = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([1]),
    ocr: async () => {
      throw new Error('OCR failed')
    },
    onProgress: () => {},
    signal: controller.signal,
  })
  FakeWorker.latest.onmessage?.({ data: ocrRequest(1) })
  await settle()
  expect(repliesOf(FakeWorker.latest)).toEqual([
    { type: 'ocr-reply', requestId: 1, ok: false, result: undefined },
  ])
  controller.abort()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
})

it('revokes a pending OCR request and does not post a late native result', async () => {
  const pending = Promise.withResolvers<OcrRecognition | null>()
  const controller = new AbortController()
  let nativeRequest: NativeOcrRequest | undefined
  const job = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([1]),
    ocr: (request) => {
      nativeRequest = request
      return pending.promise
    },
    onProgress: () => {},
    signal: controller.signal,
  })
  FakeWorker.latest.onmessage?.({ data: ocrRequest(1) })
  await settle()
  controller.abort()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
  expect(nativeRequest?.signal.aborted).toBe(true)
  pending.resolve({ lines: [] })
  await settle()
  expect(repliesOf(FakeWorker.latest)).toEqual([])
  expect(FakeWorker.latest.terminate).toHaveBeenCalledOnce()
})

it('refuses an OCR request that does not count up', async () => {
  const job = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([1]),
    ocr: async () => null,
    onProgress: () => {},
    signal: new AbortController().signal,
  })
  FakeWorker.latest.onmessage?.({ data: ocrRequest(2) })
  FakeWorker.latest.onmessage?.({ data: ocrRequest(2) })
  await expect(job).rejects.toThrow('structure worker returned an invalid OCR request')
})

it('cancels native OCR and terminates the worker on timeout', async () => {
  vi.useFakeTimers()
  try {
    let nativeRequest: NativeOcrRequest | undefined
    const job = runStructureTree({
      operation: 'tree',
      bytes: new Uint8Array([1]),
      ocr: (request) => {
        nativeRequest = request
        return new Promise(() => {})
      },
      onProgress: () => {},
      signal: new AbortController().signal,
    })
    FakeWorker.latest.onmessage?.({ data: ocrRequest(1) })
    await Promise.resolve()
    const rejected = expect(job).rejects.toThrow('native OCR request timed out')
    await vi.advanceTimersByTimeAsync(30_000)
    await rejected
    expect(nativeRequest?.signal.aborted).toBe(true)
    expect(FakeWorker.latest.terminate).toHaveBeenCalledOnce()
  } finally {
    vi.useRealTimers()
  }
})

it('serializes result bytes and waits for native progress before replying', async () => {
  const progress = Promise.withResolvers<unknown>()
  const callback = vi.fn(() => progress.promise)
  const result = pdfStructureService(
    { operation: 'images', bytesBase64: 'AQ==', ocrAvailable: false },
    new AbortController().signal,
    callback,
  )
  FakeWorker.latest.onmessage?.({ data: { type: 'progress', done: 1, total: 2 } })
  FakeWorker.latest.onmessage?.({
    data: { type: 'result', result: { png: new Uint8Array([1, 2]) } },
  })
  let settled = false
  void result.then(() => {
    settled = true
  })
  await Promise.resolve()
  expect(settled).toBe(false)
  progress.resolve(null)
  expect(await result).toEqual({
    ok: true,
    header: { png: { $: 'b', k: 'u8', i: 0 } },
    buffersBase64: ['AQI='],
  })
  expect(callback).toHaveBeenCalledWith('progress', { done: 1, total: 2 })
})

const recovered: OcrRecognition = {
  lines: [
    {
      text: 'Recovered scan text line one',
      confidence: 0.95,
      box: { x0: 0.1, y0: 0.8, x1: 0.7, y1: 0.82 },
    },
    {
      text: 'and its second line follows',
      confidence: 0.95,
      box: { x0: 0.1, y0: 0.77, x1: 0.68, y1: 0.79 },
    },
  ],
}

async function scannedPdf(pages: number) {
  const scan = await PDFDocument.load(await buildScannedPdf())
  const doc = await PDFDocument.create()
  for (let i = 0; i < pages; i++) doc.addPage((await doc.copyPages(scan, [0]))[0]!)
  return doc.save()
}

it('fills real scanned pages in one pass from OCR answered later; a failed page keeps its image', async () => {
  const pdfium = await loadPdfium()
  let asked = 0
  const { tree } = await extractDocumentTree(await scannedPdf(2), {
    pdfium,
    ocr: async () => {
      const call = ++asked
      await new Promise((resolve) => setTimeout(resolve, 1))
      if (call === 1) throw new Error('native OCR request failed')
      return recovered
    },
  })
  expect(asked).toBe(2)
  expect(tree.pages.map((page) => page.status)).toEqual(['scanned', 'ocr'])
  expect(JSON.stringify(tree.blocks)).toContain('Recovered scan text')
})

it('reuses a pre-warmed worker across normal jobs and terminates on abort', async () => {
  warmStructureWorker()
  expect(FakeWorker.created).toBe(1)
  const warm = FakeWorker.latest
  expect(warm.postMessage).toHaveBeenCalledWith({ type: 'warmup' })

  const first = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([1]),
    ocr: null,
    onProgress: () => {},
    signal: new AbortController().signal,
  })
  expect(FakeWorker.created).toBe(1)
  warm.onmessage?.({ data: { type: 'result', result: { pass: 1 } } })
  await expect(first).resolves.toEqual({ pass: 1 })
  expect(warm.terminate).not.toHaveBeenCalled()

  const second = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([2]),
    ocr: null,
    onProgress: () => {},
    signal: new AbortController().signal,
  })
  expect(FakeWorker.created).toBe(1)
  warm.onmessage?.({ data: { type: 'result', result: { pass: 2 } } })
  await expect(second).resolves.toEqual({ pass: 2 })

  const controller = new AbortController()
  const third = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([3]),
    ocr: null,
    onProgress: () => {},
    signal: controller.signal,
  })
  controller.abort()
  await expect(third).rejects.toMatchObject({ name: 'AbortError' })
  expect(warm.terminate).toHaveBeenCalledOnce()

  const fourth = runStructureTree({
    operation: 'tree',
    bytes: new Uint8Array([4]),
    ocr: null,
    onProgress: () => {},
    signal: new AbortController().signal,
  })
  expect(FakeWorker.created).toBe(2)
  FakeWorker.latest.onmessage?.({ data: { type: 'result', result: { pass: 4 } } })
  await expect(fourth).resolves.toEqual({ pass: 4 })
})
