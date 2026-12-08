/**
 * The AI panel's attachments on the main-process side. The attachment contract (accepted kinds and sizes, text
 * read only through `parseFileToText`, no read of a file with unsaved changes,
 * at most 48,000 characters per read) is the shared one in
 * `@seuoffice/electron-utils/ai-attachments`.
 *
 * The channels are this editor's own (`epub:`); the shared `ai:*` and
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
import { EPUB_CHANNELS } from '../shared/ipc'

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

/** Registers the attachment channels. Called once, with the editor's other channels. */
export function registerEpubAiIpc(): void {
  registerAiAttachmentIpc({
    ipcMain,
    dialog,
    getParentWindow: (sender) =>
      BrowserWindow.fromWebContents(sender as WebContents) ??
      BrowserWindow.getFocusedWindow() ??
      undefined,
    channels: EPUB_CHANNELS,
    service: attachments,
  })
}
