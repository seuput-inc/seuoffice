/**
 * The AI panel's attachments and the untitled map's provisional name, on the
 * main-process side. The attachment contract (accepted kinds and sizes, text
 * read only through `parseFileToText`, no read of a file with unsaved changes,
 * at most 48,000 characters per read) is the shared one in
 * `@seuoffice/electron-utils/ai-attachments`. A mind map (`.xmind`) is read as
 * its outline.
 *
 * The channels are this editor's own (`mindmap:`); the shared `ai:*` and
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
import { MINDMAP_CHANNELS } from '../shared/ipc'

/** What an attachment may be: text, office and PDF files read as text, mind maps as their outline, and pictures. */
export const ATTACHMENT_EXTS: ReadonlySet<string> = ATTACHABLE_EXTS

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

/** The files that may be attached, with a reason for each one that may not. */
export const collectAttachments = attachments.collectAttachments

/** An untitled map got a provisional name from the user's first AI request: the shell titles its tab. */
let provisionalTitleHook: ((wc: WebContents, title: string) => void) | null = null

export function setMindmapProvisionalTitleHook(
  hook: ((wc: WebContents, title: string) => void) | null,
): void {
  provisionalTitleHook = hook
}

export interface MindmapAiIpcOptions {
  /** whether the view already has a file of its own (then its tab keeps the file's name) */
  hasFile(webContentsId: number): boolean
}

/** Registers the attachment channels and the provisional name. Called once, with the editor's other channels. */
export function registerMindmapAiIpc(options: MindmapAiIpcOptions): void {
  registerAiAttachmentIpc({
    ipcMain,
    dialog,
    getParentWindow: (sender) =>
      BrowserWindow.fromWebContents(sender as WebContents) ??
      BrowserWindow.getFocusedWindow() ??
      undefined,
    channels: MINDMAP_CHANNELS,
    service: attachments,
  })

  ipcMain.on(MINDMAP_CHANNELS.provisionalTitle, (e, title: unknown) => {
    if (typeof title !== 'string' || options.hasFile(e.sender.id)) return
    const clean = title.replace(/\s+/g, ' ').trim().slice(0, 80)
    if (clean) provisionalTitleHook?.(e.sender, clean)
  })
}
