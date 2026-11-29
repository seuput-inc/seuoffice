import { extractImages, extractStructure } from './structure'
import { blankPages, pageFingerprints, warmPdfium } from './pdfium-text'
import { sha256Hex } from '../../../../packages/pdf-structure/src/tree/hash'
import type { OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'

interface Warmup {
  type: 'warmup'
}
interface Request {
  operation: 'tree' | 'fingerprints' | 'blankPages' | 'images'
  bytes: ArrayBuffer
  password?: string
  pages?: number[]
  minImagePx?: number
  ocrAvailable: boolean
}
interface OcrReply {
  type: 'ocr-reply'
  requestId: number
  ok: boolean
  result?: unknown
}
type Page = { widthPt: number; heightPt: number }

const worker = self as unknown as {
  onmessage: ((event: MessageEvent<Warmup | Request | OcrReply>) => void) | null
  postMessage(message: unknown, transfer?: Transferable[]): void
}
let nextOcr = 0
const pendingOcr = new Map<number, (reply: OcrReply) => void>()

function recognition(value: unknown): OcrRecognition | null {
  if (value === null) return null
  if (!value || typeof value !== 'object' || !('lines' in value) || !Array.isArray(value.lines))
    throw new Error('invalid native OCR response')
  return value as OcrRecognition
}

/** One request to the page's native OCR, answered by message: no shared memory, no wait. */
function askOcr(png: Uint8Array, page: Page): Promise<OcrRecognition | null> {
  const requestId = ++nextOcr
  const data = png.slice().buffer
  const { promise, resolve, reject } = Promise.withResolvers<OcrRecognition | null>()
  pendingOcr.set(requestId, (reply) => {
    try {
      if (!reply.ok) throw new Error('native OCR request failed')
      resolve(recognition(reply.result))
    } catch (error) {
      reject(error)
    }
  })
  worker.postMessage({ type: 'ocr', requestId, png: data, page }, [data])
  return promise
}

type Progress = (done: number, total: number) => void

function tree(request: Request, bytes: Uint8Array, onProgress: Progress) {
  return extractStructure({
    bytes,
    ...(request.password === undefined ? {} : { password: request.password }),
    ...(request.pages === undefined ? {} : { pages: request.pages }),
    signal: new AbortController().signal,
    ocr: request.ocrAvailable ? askOcr : null,
    onProgress,
  })
}

function transferables(value: unknown, buffers: Set<ArrayBuffer>, seen: Set<object>): void {
  if (!value || typeof value !== 'object' || seen.has(value)) return
  seen.add(value)
  if (value instanceof Uint8Array) {
    if (value.buffer instanceof ArrayBuffer) buffers.add(value.buffer)
    return
  }
  if (Array.isArray(value)) {
    for (const item of value) transferables(item, buffers, seen)
  } else {
    for (const item of Object.values(value)) transferables(item, buffers, seen)
  }
}

worker.onmessage = async (event) => {
  const data = event.data
  if ('type' in data && data.type === 'warmup') {
    void warmPdfium().catch(() => {
      worker.postMessage({ type: 'warmup-failed' })
    })
    return
  }
  if ('type' in data && data.type === 'ocr-reply') {
    const settle = pendingOcr.get(data.requestId)
    pendingOcr.delete(data.requestId)
    settle?.(data)
    return
  }
  nextOcr = 0
  pendingOcr.clear()
  try {
    const request = data as Request
    const bytes = new Uint8Array(request.bytes)
    const onProgress: Progress = (done, total) =>
      worker.postMessage({ type: 'progress', done, total })
    const result =
      request.operation === 'fingerprints'
        ? {
            docHash: sha256Hex(bytes),
            fingerprints: await pageFingerprints(bytes, request.password, onProgress),
          }
        : request.operation === 'blankPages'
          ? await blankPages(bytes, request.password, onProgress)
          : request.operation === 'images'
            ? await extractImages(
                bytes,
                request.password,
                request.pages,
                request.minImagePx,
                onProgress,
              )
            : await tree(request, bytes, onProgress)
    const buffers = new Set<ArrayBuffer>()
    transferables(result, buffers, new Set())
    worker.postMessage({ type: 'result', result }, [...buffers])
  } catch (error) {
    const e = error instanceof Error ? error : new Error(String(error))
    const extra = e as Error & { code?: unknown; validRange?: unknown }
    worker.postMessage({
      type: 'error',
      error: { name: e.name, message: e.message, code: extra.code, validRange: extra.validRange },
    })
  }
}
