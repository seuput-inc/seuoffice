/**
 * Printing from a web page through the browser's own print dialog, the stand-in for the
 * desktop's `webContents.print`. The PDF app's print (apps/pdf/src/renderer/print.ts) set
 * the pattern followed here: a page that may print starts its job at once (`beforeprint`),
 * one that may not (a sandboxed embed without `allow-modals`) ignores `window.print`
 * silently, so a job that has not started within a short bound is reported as blocked.
 */
import { TEMPLATE_FONT_FACE_REGISTRATIONS, templateFontUrl } from './template-fonts'

/** A page allowed to print fires `beforeprint` right away; one that is not never does. */
export const PRINT_START_TIMEOUT_MS = 2_000

/** How long an open print dialog may stay open before the job's resources are released. */
export const PRINT_DIALOG_TIMEOUT_MS = 300_000

/** `window.print` did nothing: the page is not allowed to open the print dialog */
export class PrintBlockedError extends Error {
  constructor() {
    super('window.print was ignored: the page is not allowed to open the print dialog')
    this.name = 'PrintBlockedError'
  }
}

/** The part of a window a print job uses */
export type PrintTarget = Pick<Window, 'addEventListener' | 'removeEventListener' | 'print'>

export interface PrintWaitOptions {
  readonly startTimeoutMs?: number
  readonly dialogTimeoutMs?: number
}

/**
 * Calls `target.print()` and settles when the dialog reports back (`afterprint`). Rejects
 * with `PrintBlockedError` when the job never starts, and with an error when `print` throws
 * or the dialog never reports back. Listeners and timers are always released.
 */
export function waitForPrintDialog(
  target: PrintTarget,
  options: PrintWaitOptions = {},
): Promise<void> {
  const startTimeoutMs = options.startTimeoutMs ?? PRINT_START_TIMEOUT_MS
  const dialogTimeoutMs = options.dialogTimeoutMs ?? PRINT_DIALOG_TIMEOUT_MS
  return new Promise<void>((resolve, reject) => {
    let started = false
    let settled = false
    let startTimer: ReturnType<typeof setTimeout> | null = null
    let dialogTimer: ReturnType<typeof setTimeout> | null = null
    const finish = (error?: Error): void => {
      if (settled) return
      settled = true
      if (startTimer !== null) clearTimeout(startTimer)
      if (dialogTimer !== null) clearTimeout(dialogTimer)
      target.removeEventListener('beforeprint', onBeforePrint)
      target.removeEventListener('afterprint', onAfterPrint)
      if (error) reject(error)
      else resolve()
    }
    function onBeforePrint(): void {
      started = true
      if (startTimer !== null) clearTimeout(startTimer)
      startTimer = null
    }
    function onAfterPrint(): void {
      // a browser that blocks the dialog synchronously still reports neither event
      finish()
    }
    target.addEventListener('beforeprint', onBeforePrint)
    target.addEventListener('afterprint', onAfterPrint)
    startTimer = setTimeout(() => {
      if (!started) finish(new PrintBlockedError())
    }, startTimeoutMs)
    dialogTimer = setTimeout(
      () => finish(new Error('the print dialog never reported completion')),
      dialogTimeoutMs,
    )
    try {
      target.print()
    } catch (error) {
      finish(error instanceof Error ? error : new Error(String(error)))
    }
  })
}

/** Prints this page as it stands; its `@media print` rules decide what reaches the paper. */
export function printPage(options?: PrintWaitOptions): Promise<void> {
  return waitForPrintDialog(window, options)
}

/** @font-face rules for the bundled template fonts, so a printed page sees the faces its text names */
export function templateFontFaceCss(): string {
  return TEMPLATE_FONT_FACE_REGISTRATIONS.map(
    ({ family, file, weight }) =>
      `@font-face { font-family: '${family}'; src: url("${templateFontUrl(file)}"); font-weight: ${weight}; }`,
  ).join('\n')
}

/** `html` with `css` in a style element at the start of its head (after the doctype, never ahead of it) */
export function withLeadingStyle(html: string, css: string): string {
  if (!css) return html
  const style = `<style>\n${css}\n</style>`
  const anchor = /<head\b[^>]*>/i.exec(html) ?? /^\s*<!doctype[^>]*>/i.exec(html)
  const at = anchor ? anchor.index + anchor[0].length : 0
  return html.slice(0, at) + style + html.slice(at)
}

/** Cell fills and slide pictures print as shown, as the desktop's `printBackground` does,
    whatever the dialog's background graphics option says */
const PRINT_COLORS_CSS = '* { -webkit-print-color-adjust: exact; print-color-adjust: exact; }'

function frameLoaded(frame: HTMLIFrameElement): Promise<void> {
  return new Promise<void>((resolve) => {
    frame.addEventListener('load', () => resolve(), { once: true })
  })
}

/** Waits for the frame's pictures and fonts; a picture that fails to decode prints as it can */
async function frameContentReady(doc: Document): Promise<void> {
  await Promise.all(
    [...doc.images].map((img) => (typeof img.decode === 'function' ? img.decode() : null)),
  ).catch(() => undefined)
  await doc.fonts?.ready.catch(() => undefined)
}

/**
 * Prints a complete HTML document (the print document the desktop hands its hidden print
 * window) from a hidden frame. The frame runs no scripts, as the desktop's print window does
 * not; `allow-modals` lets it open the dialog when the page itself may. Template fonts are
 * declared ahead of the document's own styles. The frame is removed once the dialog closes,
 * fails or turns out to be blocked.
 */
export async function printHtmlDocument(html: string, options?: PrintWaitOptions): Promise<void> {
  const frame = document.createElement('iframe')
  frame.setAttribute('sandbox', 'allow-same-origin allow-modals')
  frame.setAttribute('aria-hidden', 'true')
  frame.tabIndex = -1
  // laid out but unseen: a frame without a box (display: none) prints blank in some browsers
  frame.style.cssText =
    'position:fixed;left:0;top:0;width:0;height:0;border:0;visibility:hidden;pointer-events:none'
  const loaded = frameLoaded(frame)
  frame.srcdoc = withLeadingStyle(html, `${templateFontFaceCss()}\n${PRINT_COLORS_CSS}`)
  document.body.appendChild(frame)
  try {
    await loaded
    const win = frame.contentWindow
    const doc = frame.contentDocument
    if (!win || !doc) throw new Error('the print frame did not open')
    await frameContentReady(doc)
    await waitForPrintDialog(win, options)
  } finally {
    frame.remove()
  }
}

/**
 * Ctrl+P (Cmd+P on a Mac) runs `onPrint` instead of the browser printing the editor's screen,
 * as the desktop menu accelerator does. Listens in the capture phase, ahead of the editor.
 */
export function onPrintShortcut(onPrint: () => void): () => void {
  const onKey = (event: KeyboardEvent): void => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return
    if (event.code !== 'KeyP' && event.key.toLowerCase() !== 'p') return
    event.preventDefault()
    event.stopPropagation()
    onPrint()
  }
  window.addEventListener('keydown', onKey, true)
  return () => window.removeEventListener('keydown', onKey, true)
}
