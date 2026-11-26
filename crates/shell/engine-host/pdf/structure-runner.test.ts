import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { runStructureTree, type NativeOcrRequest } from './structure-runner'
import { withAnsweredOcr } from './structure-ocr'
import type { OcrEngine, OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'
import { pdfStructureService } from '../pdf'

class FakeWorker {
  static latest: FakeWorker
  onerror: ((event: { message: string }) => void) | null = null
  onmessageerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  terminate = vi.fn()
  postMessage = vi.fn()
  constructor(readonly url: URL) {
    FakeWorker.latest = this
  }
}

// A page that is not cross-origin isolated has no shared memory (WKWebView, decision 0041).
beforeEach(() => {
  vi.stubGlobal('SharedArrayBuffer', undefined)
  vi.stubGlobal('Atomics', undefined)
  vi.stubGlobal('document', { baseURI: 'https://engine-host/' })
  vi.stubGlobal('Worker', FakeWorker)
})
afterEach(() => vi.unstubAllGlobals())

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

// A stand-in pipeline: page i is scanned when `scanned` says so, and its text is what the OCR
// engine recognised, as the real pipeline calls its engine (synchronously, per scanned page).
function pipeline(scanned: boolean[]) {
  const runs: boolean[] = []
  const run = async (ocr: OcrEngine, progress: boolean) => {
    runs.push(progress)
    return scanned.map((isScanned, i) =>
      isScanned
        ? (ocr(new Uint8Array([i, 7]), { widthPt: 100 + i, heightPt: 200 })?.lines[0]?.text ?? null)
        : `text ${i}`,
    )
  }
  return { run, runs }
}
const line = (text: string): OcrRecognition => ({
  lines: [{ text, confidence: 1, box: { x0: 0, y0: 0, x1: 1, y1: 1 } }],
})

it('recognises the scanned pages by message and fills them in a second pass', async () => {
  const { run, runs } = pipeline([false, true, false, true])
  const asked: [number[], number][] = []
  const result = await withAnsweredOcr(run, async (png, page) => {
    asked.push([[...png], page.widthPt])
    return line(`ocr ${png[0]}`)
  })
  expect(result).toEqual(['text 0', 'ocr 1', 'text 2', 'ocr 3'])
  expect(asked).toEqual([
    [[1, 7], 101],
    [[3, 7], 103],
  ])
  expect(runs).toEqual([true, false])
})

it('runs once when no page asks for OCR', async () => {
  const { run, runs } = pipeline([false, false])
  const ask = vi.fn()
  expect(await withAnsweredOcr(run, ask)).toEqual(['text 0', 'text 1'])
  expect(ask).not.toHaveBeenCalled()
  expect(runs).toEqual([true])
})

it('fails when the second pass asks for other renders than the first', async () => {
  let pass = 0
  const run = async (ocr: OcrEngine) => {
    pass++
    return ocr(new Uint8Array([pass]), { widthPt: 1, heightPt: 1 })
  }
  await expect(withAnsweredOcr(run, async () => line('x'))).rejects.toThrow(
    'the OCR pass did not repeat its pages',
  )
})

it('keeps the job when native OCR fails for one page, whose fallback the pipeline keeps', async () => {
  const run = async (ocr: OcrEngine) =>
    [0, 1].map((i) => {
      try {
        return ocr(new Uint8Array([i]), { widthPt: 1, heightPt: 1 })?.lines[0]?.text ?? null
      } catch {
        return 'fallback'
      }
    })
  const result = await withAnsweredOcr(run, async (png) => {
    if (png[0] === 0) throw new Error('native OCR request failed')
    return line('ocr 1')
  })
  expect(result).toEqual(['fallback', 'ocr 1'])
})

it('fills a real scanned page with the text native OCR gave by message', async () => {
  const { extractDocumentTree } =
    await import('../../../../packages/pdf-structure/src/tree/extract')
  const { buildScannedPdf } = await import('../../../../packages/pdf2docx/tests/helpers/fixtures')
  const { loadPdfium } = await import('../../../../packages/pdf2docx/tests/helpers/wasm')
  const pdfium = await loadPdfium()
  const pdf = await buildScannedPdf()
  const asked: number[] = []
  const { tree } = await withAnsweredOcr(
    (ocr) => extractDocumentTree(pdf, { pdfium, ocr }),
    async (png) => {
      asked.push(png.length)
      return {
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
    },
  )
  expect(asked).toHaveLength(1)
  expect(tree.pages[0]!.status).toBe('ocr')
  expect(JSON.stringify(tree.blocks)).toContain('Recovered scan text')
})
