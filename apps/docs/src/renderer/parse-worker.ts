import { parseDocx } from '@seuoffice/docx-engine'
import engineUrl from '@seuoffice/docx-engine/engine-url'
import { initDocxEngine } from '@seuoffice/docx-engine/init'
import type { ParseWorkerInit, ParseWorkerRequest, ParseWorkerResponse } from './parse-off-thread'

/** Worker entry: parse a .docx (or convert an .odt and parse its bridge docx) off the UI thread and hand the model back. */

const post = (msg: ParseWorkerResponse, transfer: Transferable[] = []) =>
  (self as unknown as Worker).postMessage(msg, transfer)

// Wait for the main thread's init message (carrying its already-compiled WebAssembly.Module)
// before falling back to fetching and compiling engineUrl independently.
let engineStarted: Promise<void> | null = null

function startEngine(wasmModule?: WebAssembly.Module): Promise<void> {
  if (!engineStarted) {
    const init = wasmModule
      ? initDocxEngine(wasmModule).catch(() => initDocxEngine(engineUrl))
      : initDocxEngine(engineUrl)
    engineStarted = init.catch((error) => {
      engineStarted = null
      throw error
    })
  }
  return engineStarted
}

self.onmessage = async (e: MessageEvent<ParseWorkerInit | ParseWorkerRequest>) => {
  if ('type' in e.data) {
    void startEngine(e.data.wasmModule).catch(() => {})
    return
  }
  const { id, bytes, format } = e.data
  try {
    await startEngine()
    // an ODT converts to its bridge docx first; the caller kept its own copy
    const odt =
      format === 'odt'
        ? await (await import('@seuoffice/odt-engine')).odtToDocx(new Uint8Array(bytes))
        : null
    const parsed = await parseDocx(odt ? odt.docxBytes : new Uint8Array(bytes))
    // HTML altChunks convert through the host's hidden window, reachable only
    // from the UI thread: hand the bytes back for the inline parse
    if (parsed.extras.altChunksNeedConverter) {
      post({ id, ok: false, error: 'altChunk needs the UI thread', bytes }, [bytes])
      return
    }
    // the model keeps the source bytes for save patching and the embedded font
    // faces: move those buffers back instead of copying them
    const buffers = new Set<ArrayBuffer>([parsed.internal.originalBytes.buffer as ArrayBuffer])
    for (const f of parsed.embeddedFonts ?? []) buffers.add(f.data.buffer as ArrayBuffer)
    post(
      { id, ok: true, parsed, ...(odt ? { odt: { bridge: odt.bridge, report: odt.report } } : {}) },
      [...buffers],
    )
  } catch (err) {
    // the caller retries on the UI thread with the same bytes
    post({ id, ok: false, error: String(err), bytes }, [bytes])
  }
}
