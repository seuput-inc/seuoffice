import { describe, expect, it, vi } from 'vitest'
import {
  READ_ATTACHMENT_TOOL,
  attachmentFolderLabel,
  createFilesSkill,
  formatAttachmentList,
} from '../src/files-skill'

describe('files-skill', () => {
  it('disambiguates colliding attachment filenames by parent folder while hiding app temp parents', () => {
    expect(attachmentFolderLabel('/Users/a/project/report.pdf')).toBe('project')
    expect(attachmentFolderLabel('/tmp/seuoffice-drive-attach/report.pdf')).toBe('')
    expect(attachmentFolderLabel('C:\\report.pdf')).toBe('')

    const context = formatAttachmentList([
      { path: '/docs/q1/summary.docx', name: 'summary.docx', ext: 'docx', sizeBytes: 2048 },
      { path: '/docs/q2/summary.docx', name: 'summary.docx', ext: 'docx', sizeBytes: 4096 },
      { path: '/docs/pic.png', name: 'pic.png', ext: 'png', sizeBytes: 512 },
    ])
    expect(context).toContain('[0] summary.docx (folder: q1)')
    expect(context).toContain('[1] summary.docx (folder: q2)')
    expect(context).not.toContain('pic.png (folder:')
  })

  it('paginates text reads, invokes onTextRead, and handles image attachments and out-of-range indices', async () => {
    const onTextRead = vi.fn()
    const skill = createFilesSkill({
      getAttachments: () => [
        { path: '/a/spec.txt', name: 'spec.txt', ext: 'txt', sizeBytes: 50000 },
        { path: '/a/hero.png', name: 'hero.png', ext: 'png', sizeBytes: 1024 },
      ],
      readAttachment: async (_path, offset) => ({
        ok: true,
        name: 'spec.txt',
        totalChars: 50000,
        offset,
        text: 'x'.repeat(50),
      }),
      onTextRead,
      promptNotes: ['- Extra note for slides.'],
    })

    expect(skill.systemPrompt).toContain('Extra note for slides.')
    expect(skill.tools.map((t) => t.name)).toEqual([READ_ATTACHMENT_TOOL])

    const res = await skill.executeTool({
      id: '1',
      name: READ_ATTACHMENT_TOOL,
      input: { index: 0, offset: 0 },
    })
    expect(res.isError).toBeUndefined()
    expect(res.output).toContain('total characters 50000')
    expect(res.output).toContain('offset=50')
    expect(onTextRead).toHaveBeenCalledWith('/a/spec.txt')

    const img = await skill.executeTool({
      id: '2',
      name: READ_ATTACHMENT_TOOL,
      input: { index: 1 },
    })
    expect(img.isError).toBeUndefined()
    expect(img.output).toContain('hero.png')

    const oob = await skill.executeTool({
      id: '3',
      name: READ_ATTACHMENT_TOOL,
      input: { index: 9 },
    })
    expect(oob.isError).toBe(true)
  })
})
