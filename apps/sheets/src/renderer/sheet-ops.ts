import { WASI } from '@seuoffice/web-platform/wasi'
import { assertWasmRequestSize } from '@seuoffice/xlsx-gateway/shared/wasm-request'
import base64 from 'virtual:sheet-ops'

interface SheetOpsExports {
  memory: WebAssembly.Memory
  seu_alloc(length: number): number
  seu_call(): bigint
}

let engine: SheetOpsExports | undefined
const encoder = new TextEncoder()
const decoder = new TextDecoder()

function start(): SheetOpsExports {
  const wasi = new WASI([], [], [], { debug: false })
  const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0))
  const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes), {
    wasi_snapshot_preview1: wasi.wasiImport,
  })
  wasi.initialize(instance as Parameters<WASI['initialize']>[0])
  return instance.exports as unknown as SheetOpsExports
}

/** Native sheet operations are synchronous to stay inside the clipboard event (and the pivot handlers). */
export function sheetOps<T>(
  operation: 'duplicate' | 'clipboard' | 'rows' | 'move' | 'pivot' | 'gateway',
  request: unknown,
): T {
  const bytes = encoder.encode(JSON.stringify([operation, request]))
  assertWasmRequestSize(bytes)
  const wasm = (engine ??= start())
  const input = wasm.seu_alloc(bytes.length)
  new Uint8Array(wasm.memory.buffer, input, bytes.length).set(bytes)
  const packed = wasm.seu_call()
  const offset = Number(packed >> 32n)
  const length = Number(packed & 0xffffffffn)
  const result = JSON.parse(decoder.decode(new Uint8Array(wasm.memory.buffer, offset, length))) as
    { Ok: T } | { Err: string }
  if ('Err' in result) throw new Error(result.Err)
  return result.Ok
}
