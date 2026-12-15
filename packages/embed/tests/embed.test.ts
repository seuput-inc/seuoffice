import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  appForFileName,
  DEFAULT_OPEN_TIMEOUT_MS,
  DEFAULT_SANDBOX,
  openDocument,
  renderHistory,
  SeuofficeEmbedError,
  type SavedFile,
} from '../src/index'

const BASE = 'https://office.example/'

function post(source: Window | null, origin: string, data: Record<string, unknown>): void {
  window.dispatchEvent(
    new MessageEvent('message', {
      source,
      origin,
      data: { source: 'seuoffice', version: 1, ...data },
    }),
  )
}

const ORIGIN = 'https://office.example'

describe('retained history', () => {
  const options = {
    baseUrl: BASE,
    fileName: 'memo.docx',
    bytes: new Uint8Array([7]),
    history: {
      epoch: 'e',
      format: { name: 'docx', schema: 4 },
      baseHash: '0'.repeat(64),
      changes: [],
      version: 0,
    },
  }

  it('opens a separate viewer, accepts only its correlated answer, and leaves the live editor alone', async () => {
    const onSave = vi.fn(async () => {})
    const live = openDocument(document.body, { ...options, mode: 'edit', onSave })
    const result = renderHistory(document.body, options)
    const frame = document.querySelectorAll('iframe')[1]!
    const page = frame.contentWindow!
    const sent = vi.spyOn(page, 'postMessage').mockImplementation(() => {})
    const ready = { type: 'ready', history: true }
    post(page, 'https://elsewhere.example', ready)
    expect(sent).not.toHaveBeenCalled()
    post(page, ORIGIN, ready)
    const [open, origin] = sent.mock.calls[0]!
    expect(origin).toBe(ORIGIN)
    expect(new URL(frame.src).searchParams.get('mode')).toBe('view')
    expect(open).toMatchObject({
      type: 'open',
      history: options.history,
      collab: false,
      autoSave: false,
      ai: false,
    })
    expect(new Uint8Array(open.bytes)).toEqual(options.bytes)
    const answer = {
      type: 'history_done',
      requestId: open.requestId,
      ok: true,
      fileName: options.fileName,
    }
    post(live.iframe.contentWindow, ORIGIN, { ...answer, bytes: new ArrayBuffer(1) })
    post(page, ORIGIN, { ...answer, requestId: 'not-this-render', bytes: new ArrayBuffer(1) })
    post(page, ORIGIN, { type: 'save', saveId: 1, bytes: new ArrayBuffer(1) })
    post(page, ORIGIN, { ...answer, bytes: new Uint8Array([42]).buffer })
    await expect(result).resolves.toEqual({ fileName: 'memo.docx', bytes: new Uint8Array([42]) })
    expect(onSave).not.toHaveBeenCalled()
    expect(frame.isConnected).toBe(false)
    expect(live.iframe.isConnected).toBe(true)
    live.destroy()
  })

  it('does not hand the base to an older editor and removes a silent editor at the deadline', async () => {
    const unsupported = renderHistory(document.body, options)
    const page = document.querySelector('iframe')!.contentWindow!
    const sent = vi.spyOn(page, 'postMessage').mockImplementation(() => {})
    post(page, ORIGIN, { type: 'ready', collab: true })
    await expect(unsupported).rejects.toMatchObject({ code: 'unsupported' })
    expect(sent).not.toHaveBeenCalled()
    await expect(renderHistory(document.body, { ...options, timeoutMs: 5 })).rejects.toMatchObject({
      code: 'timeout',
    })
    expect(document.querySelector('iframe')).toBeNull()
  })

  it.each([
    [{ ok: false, code: 'conflict' }, 'conflict'],
    [{ ok: false, code: 'unsupported' }, 'unsupported'],
    [{ ok: false, code: 'invalid_history' }, 'invalid_history'],
    [{ ok: true, compensation: [], bytes: new ArrayBuffer(1) }, 'invalid_history'],
    [
      { ok: true, compensation: [new Uint8Array([1])], bytes: new ArrayBuffer(1) },
      'invalid_history',
    ],
  ] as const)('rejects refused or malformed undo results', async (payload, code) => {
    const result = renderHistory(document.body, {
      ...options,
      history: { ...options.history, undo: { epoch: 'e', v: 1, index: 0 } },
    })
    const page = document.querySelector('iframe')!.contentWindow!
    const sent = vi.spyOn(page, 'postMessage').mockImplementation(() => {})
    post(page, ORIGIN, { type: 'ready', history: true })
    post(page, ORIGIN, {
      type: 'history_done',
      requestId: sent.mock.calls[0]![0].requestId,
      fileName: 'memo.docx',
      ...payload,
    })
    await expect(result).rejects.toMatchObject({ code })
    expect(document.querySelector('iframe')).toBeNull()
  })
})

describe('the iframe sandbox', () => {
  const open = (extra: Record<string, unknown> = {}) =>
    openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.pdf',
      bytes: new Uint8Array(1),
      ...extra,
    })

  it('is closed by default: scripts, own origin and downloads only', () => {
    const doc = open()
    expect(DEFAULT_SANDBOX).toBe('allow-scripts allow-same-origin allow-downloads')
    expect(doc.iframe.getAttribute('sandbox')).toBe(DEFAULT_SANDBOX)
    expect(doc.iframe.hasAttribute('allow')).toBe(false)
  })

  it('keeps popups, modals, forms and top navigation closed by default', () => {
    const tokens = open().iframe.getAttribute('sandbox')!.split(' ')
    for (const closed of ['allow-popups', 'allow-modals', 'allow-forms', 'allow-top-navigation']) {
      expect(tokens).not.toContain(closed)
    }
  })

  it('takes a wider or a narrower value from the host', () => {
    const wide = open({ sandbox: 'allow-scripts allow-same-origin allow-popups allow-modals' })
    expect(wide.iframe.getAttribute('sandbox')).toBe(
      'allow-scripts allow-same-origin allow-popups allow-modals',
    )
    const narrow = open({ sandbox: 'allow-scripts allow-same-origin' })
    expect(narrow.iframe.getAttribute('sandbox')).toBe('allow-scripts allow-same-origin')
  })

  it('passes the allow attribute through, and only when given', () => {
    const doc = open({ allow: 'clipboard-read; clipboard-write' })
    expect(doc.iframe.getAttribute('allow')).toBe('clipboard-read; clipboard-write')
  })

  it.each([
    ['an empty value', ''],
    ['no scripts', 'allow-same-origin allow-downloads'],
    ['no own origin', 'allow-scripts allow-downloads'],
    ['a look-alike token', 'allow-scripts allow-same-origin-ish'],
  ])('refuses %s at once, without a frame', async (_name, sandbox) => {
    const doc = open({ sandbox })
    expect(await codeOf(doc.opened)).toBe('invalid_sandbox')
    expect(document.querySelector('iframe')).toBeNull()
  })
})

describe('an open that always settles', () => {
  const openFor = (extra: Record<string, unknown> = {}) =>
    openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.pdf',
      bytes: new Uint8Array(4),
      ...extra,
    })

  it('rejects with origin_not_allowed when the page refuses this host', async () => {
    const doc = openFor()
    post(doc.iframe.contentWindow, ORIGIN, { type: 'ready' })
    post(doc.iframe.contentWindow, ORIGIN, { type: 'error', code: 'origin_not_allowed' })
    expect(await codeOf(doc.opened)).toBe('origin_not_allowed')
  })

  it('rejects with open_timeout when the page took the bytes and never answers', async () => {
    const doc = openFor({ openTimeoutMs: 40 })
    post(doc.iframe.contentWindow, ORIGIN, { type: 'ready' })
    expect(await codeOf(doc.opened)).toBe('open_timeout')
  })

  it('has a 60 second open deadline unless the host says otherwise', async () => {
    vi.useFakeTimers()
    try {
      expect(DEFAULT_OPEN_TIMEOUT_MS).toBe(60000)
      const doc = openFor()
      let code = ''
      doc.opened.catch((error: SeuofficeEmbedError) => (code = error.code))
      post(doc.iframe.contentWindow, ORIGIN, { type: 'ready' })
      vi.advanceTimersByTime(59_999)
      expect(code).toBe('')
      vi.advanceTimersByTime(1)
      await Promise.resolve()
      expect(code).toBe('open_timeout')
    } finally {
      vi.useRealTimers()
    }
  })

  it('keeps timeout for a page that never announces itself, and stops the open clock on opened', async () => {
    const silent = openFor({ readyTimeoutMs: 30, openTimeoutMs: 5000 })
    expect(await codeOf(silent.opened)).toBe('timeout')
    const shown = openFor({ openTimeoutMs: 30 })
    post(shown.iframe.contentWindow, ORIGIN, { type: 'ready' })
    post(shown.iframe.contentWindow, ORIGIN, { type: 'opened' })
    await expect(shown.opened).resolves.toBeUndefined()
    await new Promise((resolve) => setTimeout(resolve, 60))
    await expect(shown.opened).resolves.toBeUndefined()
  })
})

async function codeOf(promise: Promise<void>): Promise<string> {
  const error = await promise.then(
    () => null,
    (reason: unknown) => reason,
  )
  expect(error).toBeInstanceOf(SeuofficeEmbedError)
  return (error as SeuofficeEmbedError).code
}

afterEach(() => {
  document.body.replaceChildren()
})

describe('appForFileName', () => {
  it('maps extensions case-insensitively and rejects the rest', () => {
    expect(appForFileName('a.HWPX')).toBe('hwp')
    expect(appForFileName('x.doc')).toBeNull()
    expect(appForFileName('noext')).toBeNull()
    expect(appForFileName('r.tar.pdf')).toBe('pdf')
    // inherited object keys are not extensions
    expect(appForFileName('x.constructor')).toBeNull()
    expect(appForFileName('x.__proto__')).toBeNull()
    expect(appForFileName('x.toString')).toBeNull()
  })
})

describe('openDocument', () => {
  it('rejects a file over the size limit without creating a frame', async () => {
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'big.pdf',
      bytes: new Uint8Array(51 * 1024 * 1024),
    })
    expect(await codeOf(doc.opened)).toBe('too_large')
    expect(document.querySelector('iframe')).toBeNull()
  })

  it('rejects an unknown format', async () => {
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'notes.txt',
      bytes: new Uint8Array(1),
    })
    expect(await codeOf(doc.opened)).toBe('unsupported_format')
  })

  it.each(['light', 'dark', 'system'] as const)(
    'passes the host theme %s on navigation',
    (theme) => {
      const doc = openDocument(document.body, {
        baseUrl: BASE,
        fileName: 'a.docx',
        bytes: new Uint8Array(4),
        theme,
      })
      expect(new URL(doc.iframe.src).searchParams.get('theme')).toBe(theme)
      expect(doc.iframe.style.colorScheme).toBe(theme === 'system' ? 'light dark' : theme)
      doc.destroy()
    },
  )

  it('starts light without overriding saved preferences and targets only the editor origin', () => {
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.docx',
      bytes: new Uint8Array(1),
    })
    expect(new URL(doc.iframe.src).searchParams.has('theme')).toBe(false)
    expect(doc.iframe.style.colorScheme).toBe('light')
    const frame = doc.iframe.contentWindow!
    const send = vi.spyOn(frame, 'postMessage').mockImplementation(() => {})
    doc.setTheme('dark')
    expect(doc.iframe.style.colorScheme).toBe('dark')
    post(frame, ORIGIN, { type: 'ready' })
    expect(send).toHaveBeenCalledTimes(1)
    post(frame, ORIGIN, { type: 'opened' })
    for (const theme of ['dark', 'light', 'system'] as const) {
      if (theme !== 'dark') doc.setTheme(theme)
      expect(doc.iframe.style.colorScheme).toBe(theme === 'system' ? 'light dark' : theme)
      expect(send).toHaveBeenLastCalledWith(
        { source: 'seuoffice', version: 1, type: 'set_theme', theme },
        expect.objectContaining({ targetOrigin: ORIGIN }),
      )
    }
    doc.destroy()
  })

  it('rejects invalid themes before changing the frame or sending anything', () => {
    const options = { baseUrl: BASE, fileName: 'a.docx', bytes: new Uint8Array(1) }
    const theme = 'normal' as 'light'
    expect(() => openDocument(document.body, { ...options, theme })).toThrow(TypeError)
    const doc = openDocument(document.body, { ...options, theme: 'dark' })
    const frame = doc.iframe.contentWindow!
    const send = vi.spyOn(frame, 'postMessage').mockImplementation(() => {})
    post(frame, ORIGIN, { type: 'ready' })
    post(frame, ORIGIN, { type: 'opened' })
    send.mockClear()
    expect(() => doc.setTheme(theme)).toThrow(TypeError)
    expect(doc.iframe.style.colorScheme).toBe('dark')
    expect(send).not.toHaveBeenCalled()
    doc.destroy()
  })

  it('ignores ready from another origin and times out', async () => {
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.pdf',
      bytes: new Uint8Array(4),
      readyTimeoutMs: 50,
    })
    post(doc.iframe.contentWindow, 'https://evil.example', { type: 'ready' })
    post(doc.iframe.contentWindow, 'https://evil.example', { type: 'opened' })
    expect(await codeOf(doc.opened)).toBe('timeout')
  })

  it('rejects with the page error code after a valid ready', async () => {
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.docx',
      bytes: new Uint8Array(4),
    })
    expect(doc.iframe.src).toBe('https://office.example/docs/index.html?mode=view&lang=ko')
    post(doc.iframe.contentWindow, 'https://office.example', { type: 'ready' })
    post(doc.iframe.contentWindow, 'https://office.example', {
      type: 'error',
      code: 'open_failed',
      message: 'x',
    })
    expect(await codeOf(doc.opened)).toBe('open_failed')
    doc.destroy()
    expect(document.querySelector('iframe')).toBeNull()
  })

  it('sends only the bytes of a Buffer view and leaves the caller storage intact', () => {
    const backing = new Uint8Array([0xaa, 1, 2, 3, 0xbb])
    // Buffer#slice returns a view, unlike Uint8Array#slice
    const view = Buffer.from(backing.buffer, 1, 3)
    const doc = openDocument(document.body, { baseUrl: BASE, fileName: 'a.pdf', bytes: view })
    const sent = vi.spyOn(doc.iframe.contentWindow!, 'postMessage').mockImplementation(() => {})
    post(doc.iframe.contentWindow, 'https://office.example', { type: 'ready' })
    const message = sent.mock.calls[0]![0] as { bytes: ArrayBuffer }
    expect(Array.from(new Uint8Array(message.bytes))).toEqual([1, 2, 3])
    expect(Array.from(backing)).toEqual([0xaa, 1, 2, 3, 0xbb])
    doc.destroy()
  })
})

describe('editing', () => {
  const ORIGIN = 'https://office.example'

  function openForEdit(onSave: (file: SavedFile) => Promise<void>) {
    const dirty: boolean[] = []
    const doc = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'memo.hwpx',
      bytes: new Uint8Array([1]),
      mode: 'edit',
      onSave,
      onDirtyChange: (value) => dirty.push(value),
    })
    const sent = vi.spyOn(doc.iframe.contentWindow!, 'postMessage').mockImplementation(() => {})
    post(doc.iframe.contentWindow, ORIGIN, { type: 'ready' })
    post(doc.iframe.contentWindow, ORIGIN, { type: 'opened' })
    const replies = () =>
      sent.mock.calls
        .map((call) => call[0] as Record<string, unknown>)
        .filter((m) => m.type !== 'open')
    return { doc, dirty, replies }
  }

  it('stores saves one at a time in the order the page sent them', async () => {
    const started: number[] = []
    const finishers: Array<() => void> = []
    const { doc, replies } = openForEdit((file) => {
      started.push(file.bytes[0]!)
      return new Promise<void>((resolve) => finishers.push(resolve))
    })
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'save',
      saveId: 1,
      fileName: 'memo.hwpx',
      bytes: new Uint8Array([1]).buffer,
    })
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'save',
      saveId: 2,
      fileName: 'memo.hwpx',
      bytes: new Uint8Array([2]).buffer,
    })
    await vi.waitFor(() => expect(started).toEqual([1]))
    // the newer save waits: a slow older store must not land after it
    expect(replies()).toEqual([])
    finishers[0]!()
    await vi.waitFor(() => expect(started).toEqual([1, 2]))
    finishers[1]!()
    await vi.waitFor(() => expect(replies().map((m) => m.saveId)).toEqual([1, 2]))
    doc.destroy()
  })

  it('opens the page in edit mode and stores what the page saves under the opened name', async () => {
    const stored: { fileName: string; bytes: number[] }[] = []
    const { doc, replies } = openForEdit(async (file) => {
      stored.push({ fileName: file.fileName, bytes: Array.from(file.bytes) })
    })
    expect(doc.iframe.src).toBe('https://office.example/hwp/index.html?mode=edit&lang=ko')
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'save',
      saveId: 7,
      fileName: 'other.hwpx',
      bytes: new Uint8Array([4, 5]).buffer,
    })
    await vi.waitFor(() =>
      expect(replies()).toEqual([{ source: 'seuoffice', version: 1, type: 'saved', saveId: 7 }]),
    )
    expect(stored).toEqual([{ fileName: 'memo.hwpx', bytes: [4, 5] }])
    doc.destroy()
  })

  it('tells the page why the host did not store the bytes', async () => {
    const { doc, replies } = openForEdit(async () => {
      throw new Error('lock lost')
    })
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'save',
      saveId: 1,
      fileName: 'memo.hwpx',
      bytes: new ArrayBuffer(1),
    })
    await vi.waitFor(() =>
      expect(replies()).toEqual([
        { source: 'seuoffice', version: 1, type: 'save_failed', saveId: 1, message: 'lock lost' },
      ]),
    )
    doc.destroy()
  })

  it('hands onSave the reason the page named, per save, in the order the saves were stored', async () => {
    const reasons: Array<[number, string]> = []
    const finishers: Array<() => void> = []
    const { doc, replies } = openForEdit((file) => {
      reasons.push([file.bytes[0]!, file.reason])
      return new Promise<void>((resolve) => finishers.push(resolve))
    })
    const send = (saveId: number, byte: number, reason?: unknown) =>
      post(doc.iframe.contentWindow, ORIGIN, {
        type: 'save',
        saveId,
        ...(reason === undefined ? {} : { reason }),
        fileName: 'memo.hwpx',
        bytes: new Uint8Array([byte]).buffer,
      })
    send(1, 1, 'auto')
    send(2, 2, 'host')
    send(3, 3, 'user')
    // a page that names none, or an unknown one, saved for the person
    send(4, 4)
    send(5, 5, 'periodic')
    for (let i = 0; i < 5; i++) {
      await vi.waitFor(() => expect(finishers).toHaveLength(i + 1))
      finishers[i]!()
    }
    await vi.waitFor(() => expect(replies().map((m) => m.saveId)).toEqual([1, 2, 3, 4, 5]))
    expect(reasons).toEqual([
      [1, 'auto'],
      [2, 'host'],
      [3, 'user'],
      [4, 'user'],
      [5, 'user'],
    ])
    doc.destroy()
  })

  it('answers each save id with its own outcome when the stores overlap', async () => {
    const { doc, replies } = openForEdit(async (file) => {
      if (file.reason === 'auto') throw new Error('refused')
    })
    for (const [saveId, reason] of [
      [10, 'auto'],
      [11, 'host'],
    ] as const) {
      post(doc.iframe.contentWindow, ORIGIN, {
        type: 'save',
        saveId,
        reason,
        fileName: 'memo.hwpx',
        bytes: new ArrayBuffer(1),
      })
    }
    await vi.waitFor(() =>
      expect(replies()).toEqual([
        { source: 'seuoffice', version: 1, type: 'save_failed', saveId: 10, message: 'refused' },
        { source: 'seuoffice', version: 1, type: 'saved', saveId: 11 },
      ]),
    )
    doc.destroy()
  })

  it('asks the page for autosave only when the host did, and only in edit mode', () => {
    const asked = (extra: Record<string, unknown>) => {
      const doc = openDocument(document.body, {
        baseUrl: BASE,
        fileName: 'memo.hwpx',
        bytes: new Uint8Array([1]),
        ...extra,
      })
      const sent = vi.spyOn(doc.iframe.contentWindow!, 'postMessage').mockImplementation(() => {})
      post(doc.iframe.contentWindow, ORIGIN, { type: 'ready' })
      const open = sent.mock.calls.map((call) => call[0] as Record<string, unknown>)[0]!
      doc.destroy()
      return open.autoSave
    }
    const onSave = async () => {}
    expect(asked({ mode: 'edit', onSave })).toBe(false)
    expect(asked({ mode: 'edit', onSave, autoSave: false })).toBe(false)
    expect(asked({ mode: 'edit', onSave, autoSave: true })).toBe(true)
    expect(asked({ autoSave: true })).toBe(false)
  })

  it('ignores a save from another origin', () => {
    const onSave = vi.fn(async () => {})
    const { doc } = openForEdit(onSave)
    post(doc.iframe.contentWindow, 'https://evil.example', {
      type: 'save',
      saveId: 1,
      fileName: 'memo.hwpx',
      bytes: new ArrayBuffer(1),
    })
    expect(onSave).not.toHaveBeenCalled()
    doc.destroy()
  })

  it('forwards dirty changes', () => {
    const { doc, dirty } = openForEdit(async () => {})
    post(doc.iframe.contentWindow, ORIGIN, { type: 'dirty', dirty: true })
    post(doc.iframe.contentWindow, ORIGIN, { type: 'dirty', dirty: false })
    expect(dirty).toEqual([true, false])
    doc.destroy()
  })

  it('save() asks the page and settles with its answer', async () => {
    const { doc, replies } = openForEdit(async () => {})
    const first = doc.save()
    const second = doc.save()
    const [one, two] = replies() as { requestId: number }[]
    expect(replies().map((m) => m.type)).toEqual(['request_save', 'request_save'])
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'request_save_done',
      requestId: two!.requestId,
      ok: false,
      message: 'disk full',
    })
    post(doc.iframe.contentWindow, ORIGIN, {
      type: 'request_save_done',
      requestId: one!.requestId,
      ok: true,
    })
    await expect(first).resolves.toBeUndefined()
    expect(await codeOf(second)).toBe('save_failed')
    doc.destroy()
  })

  it('save() refuses in view mode and rejects pending requests on destroy', async () => {
    const view = openDocument(document.body, {
      baseUrl: BASE,
      fileName: 'a.pdf',
      bytes: new Uint8Array(1),
    })
    expect(await codeOf(view.save())).toBe('save_failed')
    view.destroy()
    const { doc } = openForEdit(async () => {})
    const pending = doc.save()
    doc.destroy()
    expect(await codeOf(pending)).toBe('save_failed')
  })
})
