import {
  workbookFileSchema,
  workbookMediaResultSchema,
  workbookRedactionsResultSchema,
  type WorkbookFormulaCellsRequest,
  type WorkbookFormulaCellsResult,
  type WorkbookMediaRequest,
  type WorkbookMediaResult,
  type WorkbookRangeRequest,
  type WorkbookRangeResult,
  type WorkbookRedactionsResult,
} from '../shared/desktop-api'
import type { ResolvedRecalcRequest } from '../main/workbook-recalc-resolve'
import type { ResolvedWorkbookSave } from '../main/workbook-save-resolve'
import type { WorkerReply, WorkerRequest, WorkerSaveResult } from './xlsx-worker'

const PROTOCOL_VERSION = 1

// The engine does not know the digest or the read-only flag; the host adds them, as the desktop open does.
const sidecarOpenResultSchema = workbookFileSchema.omit({ sha256: true, readOnly: true })
export type SidecarOpenResult = ReturnType<typeof sidecarOpenResultSchema.parse>

interface SidecarResponse {
  ok: boolean
  result?: unknown
  error?: { code: string; message: string }
}

type DistributiveOmit<T, K extends keyof never> = T extends unknown ? Omit<T, K> : never

/**
 * Fast envelope guard for `read_range` results from the bundled xlsx-wasm engine.
 * Avoids per-cell Zod cloning/validation across up to 100k cells on the main thread
 * while still verifying the response shape and normalizing optional defaults.
 */
export function normalizeRangeResult(raw: unknown): WorkbookRangeResult {
  if (typeof raw !== 'object' || raw === null) {
    throw new Error('xlsx engine: invalid read_range response')
  }
  const value = raw as Record<string, unknown>
  if (
    !Array.isArray(value.cells) ||
    !Array.isArray(value.rows) ||
    !Array.isArray(value.merges) ||
    !Array.isArray(value.hyperlinks) ||
    typeof value.indexingComplete !== 'boolean'
  ) {
    throw new Error('xlsx engine: malformed read_range payload')
  }
  if (value.pageSetup === undefined) {
    value.pageSetup = null
  }
  return value as unknown as WorkbookRangeResult
}

/** Fast envelope guard for `read_formula_cells` results from the bundled xlsx-wasm engine. */
export function normalizeFormulaCellsResult(raw: unknown): WorkbookFormulaCellsResult {
  if (typeof raw !== 'object' || raw === null) {
    throw new Error('xlsx engine: invalid read_formula_cells response')
  }
  const value = raw as Record<string, unknown>
  if (
    !Array.isArray(value.cells) ||
    !Array.isArray(value.sharedGroups) ||
    typeof value.indexingComplete !== 'boolean' ||
    typeof value.truncated !== 'boolean'
  ) {
    throw new Error('xlsx engine: malformed read_formula_cells payload')
  }
  return value as unknown as WorkbookFormulaCellsResult
}

/** The sidecar client of the desktop build, backed by the xlsx engine running in a Web Worker. */
export class WasmSidecarClient {
  private readonly worker = new Worker(new URL('./xlsx-worker.ts', import.meta.url), {
    type: 'module',
  })
  private readonly pending = new Map<number, (reply: WorkerReply) => void>()
  private nextId = 0

  constructor() {
    this.worker.addEventListener('message', (event: MessageEvent<WorkerReply>) => {
      this.pending.get(event.data.id)?.(event.data)
      this.pending.delete(event.data.id)
    })
    this.worker.addEventListener('error', (event) => {
      for (const resolve of this.pending.values())
        resolve({ id: -1, ok: false, error: event.message })
      this.pending.clear()
    })
  }

  private post(message: DistributiveOmit<WorkerRequest, 'id'>, transfer: Transferable[] = []) {
    const id = this.nextId++
    return new Promise<WorkerReply>((resolve) => {
      this.pending.set(id, resolve)
      this.worker.postMessage({ ...message, id }, transfer)
    })
  }

  private async send(command: string, fields: Record<string, unknown>): Promise<unknown> {
    const reply = await this.post({
      kind: 'call',
      request: { version: PROTOCOL_VERSION, requestId: String(this.nextId), command, ...fields },
    })
    if (!reply.ok) throw new Error(reply.error)
    const response = reply.result as SidecarResponse
    if (!response.ok) throw new Error(response.error?.message ?? `xlsx engine: ${command} failed`)
    return response.result
  }

  /**
   * Makes the workbook readable by the engine as /work/<name>. The bytes are copied, unless
   * `handOver`: then a view of a whole buffer moves to the engine and is empty here after.
   */
  async put(name: string, bytes: Uint8Array, handOver = false): Promise<string> {
    const whole = bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength
    const buffer =
      handOver && whole && bytes.buffer instanceof ArrayBuffer ? bytes.buffer : bytes.slice().buffer
    const reply = await this.post({ kind: 'put', name, bytes: buffer }, [buffer])
    if (!reply.ok) throw new Error(reply.error)
    return `/work/${name}`
  }

  async open(path: string, locale: string, shortDateFormat?: string): Promise<SidecarOpenResult> {
    const result = await this.send('open', {
      path,
      locale,
      ...(shortDateFormat === undefined ? {} : { shortDateFormat }),
    })
    return sidecarOpenResultSchema.parse(result)
  }

  async readRange(request: WorkbookRangeRequest): Promise<WorkbookRangeResult> {
    const result = await this.send('read_range', {
      sessionId: request.sessionId,
      sheetId: request.sheetId,
      range: request.range,
    })
    return normalizeRangeResult(result)
  }

  /** One sheet's formula cells; `indexingComplete` stays false until the sheet is indexed */
  async readFormulaCells(
    request: WorkbookFormulaCellsRequest,
  ): Promise<WorkbookFormulaCellsResult> {
    const result = await this.send('read_formula_cells', {
      sessionId: request.sessionId,
      sheetId: request.sheetId,
    })
    return normalizeFormulaCellsResult(result)
  }

  /**
   * Evaluates /work/<name> with the edits and answers the read ranges, as the desktop sidecar's
   * recalc_cells does; the answer still names sheets by their file names
   */
  async recalc(name: string, request: ResolvedRecalcRequest): Promise<unknown> {
    return this.send('recalc_cells', { path: `/work/${name}`, ...request })
  }

  /** The bytes of one picture of the open workbook, by the id its visual, cell or note carries */
  async readMedia(request: WorkbookMediaRequest): Promise<WorkbookMediaResult> {
    const result = await this.send('read_media', {
      sessionId: request.sessionId,
      visualId: request.visualId,
    })
    return workbookMediaResultSchema.parse(result)
  }

  async close(sessionId: string): Promise<void> {
    await this.send('close', { sessionId })
  }

  /** Forgets /work/<name>; a workbook still open in the engine must be closed first */
  async drop(name: string): Promise<void> {
    const reply = await this.post({ kind: 'drop', name })
    if (!reply.ok) throw new Error(reply.error)
  }

  /** Writes /work/<target>: /work/<source> with the save's edits, untouched entries copied as they are */
  async save(
    source: string,
    target: string,
    save: ResolvedWorkbookSave,
  ): Promise<WorkerSaveResult> {
    const reply = await this.post({ kind: 'save', source, target, save })
    if (!reply.ok) throw new Error(reply.error)
    return reply.result as WorkerSaveResult
  }

  /** The cells the reader withheld from the model in /work/<source> (the desktop's readWorkbookRedactions) */
  async readRedactions(source: string): Promise<WorkbookRedactionsResult> {
    const reply = await this.post({ kind: 'redactions', source })
    if (!reply.ok) throw new Error(reply.error)
    return workbookRedactionsResultSchema.parse(reply.result)
  }
}
