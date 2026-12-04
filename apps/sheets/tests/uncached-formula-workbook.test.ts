import { afterEach, describe, expect, it } from 'vitest'

import { cellKey } from '../src/renderer/formula-closure'
import { t } from '../src/renderer/i18n/locale'
import {
  activateFormulaClosure,
  recalcFormulaCellKeys,
  truncatedIndexRetiresEngine,
} from '../src/renderer/univer-sync'
import type { LazyWorkbookState } from '../src/renderer/univer-state'

const sheetMeta = (id: string, name: string) => ({
  id,
  name,
  rowCount: 10,
  columnCount: 5,
  tables: [],
  pivotTables: [],
  freeze: null,
  columnWidths: [],
})

function cacheModeState(): LazyWorkbookState {
  return {
    formulaMode: false,
    file: {
      sessionId: 'session-1',
      styles: [],
      sheets: [sheetMeta('sheet-1', 'Dashboard'), sheetMeta('sheet-2', 'Journal')],
    },
    editJournal: { structuralOps: new Map(), cells: new Map() },
    closure: { status: 'idle', pinned: new Map() },
    formulaText: new Map(),
    sharedFormulaGroups: new Map(),
    cachedFormulaValues: new Map(),
    recalc: {
      timer: null,
      generation: 0,
      failures: 0,
      engineOverBudget: false,
      refusal: null,
      refusalNoticed: false,
      formulaCells: new Map(),
      overlay: new Map(),
      follow: new Map(),
      running: false,
      lastRunAt: 0,
    },
  } as unknown as LazyWorkbookState
}

type FormulaCell = { row: number; column: number; formula: string; value?: string | number | null }

/// Sheet 1 has a short complete index; sheet 2 is the 100k+ formula sheet
/// whose index comes back truncated.
function stubDesktopApi(small: FormulaCell[], truncated: FormulaCell[]): void {
  ;(globalThis as { window?: unknown }).window = {
    desktopApi: {
      readWorkbookFormulas: async ({ sheetId }: { sheetId: string }) =>
        sheetId === 'sheet-1'
          ? { truncated: false, indexingComplete: true, cells: small, sharedGroups: [] }
          : { truncated: true, indexingComplete: false, cells: truncated, sharedGroups: [] },
    },
  }
}

const runtime = {
  univerAPI: { getActiveWorkbook: () => ({ getActiveSheet: () => undefined }) },
} as never

describe('truncatedIndexRetiresEngine', () => {
  it('retires the engine once any formula cell carries a cached value', () => {
    expect(
      truncatedIndexRetiresEngine({
        cachedFormulaValues: new Map([['sheet-2', new Map([['0:1', 12]])]]),
      }),
    ).toBe(true)
  })

  it('keeps the engine for a file without a single cached value', () => {
    expect(truncatedIndexRetiresEngine({ cachedFormulaValues: new Map() })).toBe(false)
    expect(
      truncatedIndexRetiresEngine({ cachedFormulaValues: new Map([['sheet-1', new Map()]]) }),
    ).toBe(false)
  })
})

describe('activateFormulaClosure on a 1904 workbook', () => {
  afterEach(() => {
    delete (globalThis as { window?: unknown }).window
  })

  // The closure recomputes formulas in the grid's engine, which counts dates from 1900: the
  // file's own values stay on screen instead, and the person is told why
  it('keeps the file values and says why', async () => {
    const state = cacheModeState()
    ;(state.file as { date1904?: boolean }).date1904 = true
    state.recalc.engineOverBudget = true
    state.recalc.refusal = 'appRecalcDate1904'
    let indexed = 0
    ;(globalThis as { window?: unknown }).window = {
      desktopApi: {
        readWorkbookFormulas: async () => {
          indexed += 1
          return { truncated: false, indexingComplete: true, cells: [], sharedGroups: [] }
        },
      },
    }
    const messages: string[] = []

    await activateFormulaClosure(runtime, { current: state }, (message) => messages.push(message))

    expect(indexed).toBe(0)
    expect(state.closure.status).toBe('unavailable')
    expect(state.recalc.timer).toBeNull()
    expect(messages).toEqual([t('appRecalcDate1904')])
  })
})

describe('activateFormulaClosure over a truncated formula index', () => {
  let state: LazyWorkbookState | null = null

  afterEach(() => {
    if (state?.recalc.timer) clearTimeout(state.recalc.timer)
    state = null
    delete (globalThis as { window?: unknown }).window
  })

  it('leaves the recalc fallback enabled when no formula cell has a cached value', async () => {
    state = cacheModeState()
    stubDesktopApi(
      [{ row: 6, column: 2, formula: 'Journal!B3', value: null }],
      [
        { row: 0, column: 1, formula: 'A1*2', value: null },
        { row: 1, column: 1, formula: 'A2*2' },
      ],
    )

    await activateFormulaClosure(runtime, { current: state }, () => undefined)

    expect(state.closure.status).toBe('unavailable')
    expect(state.recalc.engineOverBudget).toBe(false)
    // the fallback recalc is queued right away, not at the first edit
    expect(state.recalc.timer).not.toBeNull()
  })

  it('retires the engine when the file carries cached values', async () => {
    state = cacheModeState()
    stubDesktopApi(
      [{ row: 6, column: 2, formula: 'Journal!B3', value: 700 }],
      [{ row: 0, column: 1, formula: 'A1*2', value: null }],
    )

    const messages: string[] = []
    await activateFormulaClosure(runtime, { current: state }, (message) => messages.push(message))

    expect(state.closure.status).toBe('unavailable')
    expect(state.recalc.engineOverBudget).toBe(true)
    expect(state.recalc.timer).toBeNull()
    // the session keeps why, and the person is told once
    expect(state.recalc.refusal).toBe('appRecalcTooLarge')
    expect(messages).toEqual([t('appRecalcTooLarge')])
  })

  it('counts caches on the truncated sheet itself', async () => {
    state = cacheModeState()
    stubDesktopApi(
      [{ row: 6, column: 2, formula: 'Journal!B3', value: null }],
      [{ row: 0, column: 1, formula: 'A1*2', value: 4 }],
    )

    await activateFormulaClosure(runtime, { current: state }, () => undefined)

    expect(state.recalc.engineOverBudget).toBe(true)
  })

  it('a size-gated workbook stays over budget regardless of caches', async () => {
    state = cacheModeState()
    state.recalc.engineOverBudget = true
    stubDesktopApi([], [{ row: 0, column: 1, formula: 'A1*2', value: null }])

    await activateFormulaClosure(runtime, { current: state }, () => undefined)

    expect(state.recalc.engineOverBudget).toBe(true)
    expect(state.recalc.timer).toBeNull()
  })
})

describe('recalcFormulaCellKeys over a truncated formula index', () => {
  afterEach(() => {
    delete (globalThis as { window?: unknown }).window
  })

  // Sheet 2's index stops at 100k formulas. Without a single cached value on screen the
  // recalculation is the only source of values, so the formula cells the grid has loaded
  // are recalculated, and the next run looks again as more of the sheet loads.
  it('recalculates the loaded formula cells of an uncached sheet, again on each run', async () => {
    const state = cacheModeState()
    stubDesktopApi([], [{ row: 0, column: 1, formula: 'A1*2', value: null }])
    state.formulaText.set(
      'sheet-2',
      new Map([
        ['40:1', 'A41*2'],
        ['41:1', 'A42*2'],
      ]),
    )

    const first = await recalcFormulaCellKeys(state, 'sheet-2')
    expect(first).toEqual(new Set([cellKey(0, 1), cellKey(40, 1), cellKey(41, 1)]))
    expect(state.recalc.engineOverBudget).toBe(false)

    state.formulaText.get('sheet-2')?.set('90:1', 'A91*2')
    const second = await recalcFormulaCellKeys(state, 'sheet-2')
    expect(second?.has(cellKey(90, 1))).toBe(true)
  })

  it('keeps the cached values of a truncated sheet that has them', async () => {
    const state = cacheModeState()
    stubDesktopApi([], [{ row: 0, column: 1, formula: 'A1*2', value: 4 }])

    expect(await recalcFormulaCellKeys(state, 'sheet-2')).toBeNull()
    expect(state.recalc.engineOverBudget).toBe(true)
    expect(state.recalc.refusal).toBe('appRecalcTooLarge')
  })
})
