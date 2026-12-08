import {
  ATTACHMENT_READ_CHUNK_CHARS,
  createToolSkill,
  defineTool,
  formatKbSize,
  param,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { attachmentFolderLabel } from '@seuoffice/ui'
import { ATTACHMENT_IMAGE_EXTS, type AttachmentMeta } from '../../shared/desktop-api'
import { t } from '../i18n/locale'

const FILES_SYSTEM_PROMPT = `## Attachments
The user may attach local files to the conversation (see the "attachment list" in each turn's context).
- When the user's request involves attachment content, read it with read_attachment first, then answer or generate; never guess the content from the file name.
- Long files are read in pages: the result reports the total character count and the current range; to continue, set offset to the previous chunk's end position.
- Image attachments (png/jpg/gif/webp) are already sent as images with the user message — just look at them; read_attachment is only for text-like attachments.
- Do not call read_attachment when there are no attachments or they are unrelated to the request.`

function attachmentListLines(list: readonly AttachmentMeta[]): string[] {
  const counts = new Map<string, number>()
  for (const a of list) {
    const key = a.name.normalize('NFC').toLocaleLowerCase()
    counts.set(key, (counts.get(key) ?? 0) + 1)
  }
  return list.map((a, i) => {
    const folder =
      (counts.get(a.name.normalize('NFC').toLocaleLowerCase()) ?? 0) > 1
        ? attachmentFolderLabel(a.path)
        : ''
    const name = folder ? `${a.name} (folder: ${folder})` : a.name
    return `${i} | ${name} | .${a.ext} | ${formatKbSize(a.sizeBytes)}`
  })
}

export function createFilesSkill(getAttachments: () => readonly AttachmentMeta[]): AgentSkill {
  const readTool = defineTool({
    name: 'read_attachment',
    description:
      "Read an attachment's text content (parsed locally). Long files are paged: read offset=0 first, then decide whether to continue based on the returned total character count.",
    params: {
      index: param.integer({
        description: 'Attachment index (0-based, see the attachment list)',
      }),
      offset: param.integer({
        optional: true,
        description: 'Starting character position, default 0',
      }),
    },
    summary: () => t('aiToolReadAttachment'),
    async execute(args, ctx) {
      const att = getAttachments()[args.index]
      if (!att) return ctx.fail('Invalid attachment index (see the attachment list)')
      if (ATTACHMENT_IMAGE_EXTS.has(att.ext)) {
        return ctx.ok(
          `${att.name} is an image attachment, already sent as an image with the user message — just look at the image in the message; no text to read.`,
          { mutated: false, summary: t('aiToolImageAttachment', { name: att.name }) },
        )
      }
      const offset = Math.max(0, args.offset ?? 0)
      const result = await window.desktopApi.readAttachment(
        att.path,
        offset,
        ATTACHMENT_READ_CHUNK_CHARS,
      )
      if (!result.ok) {
        return ctx.fail(result.error ?? 'Read failed', t('aiToolReadFile', { name: att.name }))
      }
      const end = (result.offset ?? 0) + (result.text?.length ?? 0)
      const tail =
        end < (result.totalChars ?? 0)
          ? ` (not finished; continue with offset=${end})`
          : ' (end of file)'
      const header = `File ${att.name}, total characters ${result.totalChars}, this chunk ${result.offset}-${end}${tail}`
      return ctx.ok(`${header}\n---\n${result.text ?? ''}`, {
        mutated: false,
        summary: t('aiToolReadAttachmentOf', { name: att.name }),
      })
    },
  })

  return createToolSkill({
    id: 'files',
    systemPrompt: FILES_SYSTEM_PROMPT,
    tools: [readTool],
    buildContext: () => {
      const list = getAttachments()
      return list.length === 0
        ? ''
        : `Attachment list (index | file name | type | size):\n${attachmentListLines(list).join('\n')}`
    },
  })
}
