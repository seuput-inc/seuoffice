import type { OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'

export interface NativeOcrRequest {
  requestId: number
  png: Uint8Array
  page: { widthPt: number; heightPt: number }
  signal: AbortSignal
}

export interface StructureRunRequest {
  operation: 'tree' | 'fingerprints' | 'blankPages' | 'images'
  bytes: Uint8Array
  password?: string
  pages?: number[]
  minImagePx?: number
  ocr: ((request: NativeOcrRequest) => Promise<OcrRecognition | null>) | null
  onProgress: (done: number, total: number) => void
  signal: AbortSignal
}

// No shared memory: the worker asks for OCR by message and the answer comes back the same way,
// so a job runs in a page that is not cross-origin isolated (WKWebView never is, decision 0041).
//
// Keep one idle worker warm so the first PDF structure/OCR job does not pay the cold script parse
// and PDFium WebAssembly compilation cost on click. Any aborted, timed-out, or failed job still
// terminates its worker so cancellation remains immediate and isolated.

let idleWorker: Worker | null = null

function spawnStructureWorker(): Worker {
  return new Worker(new URL('./pdf/structure-worker.js', document.baseURI), {
    type: 'module',
  })
}

function parkIdleWorker(worker: Worker): void {
  if (idleWorker !== null) {
    worker.terminate()
    return
  }
  const drop = () => {
    if (idleWorker === worker) idleWorker = null
    worker.onerror = null
    worker.onmessageerror = null
    worker.onmessage = null
    worker.terminate()
  }
  worker.onerror = drop
  worker.onmessageerror = drop
  worker.onmessage = (event) => {
    const message: unknown = event.data
    if (
      message &&
      typeof message === 'object' &&
      'type' in message &&
      message.type === 'warmup-failed'
    ) {
      drop()
    }
  }
  idleWorker = worker
}

/** Pre-starts the idle structure worker and warms its PDFium WebAssembly module in the background. */
export function warmStructureWorker(): void {
  if (idleWorker !== null || typeof Worker !== 'function') return
  const worker = spawnStructureWorker()
  parkIdleWorker(worker)
  try {
    worker.postMessage({ type: 'warmup' })
  } catch {
    resetStructureWorker()
  }
}

/** Terminates any parked idle structure worker (used on page teardown and in tests). */
export function resetStructureWorker(): void {
  const worker = idleWorker
  idleWorker = null
  if (!worker) return
  worker.onerror = null
  worker.onmessageerror = null
  worker.onmessage = null
  worker.terminate()
}

export async function runStructureTree(request: StructureRunRequest): Promise<unknown> {
  if (request.signal.aborted) throw new DOMException('The job was cancelled', 'AbortError')
  const worker = idleWorker ?? spawnStructureWorker()
  if (idleWorker === worker) idleWorker = null
  const { promise, resolve, reject } = Promise.withResolvers<unknown>()
  let settled = false
  const lifetime = new AbortController()
  let lastOcr = 0
  const ocrTimers = new Set<() => void>()
  const finish = (error?: Error, result?: unknown) => {
    if (settled) return
    settled = true
    request.signal.removeEventListener('abort', abort)
    for (const clear of ocrTimers) clear()
    ocrTimers.clear()
    lifetime.abort()
    worker.onerror = null
    worker.onmessageerror = null
    worker.onmessage = null
    if (error) {
      worker.terminate()
      reject(error)
    } else {
      parkIdleWorker(worker)
      resolve(result)
    }
  }
  const abort = () => finish(new DOMException('The job was cancelled', 'AbortError'))
  request.signal.addEventListener('abort', abort, { once: true })
  worker.onerror = (event) => finish(new Error(event.message || 'structure worker failed'))
  worker.onmessageerror = () => finish(new Error('structure worker returned an invalid message'))
  worker.onmessage = (event) => {
    const message: unknown = event.data
    if (!message || typeof message !== 'object' || !('type' in message)) {
      finish(new Error('structure worker returned an invalid message'))
      return
    }
    if (message.type === 'warmup-failed') {
      // Background warmup failed before this job took the worker; pdfium() already cleared its
      // rejected cache so the active job retries cleanly.
      return
    }
    if (
      message.type === 'progress' &&
      'done' in message &&
      'total' in message &&
      typeof message.done === 'number' &&
      typeof message.total === 'number'
    ) {
      request.onProgress(message.done, message.total)
      return
    }
    if (message.type === 'result' && 'result' in message) {
      finish(undefined, message.result)
      return
    }
    if (
      message.type === 'error' &&
      'error' in message &&
      message.error &&
      typeof message.error === 'object' &&
      'message' in message.error &&
      typeof message.error.message === 'string'
    ) {
      const error = new Error(message.error.message) as Error & {
        code?: unknown
        validRange?: unknown
      }
      if ('name' in message.error && typeof message.error.name === 'string')
        error.name = message.error.name
      if ('code' in message.error) error.code = message.error.code
      if ('validRange' in message.error) error.validRange = message.error.validRange
      finish(error)
      return
    }
    if (
      message.type !== 'ocr' ||
      !('requestId' in message) ||
      typeof message.requestId !== 'number' ||
      !Number.isSafeInteger(message.requestId) ||
      message.requestId <= lastOcr ||
      !('png' in message) ||
      !(message.png instanceof ArrayBuffer) ||
      !('page' in message) ||
      !message.page ||
      typeof message.page !== 'object' ||
      !('widthPt' in message.page) ||
      !('heightPt' in message.page) ||
      typeof message.page.widthPt !== 'number' ||
      typeof message.page.heightPt !== 'number' ||
      request.ocr === null
    ) {
      finish(new Error('structure worker returned an invalid OCR request'))
      return
    }
    const requestId = message.requestId
    lastOcr = requestId
    const nativeOcr = request.ocr
    const timer = setTimeout(() => finish(new Error('native OCR request timed out')), 30_000)
    const clear = () => clearTimeout(timer)
    ocrTimers.add(clear)
    const input: NativeOcrRequest = {
      requestId,
      png: new Uint8Array(message.png),
      page: { widthPt: message.page.widthPt, heightPt: message.page.heightPt },
      signal: lifetime.signal,
    }
    const reply = (ok: boolean, result?: OcrRecognition | null) => {
      clear()
      ocrTimers.delete(clear)
      if (!settled) worker.postMessage({ type: 'ocr-reply', requestId, ok, result })
    }
    void Promise.resolve()
      .then(() => nativeOcr(input))
      .then(
        (result) => reply(true, result),
        () => reply(false),
      )
  }
  const bytes =
    request.bytes.byteOffset === 0 &&
    request.bytes.byteLength === request.bytes.buffer.byteLength &&
    request.bytes.buffer instanceof ArrayBuffer
      ? request.bytes.buffer
      : request.bytes.slice().buffer
  try {
    worker.postMessage(
      {
        operation: request.operation,
        bytes,
        password: request.password,
        pages: request.pages,
        minImagePx: request.minImagePx,
        ocrAvailable: request.ocr !== null,
      },
      [bytes],
    )
  } catch (error) {
    finish(error instanceof Error ? error : new Error(String(error)))
  }
  if (request.signal.aborted) abort()
  return promise
}
