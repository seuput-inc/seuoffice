// @vitest-environment jsdom
/**
 * Printing on the web page: the laid-out print document goes to the browser's print dialog
 * (src/web/print.ts), and a page its embed does not let print keeps the print dialog open with
 * the reason instead of a bare failure.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { NO_REDACTIONS } from '../src/renderer/ai/redact'
import { createEditJournal } from '../src/renderer/edit-journal'
import { setModuleLang } from '../src/renderer/i18n/locale'
import { createPrintPreviewHost, type PageLayoutContext } from '../src/renderer/page-layout-actions'
import { PRINT_BLOCKED_ERROR } from '../src/shared/desktop-api'
import type { LazyWorkbookState, UniverRuntime } from '../src/renderer/univer-state'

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

const { printOnPage } = await import('../src/web/print')

beforeEach(() => {
  printed.html = []
  printed.outcome = 'printed'
})

describe('printOnPage', () => {
  it('hands the print document to the browser dialog as it is', async () => {
    const html = '<!doctype html><html><head><style>@page { size: A4 landscape }</style></head>'
    expect(await printOnPage(html)).toEqual({ ok: true })
    expect(printed.html).toEqual([html])
  })

  it('reports a blocked dialog and other failures apart', async () => {
    printed.outcome = 'blocked'
    expect(await printOnPage('<p>x</p>')).toEqual({ ok: false, error: PRINT_BLOCKED_ERROR })
    printed.outcome = 'failed'
    expect(await printOnPage('<p>x</p>')).toEqual({
      ok: false,
      error: 'the print frame did not open',
    })
  })
})

describe('the print dialog on a page that may not print', () => {
  const printWorkbook = vi.fn()

  beforeEach(() => {
    setModuleLang('en')
    printWorkbook.mockReset()
    vi.stubGlobal('window', {
      desktopApi: {
        printWorkbook,
        readWorkbookRange: vi.fn().mockResolvedValue({
          cells: [],
          rows: [],
          indexingComplete: true,
          indexedThroughRow: 1,
          sheetProtection: null,
          rowBreaks: [],
          colBreaks: [],
          pageSetup: null,
          protectedRanges: [],
        }),
      },
    })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  function host() {
    const worksheet = {
      getSheetId: () => 'sheet-1',
      getSheetName: () => 'Sheet1',
      getLastRow: () => 1,
      getLastColumn: () => 1,
      getRowHeight: () => 20,
      getColumnWidth: () => 100,
      getMergedRanges: () => [],
      getRange: () => ({
        getValues: () => [['A1']],
        getDisplayValues: () => [['A1']],
        getCellStyleData: () => null,
      }),
      getMaxRows: () => 10,
      getMaxColumns: () => 10,
      isSheetHidden: () => false,
      activate: () => undefined,
    }
    const workbook = {
      getActiveSheet: () => worksheet,
      getActiveRange: () => null,
      getSheets: () => [worksheet],
      getSheetBySheetId: () => worksheet,
      getSnapshot: () => ({ sheets: {} }),
    }
    const state = {
      file: {
        name: 'book.xlsx',
        sessionId: 'session-1',
        sheets: [{ id: 'sheet-1', name: 'Sheet1' }],
        visuals: [],
      },
      flags: { preloadComplete: true, preloadRunning: false },
      editJournal: createEditJournal(),
      sheetFilePageSetups: new Map(),
      sheetPageBreaks: new Map(),
      sheetProtections: new Map(),
      sheetProtectedRanges: new Map(),
    } as unknown as LazyWorkbookState
    const ctx = {
      univerRef: {
        current: { univerAPI: { getActiveWorkbook: () => workbook } } as unknown as UniverRuntime,
      },
      lazyWorkbookRef: { current: state as LazyWorkbookState | null },
      setMessage: vi.fn(),
      setPendingEdits: vi.fn(),
      requestVisualInstall: vi.fn(),
      runOps: () => Promise.reject(new Error('page layout ops are not used here')),
      redactions: () => NO_REDACTIONS,
      requestSaveAs: vi.fn(),
    } as PageLayoutContext
    return createPrintPreviewHost(ctx)!
  }

  const output = { deviceName: null, copies: 1, collate: true, pages: null }

  it('keeps the dialog open with the reason', async () => {
    printWorkbook.mockResolvedValue({ ok: false, error: PRINT_BLOCKED_ERROR })
    const preview = host()
    const job = await preview.buildJob('active', {})
    await expect(preview.print(job, output)).rejects.toThrow(
      'This view cannot open the print dialog.',
    )
    // the page's own laid-out document is what goes to the print
    expect(printWorkbook.mock.calls[0]?.[0]?.html).toContain('A1')
  })

  it('still tells a sent job and a failed one by their messages', async () => {
    const preview = host()
    const job = await preview.buildJob('active', {})
    printWorkbook.mockResolvedValue({ ok: true })
    expect(await preview.print(job, output)).toBe('Sent to the printer.')
    printWorkbook.mockResolvedValue({ ok: false, error: 'printer on fire' })
    await expect(preview.print(job, output)).resolves.toBe('Unable to print.')
  })
})
