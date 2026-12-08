/**
 * Chat attachment IPC of the HWP main process: local files the user hands to the
 * AI panel are validated and read here through the shared attachment service
 * (`@seuoffice/electron-utils/ai-attachments`, the same chain as the other
 * editors). The channels carry the hwp: prefix because the shell already
 * registers the global files:* channels through docs.
 */
import { app, BrowserWindow, dialog, ipcMain } from 'electron'
import type { WebContents } from 'electron'
import { readFileSync, statSync } from 'node:fs'
import { basename } from 'node:path'
import { assertFileSaved } from '@seuoffice/electron-utils'
import {
  createAiAttachmentService,
  registerAiAttachmentIpc,
} from '@seuoffice/electron-utils/ai-attachments'
import {
  checkedHwpBytes,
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
import type { AttachmentDocumentResult } from '../shared/ipc'
import { HWP_CHANNELS } from '../shared/ipc'
import { tm } from './dialog-strings'

const attachments = createAiAttachmentService({
  parser: {
    attachableExts: ATTACHABLE_EXTS,
    attachableImageExts: ATTACHABLE_IMAGE_EXTS,
    defaultMaxBytes: ATTACHABLE_MAX_BYTES,
    imageMaxBytes: ATTACHABLE_IMAGE_MAX_BYTES,
    maxBytesForExt: attachableMaxBytes,
    // looked up per call, as before: some tests mock @seuoffice/file-parse without these
    diagramPictureExtOf: (path) => diagramPictureExtOf(path),
    diagramPictureExtOfName: (name) => diagramPictureExtOfName(name),
    parseFileToText: (path) => parseFileToText(path),
  },
  tempDir: () => app.getPath('temp'),
  getLang: getUiLang,
})

/** Register the hwp:files-* attachment channels (called from registerHwpIpc). */
export function registerHwpAttachmentIpc(): void {
  registerAiAttachmentIpc({
    ipcMain,
    dialog,
    getParentWindow: (sender) =>
      BrowserWindow.fromWebContents(sender as WebContents) ??
      BrowserWindow.getFocusedWindow() ??
      undefined,
    channels: HWP_CHANNELS,
    service: attachments,
  })

  // An attached HWP / HWPX whole, for the editor's engine to read its formatting (read_formatting):
  // the same saved-file, size and content checks as reading its text
  ipcMain.handle(
    HWP_CHANNELS.filesReadDocument,
    async (_e, filePath: string): Promise<AttachmentDocumentResult> => {
      const name = basename(filePath)
      const ext = name.split('.').pop()?.toLowerCase() ?? ''
      if (ext !== 'hwp' && ext !== 'hwpx') {
        // read back by the model, not shown: read_attachment reads the text of other files
        return {
          ok: false,
          error: `${name} is not an .hwp or .hwpx file: only those can be read for their formatting (read_attachment reads its text)`,
        }
      }
      try {
        await assertFileSaved(filePath)
        if (statSync(filePath).size > attachableMaxBytes(ext))
          throw new Error(tm('errFileTooLarge'))
        const bytes = await checkedHwpBytes(new Uint8Array(readFileSync(filePath)), ext)
        return { ok: true, base64: Buffer.from(bytes).toString('base64') }
      } catch (e) {
        return { ok: false, error: e instanceof Error ? e.message : String(e) }
      }
    },
  )
}
