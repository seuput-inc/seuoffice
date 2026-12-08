/**
 * Chat-attachment AgentSkill for Slides — delegates tool definition & execution
 * to `@seuoffice/agent-core/files-skill` while keeping Slides' attachment list
 * context format and image placement hint.
 */
import type { AgentSkill } from '@seuoffice/agent-core'
import { createFilesSkill as createSharedFilesSkill } from '@seuoffice/agent-core/files-skill'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

const formatSize = (bytes: number): string =>
  bytes < 1024
    ? `${bytes}B`
    : bytes < 1024 * 1024
      ? `${Math.round(bytes / 1024)}KB`
      : `${(bytes / 1024 / 1024).toFixed(1)}MB`

function formatSlidesAttachmentList(list: readonly AttachmentMeta[]): string {
  if (list.length === 0) return ''
  const counts = new Map<string, number>()
  for (const a of list) {
    const key = a.name.normalize('NFC').toLocaleLowerCase()
    counts.set(key, (counts.get(key) ?? 0) + 1)
  }
  const lines = list.map((a, i) => {
    const shared = (counts.get(a.name.normalize('NFC').toLocaleLowerCase()) ?? 0) > 1
    const folder = shared ? attachmentFolderLabel(a.path) : ''
    const name = folder ? `${a.name} (folder: ${folder})` : a.name
    return `${i} | ${name} | .${a.ext} | ${formatSize(a.sizeBytes)}`
  })
  return `Attachment list (index | file name | type | size):\n${lines.join('\n')}`
}

export function createFilesSkill(
  getAttachments: () => AttachmentMeta[],
  /** Called on each successful text read — lets the deck generator gate on unread attachments */
  onTextRead?: (path: string) => void,
): AgentSkill {
  const base = createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.desktop.readAttachment(path, offset, maxChars),
    ...(onTextRead ? { onTextRead } : {}),
    promptNotes: [
      '- To PLACE an attached image on a slide, call insert_web_image (or replace_image) with url=attachment://<file name> so the original file is embedded as-is — never recreate it with generate_image.',
    ],
    imageAttachmentOutput: (att) =>
      `${att.name} is an image attachment already sent as an image with the user message; just view the image in the message, no text reading needed. To place it on a slide, use insert_web_image (or replace_image) with url=attachment://${att.name} — the original file is embedded as-is.`,
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumReadAttachmentName', { name }),
      readSuccess: (name) => t('aiSumReadAttachmentName', { name }),
    },
  })
  return {
    ...base,
    buildContext: () => formatSlidesAttachmentList(getAttachments()),
  }
}
