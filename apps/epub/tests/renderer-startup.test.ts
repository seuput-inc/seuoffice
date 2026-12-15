import { readFileSync } from 'node:fs'
import type { Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import shell from '../src/renderer/index.html?raw'
import { buildChapterHtml } from '../src/renderer/reader/chapter-html'

// Use the renderer binding instead of the package's auto-starting Node entry.
vi.mock('@seuoffice/pdf-structure', () => import('../src/renderer/translate/pdf-structure-browser'))

let readerRoot: Root | undefined

afterEach(() => {
  readerRoot?.unmount()
  readerRoot = undefined
  vi.doUnmock('react-dom/client')
  vi.unstubAllGlobals()
  vi.doUnmock('../src/renderer/App')
  document.body.replaceChildren()
})

it('loads translation keys in a cold renderer and keeps the stored metadata digest', async () => {
  vi.resetModules()
  const engine = await import('../../../packages/engine-wasm/src/index')
  expect(engine.engineReady()).toBe(false)
  const keys = await import('../../../packages/epub-engine/src/translate/keys')
  await import('../src/renderer/translate/engine')
  expect(engine.engineReady()).toBe(false)
  engine.initEngineSync(readFileSync(process.env.SEUOFFICE_WASM!))
  const { sha256Hex } = await import('../src/renderer/translate/pdf-structure-browser')
  expect(keys.EPUB_METADATA_FINGERPRINT).toBe(sha256Hex(keys.EPUB_METADATA_FINGERPRINT_SOURCE))
})

it('waits for the WASM response before loading and mounting the reader', async () => {
  vi.resetModules()
  const engine = await import('../../../packages/engine-wasm/src/index')
  expect(engine.engineReady()).toBe(false)
  let respond!: (response: Response) => void
  const response = new Promise<Response>((resolve) => {
    respond = resolve
  })
  const fetchEngine = vi.fn(() => response)
  vi.stubGlobal('fetch', fetchEngine)
  const onLanguageChanged = vi.fn(() => () => {})
  vi.stubGlobal('epubApi', {
    getLanguage: async () => 'en',
    getTheme: async () => 'system',
    onThemeChanged: vi.fn(),
    onLanguageChanged,
  })
  vi.doMock('react-dom/client', async (original) => {
    const client = await original<typeof import('react-dom/client')>()
    return {
      ...client,
      createRoot(...args: Parameters<typeof client.createRoot>) {
        readerRoot = client.createRoot(...args)
        return readerRoot
      },
    }
  })
  const loadReader = vi.fn(() => {
    const status = engine.engineReady() ? 'ready' : 'cold'
    return { default: () => status }
  })
  vi.doMock('../src/renderer/App', loadReader)
  document.body.innerHTML = '<div id="root"></div>'
  // The entry module awaits the WASM response during evaluation.
  const startup = import('../src/renderer/main')
  await vi.waitFor(() => expect(fetchEngine).toHaveBeenCalledOnce(), { timeout: 5000 })
  expect(loadReader).not.toHaveBeenCalled()
  expect(engine.engineReady()).toBe(false)
  respond(new Response(readFileSync(process.env.SEUOFFICE_WASM!)))
  await startup
  expect(fetchEngine).toHaveBeenCalledOnce()
  await vi.waitFor(
    () => {
      expect(document.getElementById('root')?.textContent).toBe('ready')
      expect(onLanguageChanged).toHaveBeenCalledOnce()
      expect(readerRoot).toBeDefined()
    },
    { timeout: 5000 },
  )
})

function scripts(html: string): string[] {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const policy = doc
    .querySelector('meta[http-equiv="Content-Security-Policy"]')
    ?.getAttribute('content')
  return (
    policy
      ?.split(';')
      .map((s) => s.trim().split(/\s+/))
      .find(([name]) => name === 'script-src')
      ?.slice(1) ?? []
  )
}

it('permits WASM only in the reader shell and keeps book scripts disabled', () => {
  expect(scripts(shell)).toEqual(["'self'", "'wasm-unsafe-eval'"])
  const chapter = buildChapterHtml({
    source: '<html><head></head><body><p>Book</p></body></html>',
    broken: false,
    blocks: [],
    baseUrl: 'epub-asset://book/chapter.xhtml',
    viewCss: '',
  })
  expect(scripts(chapter)).toEqual(["'none'"])
})
