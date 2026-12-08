import { createFilesSkill as createSharedFilesSkill, type AgentSkill } from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

export function createFilesSkill(getAttachments: () => AttachmentMeta[]): AgentSkill {
  return createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.desktop.readAttachment(path, offset, maxChars),
    folderLabel: attachmentFolderLabel,
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumRead', { name }),
      readSuccess: (name) => t('aiSumReadAttachmentName', { name }),
    },
  })
}
