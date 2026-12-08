import { describe, expect, it, vi } from 'vitest'
import {
  aiCoreBridgeGroup,
  aiNamingBridge,
  appPrefsBridgeGroup,
  attachmentsBridgeGroup,
  createPreloadBridge,
  createPreloadHelpers,
  documentThemeBridgeGroup,
  projectChatBridge,
  subscriptionBridge,
  type PreloadIpcRendererLike,
} from '../src/preload-bridge'

function createFakeIpc() {
  const listeners = new Map<string, Set<(event: unknown, ...args: unknown[]) => void>>()
  const invoke = vi.fn(async (channel: string, ...args: unknown[]) => ({ channel, args }))
  const send = vi.fn()
  const ipc: PreloadIpcRendererLike = {
    invoke,
    send,
    on(channel, fn) {
      let set = listeners.get(channel)
      if (!set) {
        set = new Set()
        listeners.set(channel, set)
      }
      set.add(fn)
    },
    removeListener(channel, fn) {
      listeners.get(channel)?.delete(fn)
    },
  }
  const emit = (channel: string, ...args: unknown[]) => {
    for (const fn of [...(listeners.get(channel) ?? [])]) {
      fn({}, ...args)
    }
  }
  return { ipc, invoke, send, listeners, emit }
}

describe('createPreloadHelpers', () => {
  it('supports typed invoke, invokeMapped fallback, send, listen, and once with idempotent unsubscribe', async () => {
    const { ipc, invoke, send, listeners, emit } = createFakeIpc()
    const h = createPreloadHelpers(ipc)

    const call = h.invoke<[string], { channel: string; args: unknown[] }>('demo:echo')
    expect(await call('hi')).toEqual({ channel: 'demo:echo', args: ['hi'] })

    invoke.mockRejectedValueOnce(new Error('boom'))
    const safe = h.invokeMapped<[], string, string>(
      'demo:fail',
      (v) => v.toUpperCase(),
      () => 'fallback',
    )
    expect(await safe()).toBe('fallback')

    const fire = h.send<[number]>('demo:ping')
    fire(42)
    expect(send).toHaveBeenCalledWith('demo:ping', 42)

    const received: string[] = []
    const unsub = h.listen<[string]>('demo:evt')((msg) => received.push(msg))
    emit('demo:evt', 'a')
    emit('demo:evt', 'b')
    unsub()
    unsub() // idempotent
    emit('demo:evt', 'c')
    expect(received).toEqual(['a', 'b'])
    expect(listeners.get('demo:evt')?.size).toBe(0)

    const onceCalls: number[] = []
    h.once<[number]>('demo:once')((n) => onceCalls.push(n))
    emit('demo:once', 1)
    emit('demo:once', 2)
    expect(onceCalls).toEqual([1])
  })
})

describe('createPreloadBridge & reusable channel groups', () => {
  it('exposes primary API + extra bridges and invokes onAfterExpose', async () => {
    const { ipc, invoke, emit } = createFakeIpc()
    const exposedMap = new Map<string, unknown>()
    const afterExpose = vi.fn()
    const webUtils = { getPathForFile: (f: File) => `/abs/${f.name}` }

    const { api, exposed } = createPreloadBridge({
      runtime: {
        contextBridge: {
          exposeInMainWorld: (key, value) => exposedMap.set(key, value),
        },
        ipcRenderer: ipc,
        webUtils,
      },
      apiKey: 'demoApi',
      createApi: (h) => ({
        ...appPrefsBridgeGroup(ipc),
        ...documentThemeBridgeGroup(ipc),
        ...aiCoreBridgeGroup(ipc, { includeSearch: true, includeImageSearch: true }),
        ...attachmentsBridgeGroup(ipc, webUtils, {
          filesPick: 'demo:files-pick',
          filesAdd: 'demo:files-add',
          filesAddPastedImage: 'demo:files-paste',
          filesRead: 'demo:files-read',
          filesReadImage: 'demo:files-read-image',
        }),
        ping: h.invoke<[], unknown>('demo:ping'),
      }),
      extraBridges: {
        projectApi: projectChatBridge(ipc),
        aiNamingApi: aiNamingBridge(ipc),
      },
      onAfterExpose: afterExpose,
    })

    expect(afterExpose).toHaveBeenCalledTimes(1)
    expect(exposedMap.get('demoApi')).toBe(api)
    expect(exposed.projectApi).toBe(exposedMap.get('projectApi'))
    expect(exposed.aiNamingApi).toBe(exposedMap.get('aiNamingApi'))

    await api.getLanguage()
    expect(invoke).toHaveBeenCalledWith('app:get-language')
    await api.webSearch?.('hello', 5)
    expect(invoke).toHaveBeenCalledWith('ai:web-search', 'hello', 5)
    expect(api.getPathForFile({ name: 'test.png' } as File)).toBe('/abs/test.png')

    const sub = subscriptionBridge<{ ok: boolean }, { launched: boolean }>(ipc, {
      channels: {
        statuses: 'sub:statuses',
        recheck: 'sub:recheck',
        login: 'sub:login',
        install: 'sub:install',
        update: 'sub:update',
        cancelLogin: 'sub:cancel',
        metered: 'sub:metered',
        changed: 'sub:changed',
        installHelp: 'sub:help',
      },
      statusMapOf: () => ({ ok: true }),
      launchResultOf: () => ({ launched: true }),
    })

    const changes: Array<{ ok: boolean }> = []
    const off = sub.onChanged((s) => changes.push(s))
    emit('sub:changed', { raw: 1 })
    off()
    expect(changes).toEqual([{ ok: true }])
    expect(await sub.login('claude')).toEqual({ launched: true })
    await sub.openInstallHelp?.('claude')
    expect(invoke).toHaveBeenCalledWith('sub:help', 'claude')
  })
})
