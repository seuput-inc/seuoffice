import {
  ATTACHMENT_READ_CHUNK_CHARS,
  createFilesSkill as createSharedFilesSkill,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

/** How many characters one read_attachment call reads; the same page size in every editor. */
export const READ_CHUNK_CHARS = ATTACHMENT_READ_CHUNK_CHARS

export function createFilesSkill(getAttachments: () => AttachmentMeta[]): AgentSkill {
  return createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.diagramApi.readAttachment(path, offset, maxChars),
    folderLabel: attachmentFolderLabel,
    promptNotes: [
      '- An attached diagram (.drawio) reads as its table of shapes and edges; an attached mind map (.xmind) as its outline.',
    ],
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumReadAttachmentName', { name }),
      readSuccess: (name) => t('aiSumReadAttachmentName', { name }),
    },
  })
}
