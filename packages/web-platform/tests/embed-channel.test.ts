import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type * as ChannelModule from '../src/embed-channel'

type Channel = typeof ChannelModule

const HOST = location.origin

let host: Window
let sent: Record<string, unknown>[]
let channel: Channel

function fromHost(data: Record<string, unknown>, origin = HOST): void {
  window.dispatchEvent(
    new MessageEvent('message', {
      source: host,
      origin,
      data: { source: 'seuoffice', version: 1, ...data },
    }),
  )
}

beforeEach(async () => {
  // a frame's window stands in for the embedding page
  const frame = document.createElement('iframe')
  document.body.appendChild(frame)
  host = frame.contentWindow!
  sent = []
  vi.spyOn(host, 'postMessage').mockImplementation((message: unknown) => {
    sent.push(message as Record<string, unknown>)
  })
  Object.defineProperty(window, 'parent', { value: host, configurable: true })
  // no embed-origins.json: only the own origin, which these tests send from
  vi.stubGlobal('fetch', async () => new Response('not found', { status: 404 }))
  // the channel keeps one host per page load, so each test loads a fresh copy
  vi.resetModules()
  channel = await import('../src/embed-channel')
  const opening = channel.receiveOpen()
  fromHost({ type: 'open', fileName: 'memo.hwpx', bytes: new ArrayBuffer(1) })
  await opening
  sent = []
})

afterEach(() => {
  vi.unstubAllGlobals()
  Object.defineProperty(window, 'parent', { value: window, configurable: true })
  document.body.replaceChildren()
})

it('only applies a validated theme from the accepted window and origin', async () => {
  const { webTheme } = await import('../src/theme')
  const change = vi.fn()
  const stop = channel.onHostThemeChanged(change)
  const message = { type: 'set_theme', theme: 'dark' }
  fromHost(message, 'https://elsewhere.example')
  window.dispatchEvent(
    new MessageEvent('message', {
      source: window,
      origin: HOST,
      data: { source: 'seuoffice', version: 1, ...message },
    }),
  )
  for (const theme of [null, 3, {}, ['dark'], 'normal']) fromHost({ ...message, theme })
  expect(change).not.toHaveBeenCalled()
  expect(webTheme()).toBe('light')
  fromHost(message)
  expect(webTheme()).toBe('dark')
  expect(change).toHaveBeenCalledWith('dark')
  expect(document.documentElement.style.colorScheme).toBe('dark')
  expect(document.documentElement.dataset.theme).toBe('dark')
  stop()
  fromHost({ ...message, theme: 'system' })
  expect(document.documentElement.dataset.theme).toBeUndefined()
  expect(document.documentElement.style.colorScheme).toBe('light dark')
  fromHost({ ...message, theme: 'light' })
  expect(document.documentElement.dataset.theme).toBe('light')
  expect(webTheme()).toBe('light')
  expect(change).toHaveBeenCalledTimes(1)
})

describe('saving to the host', () => {
  it('sends a copy of the bytes and resolves when the host stored them', async () => {
    const bytes = new Uint8Array([9, 8, 7])
    const saving = channel.saveToHost('memo.hwpx', bytes, 'user')
    const [save] = sent as { type: string; saveId: number; fileName: string; bytes: ArrayBuffer }[]
    expect(save!.type).toBe('save')
    expect(save!.fileName).toBe('memo.hwpx')
    expect(Array.from(new Uint8Array(save!.bytes))).toEqual([9, 8, 7])
    expect(Array.from(bytes)).toEqual([9, 8, 7])
    fromHost({ type: 'saved', saveId: save!.saveId })
    await expect(saving).resolves.toBeUndefined()
  })

  it('rejects with the host reason and ignores answers from another origin', async () => {
    const saving = channel.saveToHost('memo.hwpx', new Uint8Array(1), 'user')
    const { saveId } = sent[0] as { saveId: number }
    fromHost({ type: 'saved', saveId }, 'https://evil.example')
    fromHost({ type: 'save_failed', saveId, message: 'lock lost' })
    await expect(saving).rejects.toThrow('lock lost')
  })

  it('runs the app save when the host asks and reports how it went', async () => {
    channel.onHostSaveRequest(async () => {})
    fromHost({ type: 'request_save', requestId: 3 })
    await vi.waitFor(() =>
      expect(sent).toContainEqual(
        expect.objectContaining({ type: 'request_save_done', requestId: 3, ok: true }),
      ),
    )
    channel.onHostSaveRequest(async () => {
      throw new Error('nothing to save')
    })
    fromHost({ type: 'request_save', requestId: 4 })
    await vi.waitFor(() =>
      expect(sent).toContainEqual(
        expect.objectContaining({
          type: 'request_save_done',
          requestId: 4,
          ok: false,
          message: 'nothing to save',
        }),
      ),
    )
  })

  it('names the reason on each save and pairs every answer with its own save under overlap', async () => {
    const auto = channel.saveToHost('memo.hwpx', new Uint8Array([1]), 'auto')
    const user = channel.saveToHost('memo.hwpx', new Uint8Array([2]), 'user')
    const host = channel.saveToHost('memo.hwpx', new Uint8Array([3]), 'host')
    const saves = sent as { saveId: number; reason: string; bytes: ArrayBuffer }[]
    expect(saves.map((save) => save.reason)).toEqual(['auto', 'user', 'host'])
    const [a, u, h] = saves
    const settled: string[] = []
    void auto.then(() => settled.push('auto'))
    void user.then(
      () => settled.push('user'),
      () => settled.push('user failed'),
    )
    void host.then(() => settled.push('host'))
    // answers arrive in another order than the saves were sent
    fromHost({ type: 'saved', saveId: h!.saveId })
    fromHost({ type: 'save_failed', saveId: u!.saveId, message: 'lock lost' })
    fromHost({ type: 'saved', saveId: a!.saveId })
    await vi.waitFor(() => expect(settled).toEqual(['host', 'user failed', 'auto']))
  })

  it('calls a save a host save only while the host request that started it runs', async () => {
    let owner = ''
    let finish!: () => void
    channel.onHostSaveRequest((ownerId) => {
      owner = ownerId
      return new Promise<void>((resolve) => (finish = resolve))
    })
    fromHost({ type: 'request_save', requestId: 5 })
    await vi.waitFor(() => expect(owner).not.toBe(''))
    expect(channel.saveReason(owner, false)).toBe('host')
    // an autosave or a user save running meanwhile carries no owner id
    expect(channel.saveReason(undefined, true)).toBe('auto')
    expect(channel.saveReason(undefined, false)).toBe('user')
    expect(channel.saveReason('not-a-host-request', true)).toBe('auto')
    finish()
    await vi.waitFor(() =>
      expect(sent).toContainEqual(
        expect.objectContaining({ type: 'request_save_done', requestId: 5 }),
      ),
    )
    expect(channel.saveReason(owner, false)).toBe('user')
  })

  it('mints one owner id per host request', async () => {
    const owners: string[] = []
    channel.onHostSaveRequest(async (ownerId) => void owners.push(ownerId))
    fromHost({ type: 'request_save', requestId: 1 })
    fromHost({ type: 'request_save', requestId: 2 })
    await vi.waitFor(() => expect(owners).toHaveLength(2))
    expect(new Set(owners).size).toBe(2)
  })

  it('learns from the host that it runs autosave', async () => {
    // the beforeEach host asked for none
    await expect(channel.hostEnablesAutoSave()).resolves.toBe(false)
    vi.resetModules()
    const fresh = await import('../src/embed-channel')
    const opening = fresh.receiveOpen()
    fromHost({ type: 'open', fileName: 'memo.hwpx', bytes: new ArrayBuffer(1), autoSave: true })
    await opening
    await expect(fresh.hostEnablesAutoSave()).resolves.toBe(true)
  })

  it('reports dirty only when it changes', () => {
    channel.reportDirty(true)
    channel.reportDirty(true)
    channel.reportDirty(false)
    expect(sent.map((message) => message.dirty)).toEqual([true, false])
  })
})
