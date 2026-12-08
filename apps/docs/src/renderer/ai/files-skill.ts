import {
  createFilesSkill as createSharedFilesSkill,
  formatAttachmentList,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

export function createFilesSkill(getAttachments: () => AttachmentMeta[]): AgentSkill {
  const skill = createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.desktop.readAttachment(path, offset, maxChars),
    folderLabel: attachmentFolderLabel,
    imageAttachmentOutput: (att) =>
      `${att.name} is an image attachment already sent with the user message; inspect it visually without reading text.`,
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumRead', { name }),
      readSuccess: (name) => t('aiSumReadAttachmentName', { name }),
    },
  })
  return {
    ...skill,
    buildContext: () =>
      formatAttachmentList(getAttachments(), attachmentFolderLabel).replace(
        /^\[(\d+)\] (.+) \| ([A-Z0-9]+) \| (.+)$/gm,
        (_, i: string, name: string, ext: string, size: string) =>
          `${i} | ${name} | .${ext.toLowerCase()} | ${size}`,
      ),
  }
}
