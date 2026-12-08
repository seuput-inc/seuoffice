import { parseDocx } from '@seuoffice/docx-engine'
import { docxEngineModule } from '@seuoffice/docx-engine/init'
import type { BridgeMap, ConversionReport } from '@seuoffice/odt-engine'

type Parsed = Awaited<ReturnType<typeof parseDocx>>

export interface ParseWorkerInit {
  type: 'init'
  wasmModule?: WebAssembly.Module
}

export interface ParseWorkerRequest {
  id: number
  bytes: ArrayBuffer
  /** 'odt': convert with odtToDocx first and parse the bridge docx */
  format?: 'odt'
}

/** what opening an ODT adds to the parsed bridge docx */
export interface OdtConversion {
  bridge: BridgeMap
  report: ConversionReport
}

export type ParseWorkerResponse =
  | { id: number; ok: true; parsed: Parsed; odt?: OdtConversion }
  | { id: number; ok: false; error: string; bytes: ArrayBuffer }

/**
 * Parsing a large .docx (unzip, XML, block model) took the UI thread for
 * seconds to tens of seconds with the "Opening…" screen frozen. The parse
 * runs in a module Worker; the bytes are transferred there and the model
 * (structured-cloneable: plain objects, Maps, typed arrays) comes back with
 * its source bytes and font buffers transferred, not copied. Without Worker
 * support, or when the worker fails, the same parse runs inline.
 */

let worker: Worker | null = null
let nextId = 0
const pending = new Map<number, (r: ParseWorkerResponse) => void>()

function getWorker(): Worker | null {
  if (worker) return worker
  if (typeof Worker === 'undefined') return null
  try {
    worker = new Worker(new URL('./parse-worker.ts', import.meta.url), { type: 'module' })
  } catch {
    return null
  }
  worker.onmessage = (e: MessageEvent<ParseWorkerResponse>) => {
    const resolve = pending.get(e.data.id)
    if (!resolve) return
    pending.delete(e.data.id)
    resolve(e.data)
  }
  // a crashed worker (out of memory on a huge file) fails every waiting parse;
  // they fall back inline and the next parse starts a fresh worker
  worker.onerror = () => {
    const waiting = [...pending.entries()]
    pending.clear()
    worker?.terminate()
    worker = null
    for (const [id, resolve] of waiting) {
      resolve({ id, ok: false, error: 'parse worker failed', bytes: new ArrayBuffer(0) })
    }
  }
  // Share the main thread's already-compiled office_wasm module with the worker so
  // WKWebView does not fetch and compile a second 27 MB Wasm binary inside the same
  // WebContent process (which can trigger ContentProcessTerminated under memory pressure).
  const wasmModule = docxEngineModule() ?? undefined
  try {
    if (wasmModule) {
      try {
        worker.postMessage({ type: 'init', wasmModule } satisfies ParseWorkerInit)
      } catch {
        worker.postMessage({ type: 'init' } satisfies ParseWorkerInit)
      }
    } else {
      worker.postMessage({ type: 'init' } satisfies ParseWorkerInit)
    }
  } catch {
    worker.terminate()
    worker = null
    return null
  }
  return worker
}

/** how parses ran, for probes and troubleshooting */
export const parseStats = { worker: 0, inline: 0 }

export interface ParseOffThreadOptions {
  /** the caller hands the bytes over: their buffer is transferred to the worker
   *  and the view detaches. Default copies, since a save reparse may pass the
   *  live document's own source bytes (an unchanged save returns them as is) */
  owned?: boolean
}

export async function parseDocxOffThread(
  bytes: Uint8Array,
  options: ParseOffThreadOptions = {},
): Promise<Parsed> {
  const w = getWorker()
  if (!w) {
    parseStats.inline++
    return parseDocx(bytes)
  }
  const whole = bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength
  const owned =
    options.owned && whole ? (bytes.buffer as ArrayBuffer) : (bytes.slice().buffer as ArrayBuffer)
  const id = ++nextId
  const response = await new Promise<ParseWorkerResponse>((resolve) => {
    pending.set(id, resolve)
    w.postMessage({ id, bytes: owned } satisfies ParseWorkerRequest, [owned])
  })
  if (response.ok) {
    parseStats.worker++
    return response.parsed
  }
  // a parse error surfaces the same way inline (the caller reports it);
  // a lost buffer (worker crash) is the one case with nothing to retry on
  if (response.bytes.byteLength === 0) throw new Error(response.error)
  parseStats.inline++
  return parseDocx(new Uint8Array(response.bytes))
}
/** ODT → bridge docx → parsed model, the same way the worker does it */
export async function convertOdtInline(
  odtBytes: Uint8Array,
): Promise<{ parsed: Parsed } & OdtConversion> {
  const { odtToDocx } = await import('@seuoffice/odt-engine')
  const { docxBytes, bridge, report } = await odtToDocx(odtBytes)
  return { parsed: await parseDocx(docxBytes), bridge, report }
}

/**
 * Open an ODT off the UI thread: the worker converts it (odtToDocx) and parses
 * the bridge docx. The ODT bytes are always copied — the caller keeps them as
 * the save baseline. A conversion error (password, corrupt file) is raised by
 * the inline retry, so the caller sees the engine's own error class.
 */
export async function parseOdtOffThread(
  odtBytes: Uint8Array,
): Promise<{ parsed: Parsed } & OdtConversion> {
  const w = getWorker()
  if (!w) {
    parseStats.inline++
    return convertOdtInline(odtBytes)
  }
  const copy = odtBytes.slice().buffer as ArrayBuffer
  const id = ++nextId
  const response = await new Promise<ParseWorkerResponse>((resolve) => {
    pending.set(id, resolve)
    w.postMessage({ id, bytes: copy, format: 'odt' } satisfies ParseWorkerRequest, [copy])
  })
  if (response.ok && response.odt) {
    parseStats.worker++
    return { parsed: response.parsed, ...response.odt }
  }
  parseStats.inline++
  return convertOdtInline(odtBytes)
}

if (typeof window !== 'undefined') {
  ;(window as unknown as Record<string, unknown>).__docsParseStats = parseStats
}
