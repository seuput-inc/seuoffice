/**
 * The AI panel's attachments and the untitled diagram's provisional name, on the
 * main-process side. The attachment contract (accepted kinds and sizes, text
 * read only through `parseFileToText`, no read of a file with unsaved changes,
 * at most 48,000 characters per read) is the shared one in
 * `@seuoffice/electron-utils/ai-attachments`. A diagram (`.drawio`, a draw.io picture
 * holding its diagram) is read as its table.
 *
 * The channels are this editor's own (`diagram:`); the shared `ai:*` and
 * subscription channels belong to the docs main and are never registered here.
 */
import { BrowserWindow, app, dialog, ipcMain } from 'electron'
import type { WebContents } from 'electron'
import {
  createAiAttachmentService,
  registerAiAttachmentIpc,
} from '@seuoffice/electron-utils/ai-attachments'
import {
  parseFileToText,
  ATTACHABLE_EXTS,
  ATTACHABLE_IMAGE_EXTS,
  ATTACHABLE_MAX_BYTES,
  attachableMaxBytes,
  ATTACHABLE_IMAGE_MAX_BYTES,
  diagramPictureExtOf,
  diagramPictureExtOfName,
} from '@seuoffice/file-parse'
import { getUiLang } from '@seuoffice/i18n'
import { DIAGRAM_CHANNELS } from '../shared/ipc'

const attachments = createAiAttachmentService({
  parser: {
    attachableExts: ATTACHABLE_EXTS,
    attachableImageExts: ATTACHABLE_IMAGE_EXTS,
    defaultMaxBytes: ATTACHABLE_MAX_BYTES,
    imageMaxBytes: ATTACHABLE_IMAGE_MAX_BYTES,
    maxBytesForExt: attachableMaxBytes,
    diagramPictureExtOf,
    diagramPictureExtOfName,
    parseFileToText: (path) => parseFileToText(path),
  },
  tempDir: () => app.getPath('temp'),
  getLang: getUiLang,
})

/** An untitled diagram got a provisional name from the user's first AI request: the shell titles its tab. */
let provisionalTitleHook: ((wc: WebContents, title: string) => void) | null = null

export function setDiagramProvisionalTitleHook(
  hook: ((wc: WebContents, title: string) => void) | null,
): void {
  provisionalTitleHook = hook
}

export interface DiagramAiIpcOptions {
  /** whether the view already has a file of its own (then its tab keeps the file's name) */
  hasFile(webContentsId: number): boolean
}

let aiIpcRegistered = false

/**
 * Registers the attachment channels and the provisional name. The editor's
 * own channel registration (`createDiagramView`) calls it; a second call does
 * nothing, so a name is never registered twice.
 */
export function registerDiagramAiIpc(options: DiagramAiIpcOptions): void {
  if (aiIpcRegistered) return
  aiIpcRegistered = true
  registerAiAttachmentIpc({
    ipcMain,
    dialog,
    getParentWindow: (sender) =>
      BrowserWindow.fromWebContents(sender as WebContents) ??
      BrowserWindow.getFocusedWindow() ??
      undefined,
    channels: DIAGRAM_CHANNELS,
    service: attachments,
  })

  ipcMain.on(DIAGRAM_CHANNELS.provisionalTitle, (e, title: unknown) => {
    if (typeof title !== 'string' || options.hasFile(e.sender.id)) return
    const clean = title.replace(/\s+/g, ' ').trim().slice(0, 80)
    if (clean) provisionalTitleHook?.(e.sender, clean)
  })
}
