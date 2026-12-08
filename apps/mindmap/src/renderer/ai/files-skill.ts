import {
  ATTACHMENT_READ_CHUNK_CHARS,
  createFilesSkill as createSharedFilesSkill,
  formatAttachmentList,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/ipc'
import { t } from '../i18n/locale'

/** How many characters one read_attachment call reads; the same page size in every editor. */
export const READ_CHUNK_CHARS = ATTACHMENT_READ_CHUNK_CHARS

export function createFilesSkill(getAttachments: () => AttachmentMeta[]): AgentSkill {
  const skill = createSharedFilesSkill({
    getAttachments,
    readAttachment: (path, offset, maxChars) =>
      window.mindmapApi.readAttachment(path, offset, maxChars),
    folderLabel: attachmentFolderLabel,
    promptNotes: ['- An attached mind map (.xmind) reads as its outline text.'],
    labels: {
      invalidIndex: () => t('aiSumReadAttachment'),
      imageAttachment: (name) => t('aiSumImageAttachment', { name }),
      readFailed: (name) => t('aiSumReadAttachmentName', { name }),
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
