import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  PrintBlockedError,
  onPrintShortcut,
  printHtmlDocument,
  waitForPrintDialog,
  withLeadingStyle,
} from '../src/print'

/** A window whose print() behaves as a browser that allows, blocks or fails the dialog */
function fakeTarget(print: (target: EventTarget) => void) {
  const events = new EventTarget()
  const target = {
    addEventListener: vi.fn(events.addEventListener.bind(events)),
    removeEventListener: vi.fn(events.removeEventListener.bind(events)),
    print: vi.fn(() => print(events)),
  }
  return target as unknown as Window & typeof target
}

const fire = (target: EventTarget, type: string) => target.dispatchEvent(new Event(type))

afterEach(() => {
  vi.useRealTimers()
  document.body.replaceChildren()
})

describe('waitForPrintDialog', () => {
  it('settles when the dialog reports back and releases its listeners', async () => {
    const target = fakeTarget((events) => {
      fire(events, 'beforeprint')
      setTimeout(() => fire(events, 'afterprint'), 0)
    })
    await expect(waitForPrintDialog(target)).resolves.toBeUndefined()
    expect(target.print).toHaveBeenCalledTimes(1)
    expect(target.removeEventListener).toHaveBeenCalledWith('beforeprint', expect.any(Function))
    expect(target.removeEventListener).toHaveBeenCalledWith('afterprint', expect.any(Function))
  })

  it('settles for a dialog that blocks print() until it closes', async () => {
    const target = fakeTarget((events) => {
      fire(events, 'beforeprint')
      fire(events, 'afterprint')
    })
    await expect(waitForPrintDialog(target)).resolves.toBeUndefined()
  })

  it('reports a page that ignores print() as blocked', async () => {
    vi.useFakeTimers()
    const target = fakeTarget(() => undefined)
    const waiting = waitForPrintDialog(target, { startTimeoutMs: 2_000 })
    const caught = waiting.catch((error: unknown) => error)
    await vi.advanceTimersByTimeAsync(1_999)
    expect(target.removeEventListener).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    expect(await caught).toBeInstanceOf(PrintBlockedError)
    expect(target.removeEventListener).toHaveBeenCalledWith('afterprint', expect.any(Function))
  })

  it('does not call a started job blocked while the dialog stays open', async () => {
    vi.useFakeTimers()
    let events!: EventTarget
    const target = fakeTarget((e) => {
      events = e
      fire(e, 'beforeprint')
    })
    let settled = false
    const waiting = waitForPrintDialog(target).then(() => (settled = true))
    await vi.advanceTimersByTimeAsync(60_000)
    expect(settled).toBe(false)
    fire(events, 'afterprint')
    await waiting
    expect(settled).toBe(true)
  })

  it('gives up on a dialog that never reports back', async () => {
    vi.useFakeTimers()
    const target = fakeTarget((events) => fire(events, 'beforeprint'))
    const caught = waitForPrintDialog(target, { dialogTimeoutMs: 5_000 }).catch(
      (error: unknown) => error,
    )
    await vi.advanceTimersByTimeAsync(5_000)
    const error = await caught
    expect(error).toBeInstanceOf(Error)
    expect(error).not.toBeInstanceOf(PrintBlockedError)
  })

  it('passes on an error print() throws', async () => {
    const target = fakeTarget(() => {
      throw new Error('no printing here')
    })
    await expect(waitForPrintDialog(target)).rejects.toThrow('no printing here')
    expect(target.removeEventListener).toHaveBeenCalledWith('beforeprint', expect.any(Function))
  })
})

describe('printHtmlDocument', () => {
  it('prints the document from a hidden script-free frame and removes it afterwards', async () => {
    const seen: { html: string; sandbox: string | null }[] = []
    const print = vi.spyOn(window, 'print')
    const loaded = new Promise<HTMLIFrameElement>((resolve) => {
      const observer = new MutationObserver(() => {
        const frame = document.querySelector('iframe')
        if (!frame) return
        observer.disconnect()
        resolve(frame)
      })
      observer.observe(document.body, { childList: true })
    })
    const printing = printHtmlDocument(
      '<!doctype html><html><head><title>t</title></head><body><table><tr><td>A1</td></tr></table></body></html>',
    )
    const frame = await loaded
    seen.push({ html: frame.srcdoc, sandbox: frame.getAttribute('sandbox') })
    await new Promise<void>((resolve) => {
      if (frame.contentDocument?.readyState === 'complete' && frame.contentDocument.body?.innerHTML)
        resolve()
      else frame.addEventListener('load', () => resolve(), { once: true })
    })
    // jsdom has no print dialog: the frame's own window gets a stand-in that reports back
    const win = frame.contentWindow!
    win.print = () => {
      win.dispatchEvent(new Event('beforeprint'))
      win.dispatchEvent(new Event('afterprint'))
    }
    await printing
    expect(seen[0]?.sandbox).toBe('allow-same-origin allow-modals')
    expect(seen[0]?.html).toMatch(/^<!doctype html><html><head><style>\n@font-face/)
    expect(seen[0]?.html).toContain('<td>A1</td>')
    expect(document.querySelector('iframe')).toBeNull()
    // the editor page itself is never printed
    expect(print).not.toHaveBeenCalled()
    print.mockRestore()
  })
})

describe('withLeadingStyle', () => {
  it('goes after the head tag, or after the doctype when there is no head', () => {
    expect(withLeadingStyle('<!DOCTYPE html><html><head><title>x</title>', 'a{}')).toBe(
      '<!DOCTYPE html><html><head><style>\na{}\n</style><title>x</title>',
    )
    expect(withLeadingStyle('<!doctype html><p>x</p>', 'a{}')).toBe(
      '<!doctype html><style>\na{}\n</style><p>x</p>',
    )
    expect(withLeadingStyle('<p>x</p>', '')).toBe('<p>x</p>')
  })
})

describe('onPrintShortcut', () => {
  const press = (init: KeyboardEventInit) => {
    const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
    document.body.dispatchEvent(event)
    return event
  }

  it('takes Ctrl+P and Cmd+P from the browser, on any keyboard layout', () => {
    const onPrint = vi.fn()
    const stop = onPrintShortcut(onPrint)
    expect(press({ key: 'p', code: 'KeyP', ctrlKey: true }).defaultPrevented).toBe(true)
    expect(press({ key: 'P', code: 'KeyP', metaKey: true }).defaultPrevented).toBe(true)
    // a Korean layout reports the jamo on the P key
    expect(press({ key: 'ㅔ', code: 'KeyP', ctrlKey: true }).defaultPrevented).toBe(true)
    expect(onPrint).toHaveBeenCalledTimes(3)
    stop()
    expect(press({ key: 'p', code: 'KeyP', ctrlKey: true }).defaultPrevented).toBe(false)
    expect(onPrint).toHaveBeenCalledTimes(3)
  })

  it('leaves other chords alone', () => {
    const onPrint = vi.fn()
    const stop = onPrintShortcut(onPrint)
    press({ key: 'p', code: 'KeyP' })
    press({ key: 'P', code: 'KeyP', ctrlKey: true, shiftKey: true })
    press({ key: 'p', code: 'KeyP', ctrlKey: true, altKey: true })
    press({ key: 's', code: 'KeyS', ctrlKey: true })
    expect(onPrint).not.toHaveBeenCalled()
    stop()
  })
})
