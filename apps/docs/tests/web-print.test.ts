/**
 * Printing on the web page: the browser's print dialog prints the page's pagination preview at
 * the document's own paper, a page its embed does not let print says so, and Ctrl/Cmd+P opens
 * the app's print sheet instead of the browser printing the editor's screen.
 */
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { PRINT_BLOCKED_ERROR } from '../src/shared/ipc'
import { installBridges } from '../src/web/bridge'
import { printPageRule } from '../src/web/print-page'

const A4 = { widthTwips: 11906, heightTwips: 16838 }

const pageRules = () =>
  [...document.querySelectorAll('style[data-web-print-page]')].map((s) => s.textContent)

beforeAll(() => installBridges())

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  document.body.replaceChildren()
})

describe('printPageRule', () => {
  it('sizes the sheet to the paper with no margins', () => {
    expect(printPageRule(A4)).toBe('@page { size: 8.2681in 11.6931in; margin: 0; }')
  })

  it('keeps the printer paper for a missing or malformed size', () => {
    expect(printPageRule()).toBe('@page { margin: 0; }')
    expect(printPageRule({ widthTwips: 0, heightTwips: 16838 })).toBe('@page { margin: 0; }')
    expect(printPageRule({ widthTwips: 1e9, heightTwips: 16838 })).toBe('@page { margin: 0; }')
    expect(printPageRule({ widthTwips: Number.NaN, heightTwips: 1 })).toBe('@page { margin: 0; }')
  })
})

describe('window.desktop.print on the page', () => {
  it('prints the page at the paper size and undoes the preview print zoom', async () => {
    const preview = document.createElement('div')
    preview.className = 'pagination-preview'
    preview.style.setProperty('--pv-print-zoom', '2')
    document.body.append(preview)
    const during: { rules: (string | null)[]; zoom: string }[] = []
    vi.spyOn(window, 'print').mockImplementation(() => {
      during.push({ rules: pageRules(), zoom: preview.style.getPropertyValue('--pv-print-zoom') })
      window.dispatchEvent(new Event('beforeprint'))
      window.dispatchEvent(new Event('afterprint'))
    })
    const result = await window.desktop.print(0.5, { deviceName: '' }, A4)
    expect(result).toEqual({ ok: true })
    expect(during).toEqual([{ rules: [printPageRule(A4)], zoom: '' }])
    expect(pageRules()).toEqual([])
  })

  it('reports a page whose embed blocks the dialog as blocked, and cleans up', async () => {
    vi.useFakeTimers()
    const print = vi.spyOn(window, 'print').mockImplementation(() => undefined)
    const pending = window.desktop.print(1, { deviceName: null }, A4)
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await pending).toEqual({ ok: false, error: PRINT_BLOCKED_ERROR })
    expect(print).toHaveBeenCalledTimes(1)
    expect(pageRules()).toEqual([])
  })

  it('lists no printers: the browser dialog picks one', async () => {
    expect(await window.desktop.listPrinters()).toEqual([])
  })
})

describe('Ctrl/Cmd+P on the page', () => {
  it('runs the print command and keeps the browser from printing the screen', () => {
    const handler = vi.fn()
    const stop = window.desktop.onMenuCommand(handler)
    for (const modifier of [{ ctrlKey: true }, { metaKey: true }]) {
      const event = new KeyboardEvent('keydown', {
        key: 'p',
        code: 'KeyP',
        bubbles: true,
        cancelable: true,
        ...modifier,
      })
      document.body.dispatchEvent(event)
      expect(event.defaultPrevented).toBe(true)
    }
    expect(handler.mock.calls).toEqual([['print'], ['print']])
    stop()
  })
})
