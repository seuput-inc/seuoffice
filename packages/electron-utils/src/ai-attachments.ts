/**
 * Shared main-process AI attachment validation, pasted-image staging, paginated
 * text reading (with LRU cache + unsaved-file redaction guard), base64 image
 * reading, and IPC handler registration.
 *
 * Pure TypeScript with zero runtime `electron` or document-engine dependency:
 * callers inject the `@seuoffice/file-parse` adapter and Electron primitives.
 */
import { mkdirSync, readFileSync, readdirSync, statSync, unlinkSync, writeFileSync } from 'node:fs'
import { basename, extname, join } from 'node:path'
import type { BrowserWindow, Dialog, OpenDialogOptions, OpenDialogReturnValue } from 'electron'
import { createI18n, defineStrings, normalizeLang } from '@seuoffice/i18n'
import { showOpenDialogWithMemory } from './dialog-memory'
import { assertFileSaved } from './unsaved-files'

/** Maximum characters returned by a single attachment text read. */
export const ATTACHMENT_READ_MAX_CHARS = 48_000
/** Default LRU cache size for parsed attachment text. */
export const ATTACHMENT_TEXT_CACHE_LIMIT = 8
/** Temp subdirectory for clipboard-pasted images. */
export const PASTED_IMAGE_DIR_NAME = 'seuoffice-pasted'
/** Pasted images older than 7 days are pruned once per process. */
export const PASTED_IMAGE_TTL_MS = 7 * 24 * 60 * 60 * 1000

export const ATTACHMENT_IMAGE_MIME: Readonly<Record<string, string>> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
}

export const AI_ATTACHMENT_STRINGS = defineStrings({
  en: {
    dlgAddAttachment: 'Add Attachments',
    filterSupported: 'Supported Files',
    filterAll: 'All Files',
    errUnsupportedExt: '.{ext} files are not supported',
    errNotFile: 'not a file',
    errTooLarge: 'exceeds the {mb}MB limit',
    errImageTooLarge: 'image exceeds the {mb}MB limit',
    errUnreadable: 'cannot be read',
    errFileTooLarge: 'File exceeds the size limit',
    errParseFailed: 'Failed to parse file',
    errImageNoText: 'Image attachments have no text; the image is sent along with the user message',
    errNotImage: 'not a supported image type',
  },
  ko: {
    dlgAddAttachment: '첨부 파일 추가',
    filterSupported: '지원되는 파일',
    filterAll: '모든 파일',
    errUnsupportedExt: '.{ext} 형식은 지원되지 않습니다',
    errNotFile: '파일이 아닙니다',
    errTooLarge: '{mb}MB 제한을 초과했습니다',
    errImageTooLarge: '이미지가 {mb}MB 제한을 초과했습니다',
    errUnreadable: '읽을 수 없습니다',
    errFileTooLarge: '파일이 크기 제한을 초과했습니다',
    errParseFailed: '파일을 분석하지 못했습니다',
    errImageNoText:
      '이미지 첨부 파일은 텍스트를 제공하지 않으며, 이미지 형태로 사용자 메시지와 함께 전송되므로 이미지를 직접 확인하면 됩니다',
    errNotImage: '지원되지 않는 이미지 형식입니다',
  },
})

const tAttach = createI18n(AI_ATTACHMENT_STRINGS)
type AttachStringKey = keyof typeof AI_ATTACHMENT_STRINGS.en

export interface AttachmentMeta {
  path: string
  name: string
  ext: string
  sizeBytes: number
}

export interface AttachmentAddResult {
  accepted: AttachmentMeta[]
  rejected: string[]
}

export type AttachmentReadResult =
  | { ok: true; name: string; totalChars: number; offset: number; text: string }
  | { ok: false; error: string }

export type AttachmentImageResult =
  { ok: true; base64: string; mime: string } | { ok: false; error: string }

/**
 * Dependency-injected subset of `@seuoffice/file-parse`, keeping
 * `@seuoffice/electron-utils` free of WASM and document-engine dependencies.
 */
export interface AttachmentParser {
  readonly attachableExts: ReadonlySet<string>
  readonly attachableImageExts: ReadonlySet<string>
  readonly defaultMaxBytes: number
  readonly imageMaxBytes: number
  maxBytesForExt(ext: string): number
  diagramPictureExtOf?(filePath: string): string | null
  diagramPictureExtOfName?(filePath: string): string | null
  parseFileToText(filePath: string): Promise<{
    ok: boolean
    kind?: string
    text?: string | null
    damaged?: boolean
    error?: string
  }>
}

export interface AiAttachmentServiceOptions {
  readonly parser: AttachmentParser
  /** e.g. `() => app.getPath('temp')` */
  readonly tempDir: () => string
  /** e.g. `getUiLang` */
  readonly getLang: () => string
  /** Guard blocking reads on open dirty tabs; defaults to `assertFileSaved`. */
  readonly assertFileSaved?: (filePath: string) => Promise<void>
  readonly maxReadChars?: number
  readonly cacheLimit?: number
  /** Optional cap on number of paths accepted in one `collectAttachments` batch. */
  readonly maxBatchPaths?: number
  /** Optional cap on path string length. */
  readonly maxPathLength?: number
  /** Optional TTL for pasted images (defaults to 7 days). */
  readonly pastedImageTtlMs?: number
}

export interface AiAttachmentService {
  readonly parser: AttachmentParser
  dialogTitle(): string
  dialogFilters(): Array<{ name: string; extensions: string[] }>
  statAttachment(filePath: string): { meta?: AttachmentMeta; error?: string }
  collectAttachments(paths: readonly unknown[]): AttachmentAddResult
  savePastedImage(
    data: unknown,
    ext: unknown,
  ): { ok: true; path: string } | { ok: false; reason: 'too-large' | 'invalid' }
  addPastedImage(data: unknown, ext: unknown): AttachmentAddResult
  readAttachmentPage(
    filePath: unknown,
    offset: unknown,
    maxChars: unknown,
  ): Promise<AttachmentReadResult>
  readAttachmentImage(filePath: unknown): AttachmentImageResult
  clearTextCache(): void
}

function extOf(name: string): string {
  return name.includes('.') ? (name.split('.').pop()?.toLowerCase() ?? '') : ''
}

const REGISTERED_IPC_KEY = Symbol.for('seuoffice.ai-attachments-ipc-registered')
const PASTED_IMAGE_SEQ_KEY = Symbol.for('seuoffice.ai-attachments-pasted-seq')

function nextPastedImageSeq(): number {
  const g = globalThis as Record<symbol, number | undefined>
  const next = (g[PASTED_IMAGE_SEQ_KEY] ?? 0) + 1
  g[PASTED_IMAGE_SEQ_KEY] = next
  return next
}

function registeredIpcKeys(): Set<string> {
  const g = globalThis as Record<symbol, Set<string> | undefined>
  let set = g[REGISTERED_IPC_KEY]
  if (!set) {
    set = new Set<string>()
    g[REGISTERED_IPC_KEY] = set
  }
  return set
}

export function createAiAttachmentService(
  options: AiAttachmentServiceOptions,
): AiAttachmentService {
  const { parser } = options
  const maxReadChars = options.maxReadChars ?? ATTACHMENT_READ_MAX_CHARS
  const cacheLimit = options.cacheLimit ?? ATTACHMENT_TEXT_CACHE_LIMIT
  const pastedTtlMs = options.pastedImageTtlMs ?? PASTED_IMAGE_TTL_MS
  const checkSaved = options.assertFileSaved ?? assertFileSaved
  const imageMaxMb = Math.max(1, Math.round(parser.imageMaxBytes / 1024 / 1024))

  const tm = (key: AttachStringKey, vars?: Record<string, string | number>): string =>
    tAttach(normalizeLang(options.getLang()), key, vars)

  let pastedDirPruned = false
  const textCache = new Map<string, { stamp: string; text: string }>()

  function prunePastedImages(dir: string): void {
    if (pastedDirPruned) return
    pastedDirPruned = true
    const cutoff = Date.now() - pastedTtlMs
    try {
      for (const name of readdirSync(dir)) {
        const fullPath = join(dir, name)
        try {
          if (statSync(fullPath).mtimeMs < cutoff) unlinkSync(fullPath)
        } catch {
          // Another tab or process may have removed it already.
        }
      }
    } catch {
      // Directory may not exist yet.
    }
  }

  function statAttachment(filePath: string): { meta?: AttachmentMeta; error?: string } {
    if (options.maxPathLength !== undefined && filePath.length > options.maxPathLength) {
      return { error: `${basename(filePath)}: ${tm('errUnreadable')}` }
    }
    const name = basename(filePath)
    const ext = parser.diagramPictureExtOf?.(filePath) ?? extOf(name)
    if (!parser.attachableExts.has(ext)) {
      return { error: `${name}: ${tm('errUnsupportedExt', { ext })}` }
    }
    try {
      const info = statSync(filePath)
      if (!info.isFile()) return { error: `${name}: ${tm('errNotFile')}` }
      if (!parser.attachableImageExts.has(ext) && info.size > parser.maxBytesForExt(ext)) {
        const mb = Math.max(1, Math.round(parser.maxBytesForExt(ext) / 1024 / 1024))
        return { error: `${name}: ${tm('errTooLarge', { mb })}` }
      }
      if (parser.attachableImageExts.has(ext) && info.size > parser.imageMaxBytes) {
        return { error: `${name}: ${tm('errImageTooLarge', { mb: imageMaxMb })}` }
      }
      return { meta: { path: filePath, name, ext, sizeBytes: info.size } }
    } catch {
      return { error: `${name}: ${tm('errUnreadable')}` }
    }
  }

  function collectAttachments(paths: readonly unknown[]): AttachmentAddResult {
    const accepted: AttachmentMeta[] = []
    const rejected: string[] = []
    const limit =
      options.maxBatchPaths !== undefined
        ? Math.min(paths.length, options.maxBatchPaths)
        : paths.length
    for (let i = 0; i < limit; i++) {
      const path = paths[i]
      if (typeof path !== 'string' || path === '') continue
      const { meta, error } = statAttachment(path)
      if (meta) accepted.push(meta)
      else if (error) rejected.push(error)
    }
    return { accepted, rejected }
  }

  function savePastedImage(
    data: unknown,
    ext: unknown,
  ): { ok: true; path: string } | { ok: false; reason: 'too-large' | 'invalid' } {
    const cleanExt = typeof ext === 'string' ? ext.toLowerCase() : ''
    if (!parser.attachableImageExts.has(cleanExt)) return { ok: false, reason: 'invalid' }
    const bytes =
      data instanceof ArrayBuffer
        ? Buffer.from(data)
        : ArrayBuffer.isView(data)
          ? Buffer.from(data.buffer, data.byteOffset, data.byteLength)
          : null
    if (!bytes || bytes.byteLength === 0) return { ok: false, reason: 'invalid' }
    // Enforce the image limit BEFORE touching disk so oversized pastes never land in temp.
    if (bytes.byteLength > parser.imageMaxBytes) return { ok: false, reason: 'too-large' }
    const dir = join(options.tempDir(), PASTED_IMAGE_DIR_NAME)
    mkdirSync(dir, { recursive: true })
    prunePastedImages(dir)
    const stamp = new Date().toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', '-')
    const target = join(dir, `pasted-${stamp}-${nextPastedImageSeq()}.${cleanExt}`)
    writeFileSync(target, bytes)
    return { ok: true, path: target }
  }

  function addPastedImage(data: unknown, ext: unknown): AttachmentAddResult {
    const saved = savePastedImage(data, ext)
    if (!saved.ok) {
      return {
        accepted: [],
        rejected: [
          saved.reason === 'too-large'
            ? tm('errImageTooLarge', { mb: imageMaxMb })
            : tm('errNotImage'),
        ],
      }
    }
    return collectAttachments([saved.path])
  }

  async function attachmentText(filePath: string): Promise<string> {
    // Check unsaved changes BEFORE consulting the cache: a redaction mark only hits disk on save.
    await checkSaved(filePath)
    const info = statSync(filePath)
    const stamp = `${info.mtimeMs}:${info.size}`
    const cached = textCache.get(filePath)
    if (cached && cached.stamp === stamp) {
      // Refresh LRU position.
      textCache.delete(filePath)
      textCache.set(filePath, cached)
      return cached.text
    }
    const capExt = parser.diagramPictureExtOfName?.(filePath) ?? extname(filePath)
    if (info.size > parser.maxBytesForExt(capExt)) throw new Error(tm('errFileTooLarge'))
    const parsed = await parser.parseFileToText(filePath)
    if (!parsed.ok || parsed.kind !== 'text' || parsed.text == null) {
      throw new Error((!parsed.damaged && parsed.error) || tm('errParseFailed'))
    }
    textCache.set(filePath, { stamp, text: parsed.text })
    while (textCache.size > cacheLimit) {
      const oldest = textCache.keys().next().value
      if (oldest === undefined) break
      textCache.delete(oldest)
    }
    return parsed.text
  }

  async function readAttachmentPage(
    filePath: unknown,
    offset: unknown,
    maxChars: unknown,
  ): Promise<AttachmentReadResult> {
    if (
      typeof filePath !== 'string' ||
      filePath === '' ||
      (options.maxPathLength !== undefined && filePath.length > options.maxPathLength)
    ) {
      return { ok: false, error: tm('errUnreadable') }
    }
    const name = basename(filePath)
    const ext = parser.diagramPictureExtOf?.(filePath) ?? extOf(name)
    if (!parser.attachableExts.has(ext)) {
      return { ok: false, error: tm('errUnsupportedExt', { ext }) }
    }
    if (parser.attachableImageExts.has(ext)) return { ok: false, error: tm('errImageNoText') }
    try {
      const text = await attachmentText(filePath)
      const start = Math.max(0, Math.floor(Number(offset)) || 0)
      const size = Math.min(Math.max(1, Math.floor(Number(maxChars)) || 1), maxReadChars)
      return {
        ok: true,
        name,
        totalChars: text.length,
        offset: start,
        text: text.slice(start, start + size),
      }
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) }
    }
  }

  function readAttachmentImage(filePath: unknown): AttachmentImageResult {
    const path = typeof filePath === 'string' ? filePath : ''
    if (!path || (options.maxPathLength !== undefined && path.length > options.maxPathLength)) {
      return { ok: false, error: `${basename(path)}: ${tm('errNotImage')}` }
    }
    const name = basename(path)
    const mime = ATTACHMENT_IMAGE_MIME[extOf(name)]
    if (!mime) return { ok: false, error: `${name}: ${tm('errNotImage')}` }
    try {
      const info = statSync(path)
      if (info.size > parser.imageMaxBytes) {
        return { ok: false, error: `${name}: ${tm('errImageTooLarge', { mb: imageMaxMb })}` }
      }
      return { ok: true, base64: readFileSync(path).toString('base64'), mime }
    } catch {
      return { ok: false, error: `${name}: ${tm('errUnreadable')}` }
    }
  }

  return {
    parser,
    dialogTitle: () => tm('dlgAddAttachment'),
    dialogFilters: () => [
      { name: tm('filterSupported'), extensions: [...parser.attachableExts] },
      { name: tm('filterAll'), extensions: ['*'] },
    ],
    statAttachment,
    collectAttachments,
    savePastedImage,
    addPastedImage,
    readAttachmentPage,
    readAttachmentImage,
    clearTextCache: () => {
      textCache.clear()
    },
  }
}

export interface AiAttachmentChannels {
  readonly filesPick: string
  readonly filesAdd: string
  readonly filesAddPastedImage: string
  readonly filesRead: string
  readonly filesReadImage: string
}

export interface AiAttachmentIpcMainLike {
  handle(
    channel: string,
    listener: (event: { sender: unknown }, ...args: unknown[]) => unknown,
  ): void
}

export interface RegisterAiAttachmentIpcOptions {
  readonly ipcMain: AiAttachmentIpcMainLike
  readonly dialog: Dialog
  readonly getParentWindow: (sender: unknown) => BrowserWindow | undefined
  readonly channels: AiAttachmentChannels
  readonly service: AiAttachmentService
  /** Optional per-call guard (e.g. verifying the sender owns an active editor session). */
  readonly beforeHandle?: (event: { sender: unknown }, channel: keyof AiAttachmentChannels) => void
  /** Optional custom open-dialog wrapper; defaults to `showOpenDialogWithMemory`. */
  readonly showOpenDialog?: (
    dialog: Dialog,
    parent: BrowserWindow | undefined,
    options: OpenDialogOptions,
  ) => Promise<OpenDialogReturnValue>
  /** Optional process-wide idempotency key so duplicate registrations become no-ops. */
  readonly onceKey?: string
}

export function registerAiAttachmentIpc(options: RegisterAiAttachmentIpcOptions): void {
  if (options.onceKey) {
    const keys = registeredIpcKeys()
    if (keys.has(options.onceKey)) return
    keys.add(options.onceKey)
  }

  const { ipcMain, dialog, getParentWindow, channels, service, beforeHandle } = options
  const openDialog = options.showOpenDialog ?? showOpenDialogWithMemory

  ipcMain.handle(channels.filesPick, async (event): Promise<AttachmentAddResult | null> => {
    beforeHandle?.(event, 'filesPick')
    const parent = getParentWindow(event.sender)
    const picked = await openDialog(dialog, parent, {
      title: service.dialogTitle(),
      filters: service.dialogFilters(),
      properties: ['openFile', 'multiSelections'],
    })
    if (picked.canceled || picked.filePaths.length === 0) return null
    return service.collectAttachments(picked.filePaths)
  })

  ipcMain.handle(channels.filesAdd, (event, paths: unknown) => {
    beforeHandle?.(event, 'filesAdd')
    return service.collectAttachments(Array.isArray(paths) ? paths : [])
  })

  ipcMain.handle(channels.filesAddPastedImage, (event, data: unknown, ext: unknown) => {
    beforeHandle?.(event, 'filesAddPastedImage')
    return service.addPastedImage(data, ext)
  })

  ipcMain.handle(
    channels.filesRead,
    (event, filePath: unknown, offset: unknown, maxChars: unknown) => {
      beforeHandle?.(event, 'filesRead')
      return service.readAttachmentPage(filePath, offset, maxChars)
    },
  )

  ipcMain.handle(channels.filesReadImage, (event, filePath: unknown) => {
    beforeHandle?.(event, 'filesReadImage')
    return service.readAttachmentImage(filePath)
  })
}
