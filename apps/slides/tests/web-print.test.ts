/**
 * Printing on the web page (src/web/print.ts): the rendered slides go to the browser's print
 * dialog laid out by the desktop's own print document, and a page its embed does not let print
 * says so in a way the print dialog can explain.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { PRINT_BLOCKED_ERROR, type PrintSlidesOp } from '../src/shared/ipc'

const printed = vi.hoisted(() => ({
  html: [] as string[],
  outcome: 'printed' as 'printed' | 'blocked' | 'failed',
}))

vi.mock('@seuoffice/web-platform', async () => {
  class PrintBlockedError extends Error {}
  return {
    PrintBlockedError,
    printHtmlDocument: async (html: string) => {
      printed.html.push(html)
      if (printed.outcome === 'blocked') throw new PrintBlockedError('blocked')
      if (printed.outcome === 'failed') throw new Error('the print frame did not open')
    },
  }
})

const { printSlidesOnPage } = await import('../src/web/print')

const op = (over: Partial<PrintSlidesOp> = {}): PrintSlidesOp => ({
  pngsBase64: ['AAAA', 'BBBB', 'CCCC'],
  widthPx: 1600,
  heightPx: 900,
  ...over,
})

const pages = (html: string) => new DOMParser().parseFromString(html, 'text/html')

beforeEach(() => {
  printed.html = []
  printed.outcome = 'printed'
})

describe('printSlidesOnPage', () => {
  it('prints one slide per sheet at the slide ratio', async () => {
    expect(await printSlidesOnPage(op({ frame: true }))).toEqual({ ok: true })
    expect(printed.html).toHaveLength(1)
    const doc = pages(printed.html[0]!)
    const sheets = [...doc.querySelectorAll('.page')]
    expect(sheets.map((s) => s.querySelector('img')?.getAttribute('src'))).toEqual([
      'data:image/png;base64,AAAA',
      'data:image/png;base64,BBBB',
      'data:image/png;base64,CCCC',
    ])
    const css = doc.querySelector('style')?.textContent ?? ''
    // 16:9 at the 7.5in slide height
    expect(css).toContain('@page { size: 13.333in 7.5in; margin: 0; }')
    expect(css).toContain('page-break-after: always')
    expect(css).toContain('.page > img { border: 1px solid #bbb; }')
  })

  it('lays out handouts and notes pages as the desktop does', async () => {
    await printSlidesOnPage(op({ layout: 'handout2', orientation: 'portrait' }))
    const handout = pages(printed.html[0]!)
    expect(handout.querySelectorAll('.page.handout')).toHaveLength(2)
    expect(handout.querySelectorAll('.page.handout .cell')).toHaveLength(3)

    await printSlidesOnPage(op({ layout: 'notes', notes: ['first <b>', '', 'third'] }))
    const notes = pages(printed.html[1]!)
    expect([...notes.querySelectorAll('.page.notes .note')].map((n) => n.textContent)).toEqual([
      'first <b>',
      '',
      'third',
    ])
  })

  it('reports a page whose embed blocks the dialog as blocked', async () => {
    printed.outcome = 'blocked'
    expect(await printSlidesOnPage(op())).toEqual({ ok: false, error: PRINT_BLOCKED_ERROR })
  })

  it('passes on any other failure', async () => {
    printed.outcome = 'failed'
    expect(await printSlidesOnPage(op())).toEqual({
      ok: false,
      error: 'the print frame did not open',
    })
  })
})
