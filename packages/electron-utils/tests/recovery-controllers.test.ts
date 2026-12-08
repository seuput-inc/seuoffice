import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createTextRecovery, type TextRecoveryWebContents } from '../src/recovery-text'
import { createBinaryViewRecovery } from '../src/recovery-view'
import type { RecoveryMessageBox } from '../src/recovery-prompt'

const tempDirs: string[] = []

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'seuoffice-rec-ctrl-'))
  tempDirs.push(dir)
  return dir
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true })
  }
})

function makeFakeContents(id: number): TextRecoveryWebContents & {
  sent: Array<{ channel: string; args: unknown[] }>
  crash(): void
  reloaded: number
} {
  let crashCb: (() => void) | null = null
  const sent: Array<{ channel: string; args: unknown[] }> = []
  const wc = {
    id,
    sent,
    reloaded: 0,
    isDestroyed: () => false,
    reload() {
      wc.reloaded++
    },
    send(channel: string, ...args: unknown[]) {
      sent.push({ channel, args })
    },
    once(event: 'render-process-gone', listener: () => void) {
      if (event === 'render-process-gone') crashCb = listener
    },
    crash() {
      crashCb?.()
    },
  }
  return wc
}

const restoreDialog: RecoveryMessageBox = {
  showMessageBox: vi.fn(async () => ({ response: 0, checkboxChecked: false })),
}

describe('createTextRecovery', () => {
  it('writes dirty copies, deduplicates unchanged text, and deletes on save', async () => {
    const userDataDir = makeTempDir()
    const filePath = join(userDataDir, 'doc.md')
    let dirty = true

    const recovery = createTextRecovery({
      kind: 'markdown',
      untitledExt: '.md',
      userDataDir: () => userDataDir,
      dialog: restoreDialog,
      parentOf: () => null,
      lang: () => 'en',
      savePath: () => filePath,
      openPath: () => filePath,
      isDirty: () => dirty,
      adoptFile: () => {},
      untitledFallbackTitle: () => 'Untitled',
      flushChannel: 'md:flush',
    })

    const wc = makeFakeContents(1)
    recovery.track(wc)

    expect(await recovery.writeCopy(wc, '# Draft 1')).toBe('written')
    expect(await recovery.writeCopy(wc, '# Draft 1')).toBe('unchanged')
    expect(await recovery.writeCopy(wc, '# Draft 2')).toBe('written')

    const before = recovery.identityOf(wc.id)
    expect(before).toEqual({ kind: 'markdown', filePath })

    dirty = false
    recovery.saved(wc.id, before)
    expect(await recovery.writeCopy(wc, '# Draft 3')).toBe('skipped')
  })

  it('preserves recovery copy on crash and restores via openFileWithDecision', async () => {
    const userDataDir = makeTempDir()
    const filePath = join(userDataDir, 'page.html')
    const adopted: string[] = []

    const recovery = createTextRecovery({
      kind: 'html',
      untitledExt: '.html',
      userDataDir: () => userDataDir,
      dialog: restoreDialog,
      parentOf: () => null,
      lang: () => 'en',
      savePath: () => filePath,
      openPath: () => filePath,
      isDirty: () => true,
      adoptFile: (_wc, p) => adopted.push(p),
      untitledFallbackTitle: () => 'Untitled',
      flushChannel: 'html:flush',
    })

    const wc1 = makeFakeContents(10)
    recovery.track(wc1)
    expect(await recovery.writeCopy(wc1, '<p>unsaved</p>')).toBe('written')
    wc1.crash()
    recovery.forget(wc1.id)

    const wc2 = makeFakeContents(11)
    recovery.track(wc2)
    recovery.contract.openFileWithDecision(wc2 as any, { filePath, decision: 'restore' })
    expect(adopted).toEqual([filePath])

    const restored = await recovery.resolveOpen(wc2)
    expect(restored).toEqual({ text: '<p>unsaved</p>' })
  })
})

describe('createBinaryViewRecovery', () => {
  it('writes binary view copies, honours dontSave hold, and restores on open', async () => {
    const userDataDir = makeTempDir()
    const filePath = join(userDataDir, 'board.drawio')

    const ctrl = createBinaryViewRecovery({
      kind: 'diagram',
      untitledExt: '.drawio',
      userDataDir: () => userDataDir,
      dialog: restoreDialog,
      lang: () => 'en',
      dontSaveHoldMs: 50,
    })

    const payload = new Uint8Array([1, 2, 3, 4])
    expect(await ctrl.writeViewCopy(1, filePath, payload, () => 'Untitled')).toBe('written')

    // Crash view 1 so copy survives
    ctrl.viewCrashed(1)
    ctrl.viewGone(1, true)

    // Restore in view 2
    ctrl.setViewOpenDecision(2, 'restore')
    const restored = await ctrl.resolveViewOpen(2, filePath, null)
    expect(restored).toEqual(payload)

    // Drop with Don't Save -> writes are superseded during hold
    const resumed = vi.fn()
    ctrl.viewDropped(2, resumed)
    expect(await ctrl.writeViewCopy(2, filePath, new Uint8Array([9]), () => 'Untitled')).toBe(
      'superseded',
    )
    ctrl.viewGone(2, true)
  })
})
