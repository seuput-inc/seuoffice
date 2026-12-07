import { existsSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  PASTED_IMAGE_DIR_NAME,
  createAiAttachmentService,
  registerAiAttachmentIpc,
  type AttachmentParser,
} from '../src/ai-attachments'

const tempDirs: string[] = []

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'seuoffice-attach-'))
  tempDirs.push(dir)
  return dir
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true })
  }
})

function makeParser(overrides?: Partial<AttachmentParser>): AttachmentParser {
  return {
    attachableExts: new Set(['txt', 'md', 'png', 'jpg']),
    attachableImageExts: new Set(['png', 'jpg']),
    defaultMaxBytes: 1024,
    imageMaxBytes: 64,
    maxBytesForExt: () => 1024,
    parseFileToText: async (filePath) => ({
      ok: true,
      kind: 'text',
      text: `parsed:${filePath}:0123456789`,
    }),
    ...overrides,
  }
}

describe('createAiAttachmentService', () => {
  it('validates extensions, file sizes, and enforces pre-write pasted image limit', () => {
    const dir = makeTempDir()
    const okTxt = join(dir, 'notes.txt')
    const badExt = join(dir, 'run.exe')
    const bigTxt = join(dir, 'huge.txt')
    writeFileSync(okTxt, 'hello')
    writeFileSync(badExt, 'bin')
    writeFileSync(bigTxt, 'x'.repeat(2048))

    const service = createAiAttachmentService({
      parser: makeParser(),
      tempDir: () => dir,
      getLang: () => 'en',
      assertFileSaved: async () => {},
    })

    const collected = service.collectAttachments([okTxt, badExt, bigTxt, ''])
    expect(collected.accepted.map((a) => a.name)).toEqual(['notes.txt'])
    expect(collected.rejected).toHaveLength(2)

    // Oversized pasted image is rejected BEFORE touching disk
    const oversized = service.addPastedImage(new Uint8Array(128), 'png')
    expect(oversized.accepted).toHaveLength(0)
    expect(oversized.rejected[0]).toMatch(/exceeds/)
    expect(existsSync(join(dir, PASTED_IMAGE_DIR_NAME))).toBe(false)

    // Valid pasted image is written and accepted
    const pasted = service.addPastedImage(new Uint8Array([1, 2, 3, 4]), 'png')
    expect(pasted.accepted).toHaveLength(1)
    expect(pasted.accepted[0]!.ext).toBe('png')
    expect(existsSync(pasted.accepted[0]!.path)).toBe(true)

    const img = service.readAttachmentImage(pasted.accepted[0]!.path)
    expect(img).toEqual({
      ok: true,
      mime: 'image/png',
      base64: Buffer.from([1, 2, 3, 4]).toString('base64'),
    })
  })

  it('prunes expired pasted images, paginates text with LRU cache, and enforces unsaved guard', async () => {
    const dir = makeTempDir()
    const txt = join(dir, 'story.txt')
    writeFileSync(txt, 'body')

    let parseCalls = 0
    let unsaved = false
    const service = createAiAttachmentService({
      parser: makeParser({
        parseFileToText: async () => {
          parseCalls++
          return { ok: true, kind: 'text', text: 'ABCDEFGHIJ' }
        },
      }),
      tempDir: () => dir,
      getLang: () => 'ko',
      assertFileSaved: async () => {
        if (unsaved) throw new Error('unsaved changes')
      },
      maxReadChars: 4,
    })

    const page1 = await service.readAttachmentPage(txt, 0, 10)
    expect(page1).toEqual({
      ok: true,
      name: 'story.txt',
      totalChars: 10,
      offset: 0,
      text: 'ABCD',
    })

    // Second read hits cache
    const page2 = await service.readAttachmentPage(txt, 4, 4)
    expect(page2).toEqual({
      ok: true,
      name: 'story.txt',
      totalChars: 10,
      offset: 4,
      text: 'EFGH',
    })
    expect(parseCalls).toBe(1)

    // Unsaved guard runs BEFORE cache lookup
    unsaved = true
    const blocked = await service.readAttachmentPage(txt, 0, 4)
    expect(blocked).toEqual({ ok: false, error: 'unsaved changes' })

    // Verify expired pasted image pruning
    const first = service.addPastedImage(new Uint8Array([1, 2]), 'png')
    const oldTime = new Date(Date.now() - 10 * 24 * 60 * 60 * 1000)
    utimesSync(first.accepted[0]!.path, oldTime, oldTime)
    const service2 = createAiAttachmentService({
      parser: makeParser(),
      tempDir: () => dir,
      getLang: () => 'en',
      assertFileSaved: async () => {},
    })
    service2.addPastedImage(new Uint8Array([3, 4]), 'png')
    expect(existsSync(first.accepted[0]!.path)).toBe(false)
  })

  it('registers all 5 IPC handlers once when onceKey is supplied', async () => {
    const dir = makeTempDir()
    const txt = join(dir, 'a.txt')
    writeFileSync(txt, 'hi')

    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const ipcMain = {
      handle: vi.fn((ch: string, fn: (...args: unknown[]) => unknown) => {
        handlers.set(ch, fn)
      }),
    }
    const service = createAiAttachmentService({
      parser: makeParser(),
      tempDir: () => dir,
      getLang: () => 'en',
      assertFileSaved: async () => {},
    })
    const channels = {
      filesPick: 'test:pick',
      filesAdd: 'test:add',
      filesAddPastedImage: 'test:paste',
      filesRead: 'test:read',
      filesReadImage: 'test:read-img',
    }
    const onceKey = `test-once-${Date.now()}-${Math.random()}`

    const opts = {
      ipcMain,
      dialog: {} as any,
      getParentWindow: () => undefined,
      channels,
      service,
      showOpenDialog: vi.fn(async () => ({ canceled: false, filePaths: [txt] })),
      onceKey,
    }
    registerAiAttachmentIpc(opts)
    registerAiAttachmentIpc(opts)

    expect(ipcMain.handle).toHaveBeenCalledTimes(5)
    const picked = await handlers.get('test:pick')!({ sender: {} })
    expect((picked as { accepted: unknown[] }).accepted).toHaveLength(1)
  })
})
