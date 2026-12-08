import {
  createFilesSkill as createSharedFilesSkill,
  formatKbSize,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

const ATTACHMENT_IMAGE_NOTE =
  '- To place an attached image INTO the page, reference it as attachment://<file name> in apply_ops (set_attr src, an <img> in insert_html, or a CSS url()); the app swaps in the real file. Never type base64 or data: URLs into tool arguments and never ask the user to paste base64 — ask for the image file as an attachment instead.'

function attachmentListLines(list: readonly AttachmentMeta[]): string[] {
  const nameCounts = new Map<string, number>()
  for (const a of list) {
    const key = a.name.normalize('NFC').toLocaleLowerCase()
    nameCounts.set(key, (nameCounts.get(key) ?? 0) + 1)
  }
  return list.map((a, i) => {
    const shared = (nameCounts.get(a.name.normalize('NFC').toLocaleLowerCase()) ?? 0) > 1
    const folder = shared ? attachmentFolderLabel(a.path) : ''
    const name = folder ? `${a.name} (folder: ${folder})` : a.name
    return `${i} | ${name} | .${a.ext} | ${formatKbSize(a.sizeBytes)}`
  })
}

export function createFilesSkill(getAttachments: () => AttachmentMeta[]): AgentSkill {
  const shared = createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.htmlApi.readAttachment(path, offset, maxChars),
    folderLabel: attachmentFolderLabel,
    promptNotes: [ATTACHMENT_IMAGE_NOTE],
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumReadAttachmentName', { name }),
      readSuccess: (name) => t('aiSumReadAttachmentName', { name }),
    },
  })
  return {
    ...shared,
    buildContext: () => {
      const list = getAttachments()
      if (list.length === 0) return ''
      return `Attachment list (index | file name | type | size):\n${attachmentListLines(list).join('\n')}`
    },
  }
}
