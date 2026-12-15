// Runs the xlsx engine (native/xlsx-wasm, wasm32-wasip1) off the main thread.
// Workbook bytes land in the preopened /work directory; requests are the sidecar's JSON protocol.
import wasmUrl from './generated/xlsx-wasm.wasm?url'
import { ConsoleStdout, File, OpenFile, PreopenDirectory, WASI } from '@seuoffice/web-platform/wasi'
import type { ResolvedWorkbookSave } from '../main/workbook-save-resolve'
import { installPivotEngineHost } from '../renderer/pivot-engine-host'
import { RECALC_UNREADABLE } from '../shared/recalc-limits'
import { settleRecalcReply } from './recalc-reply'
import { readRedactions } from './xlsx-entries'

// This worker has its own module state. Read redactions before the first
// save without starting the document engine on view-only opens.
installPivotEngineHost()

const PROTOCOL_VERSION = 1

export type WorkerRequest =
  | { id: number; kind: 'put'; name: string; bytes: ArrayBuffer }
  | { id: number; kind: 'drop'; name: string }
  | { id: number; kind: 'call'; request: unknown }
  | { id: number; kind: 'save'; source: string; target: string; save: ResolvedWorkbookSave }
  | { id: number; kind: 'redactions'; source: string }

export type WorkerReply =
  { id: number; ok: true; result?: unknown } | { id: number; ok: false; error: string }

/** The result of a `save` request; the bytes are the saved package */
export interface WorkerSaveResult {
  bytes: Uint8Array
  touchedEntries: readonly string[]
}

interface EngineExports {
  memory: WebAssembly.Memory
  seu_alloc(length: number): number
  seu_free(pointer: number, length: number): void
  seu_call(pointer: number, length: number): bigint
}

interface SidecarResponse {
  ok: boolean
  result?: unknown
  error?: { code: string; message: string }
}

const scope = self as unknown as {
  postMessage(message: WorkerReply, transfer?: Transferable[]): void
  addEventListener(type: 'message', listener: (event: MessageEvent<WorkerRequest>) => void): void
}

const work = new Map<string, File>()
const scratch = new Map<string, File>()
const encoder = new TextEncoder()
const decoder = new TextDecoder()

function createWasi(): WASI {
  return new WASI(
    [],
    ['TMPDIR=/tmp'],
    [
      new OpenFile(new File(new Uint8Array(0))),
      ConsoleStdout.lineBuffered((line) => console.log(line)),
      ConsoleStdout.lineBuffered((line) => console.warn(line)),
      new PreopenDirectory('/work', work),
      new PreopenDirectory('/tmp', new Map()),
      new PreopenDirectory('/save', scratch),
    ],
    { debug: false },
  )
}

let compiledModule: WebAssembly.Module | null = null

async function instantiatePrimary(): Promise<{
  exports: EngineExports
  module: WebAssembly.Module
}> {
  const wasi = createWasi()
  const imports = { wasi_snapshot_preview1: wasi.wasiImport }
  let instantiated: WebAssembly.WebAssemblyInstantiatedSource
  try {
    if (typeof WebAssembly.instantiateStreaming !== 'function') {
      throw new Error('instantiateStreaming unavailable')
    }
    instantiated = await WebAssembly.instantiateStreaming(fetch(wasmUrl), imports)
  } catch {
    // a static host that serves .wasm without the application/wasm type rejects streaming compilation
    const response = await fetch(wasmUrl)
    instantiated = await WebAssembly.instantiate(await response.arrayBuffer(), imports)
  }
  wasi.initialize(instantiated.instance as Parameters<WASI['initialize']>[0])
  compiledModule = instantiated.module
  return {
    exports: instantiated.instance.exports as unknown as EngineExports,
    module: instantiated.module,
  }
}

const primary = instantiatePrimary()
const engine: Promise<EngineExports> = primary.then((started) => started.exports)

async function startRecalcEngine(): Promise<EngineExports> {
  const module = compiledModule ?? (await primary).module
  const wasi = createWasi()
  const instance = await WebAssembly.instantiate(module, {
    wasi_snapshot_preview1: wasi.wasiImport,
  })
  wasi.initialize(instance as Parameters<WASI['initialize']>[0])
  return instance.exports as unknown as EngineExports
}

/**
 * The formula engine evaluates in an instance of its own, reading the same /work files. Its
 * importer can panic on a file another producer wrote (the desktop catches that; this build
 * cannot unwind, so a panic traps the whole instance), and a model it keeps is the largest
 * memory the page holds. A trapped instance is dropped with all it held; the viewer's sessions
 * live in the other one and go on.
 */
let recalcEngine: Promise<EngineExports> | null = null
const RECALC_COMMANDS = new Set(['recalc_cells', 'forget_recalc'])

async function callOn(instance: Promise<EngineExports>, request: unknown): Promise<unknown> {
  const exports = await instance
  const body = encoder.encode(JSON.stringify(request))
  const input = exports.seu_alloc(body.length)
  new Uint8Array(exports.memory.buffer, input, body.length).set(body)
  const packed = exports.seu_call(input, body.length)
  exports.seu_free(input, body.length)
  const pointer = Number(packed >> 32n)
  const length = Number(packed & 0xffffffffn)
  // memory.buffer is re-read after the call: the engine may have grown it
  const text = decoder.decode(new Uint8Array(exports.memory.buffer, pointer, length))
  exports.seu_free(pointer, length)
  return JSON.parse(text)
}

async function call(request: unknown): Promise<unknown> {
  const name = (request as { command?: unknown } | null)?.command
  if (typeof name !== 'string' || !RECALC_COMMANDS.has(name)) return callOn(engine, request)
  // nothing to forget in an instance that never started
  if (name === 'forget_recalc' && recalcEngine === null) return { ok: true, result: {} }
  const instance = (recalcEngine ??= startRecalcEngine())
  let reply: unknown
  try {
    reply = await callOn(instance, request)
  } catch (error) {
    if (recalcEngine === instance) recalcEngine = null
    console.warn('xlsx engine: the formula engine stopped', error)
    throw new Error(RECALC_UNREADABLE, { cause: error })
  }
  const settled = settleRecalcReply(reply)
  if (settled !== reply) console.warn('xlsx engine: the formula engine refused the workbook', reply)
  return settled
}

let nextRequestId = 0

/** One protocol command from inside the worker; rejects with the engine's message */
async function command(name: string, fields: Record<string, unknown>): Promise<unknown> {
  const response = (await call({
    version: PROTOCOL_VERSION,
    requestId: `worker-${nextRequestId++}`,
    command: name,
    ...fields,
  })) as SidecarResponse
  if (!response.ok) throw new Error(response.error?.message ?? `xlsx engine: ${name} failed`)
  return response.result
}

async function save(message: Extract<WorkerRequest, { kind: 'save' }>): Promise<WorkerSaveResult> {
  // the planner and its OOXML code load on the first save, not with the viewer
  const { saveWorkbook } = await import('./xlsx-save')
  return saveWorkbook({ command, work, scratch }, message.source, message.target, message.save)
}

// read_range indexes a sheet only as far as it reads; the rest is indexed here, one chunk of
// rows (a few tens of ms) per task while the page is open, so a request never waits behind
// more than one chunk and a later read deeper in the sheet finds its rows indexed
let indexing = false
const idle = new MessageChannel()
idle.port1.onmessage = () => {
  command('index_step', { chunks: 1 }).then(
    (result) => {
      const pending = typeof result === 'object' && result !== null && 'pending' in result
      if (pending && result.pending === true) idle.port2.postMessage(null)
      else indexing = false
    },
    (error: unknown) => {
      indexing = false
      console.warn('xlsx engine: indexing stopped', error)
    },
  )
}

function keepIndexing(): void {
  if (indexing) return
  indexing = true
  idle.port2.postMessage(null)
}

function fail(id: number, error: unknown): void {
  scope.postMessage({
    id,
    ok: false,
    error: error instanceof Error ? error.message : String(error),
  })
}

scope.addEventListener('message', (event) => {
  const message = event.data
  const { id } = message
  if (message.kind === 'put') {
    work.set(message.name, new File(new Uint8Array(message.bytes)))
    scope.postMessage({ id, ok: true })
    return
  }
  if (message.kind === 'drop') {
    work.delete(message.name)
    // the formula model a recalc kept for the file goes with it
    command('forget_recalc', { path: `/work/${message.name}` }).then(
      () => scope.postMessage({ id, ok: true }),
      (error: unknown) => fail(id, error),
    )
    return
  }
  if (message.kind === 'save') {
    save(message).then(
      (result) => scope.postMessage({ id, ok: true, result }, [result.bytes.buffer]),
      (error: unknown) => fail(id, error),
    )
    return
  }
  if (message.kind === 'redactions') {
    // a view-only page asks this on every open: it runs without the planner `save` loads
    readRedactions({ command, work, scratch }, message.source).then(
      (result) => scope.postMessage({ id, ok: true, result }),
      (error: unknown) => fail(id, error),
    )
    return
  }
  call(message.request).then(
    (result) => {
      scope.postMessage({ id, ok: true, result })
      keepIndexing()
    },
    (error: unknown) => fail(id, error),
  )
})
