import { describe, expect, it } from 'vitest'

import { t } from '../src/renderer/i18n/locale'
import {
  RECALC_MAX_FILE_BYTES,
  RECALC_MAX_GRID_CELLS,
  queueFormulaRecalc,
  recalcOverBudgetAtOpen,
  recalcRefusalAtOpen,
} from '../src/renderer/univer-sync'
import type { LazyWorkbookState, RecalcRefusal } from '../src/renderer/univer-state'

describe('recalcOverBudgetAtOpen', () => {
  it('disables the IronCalc fallback past the byte cap', () => {
    expect(recalcOverBudgetAtOpen(RECALC_MAX_FILE_BYTES + 1, 1000)).toBe(true)
    // the 133MB formula-heavy upload class
    expect(recalcOverBudgetAtOpen(133 * 1024 * 1024, 1000)).toBe(true)
  })

  it('disables it past the grid-cell cap even for small files', () => {
    // the 31MB / 88k×99 pure-data supplier class that burned ~4GB at open
    expect(recalcOverBudgetAtOpen(31 * 1024 * 1024, 88_000 * 99)).toBe(true)
    expect(recalcOverBudgetAtOpen(undefined, RECALC_MAX_GRID_CELLS + 1)).toBe(true)
  })

  it('keeps the fallback for normal streamed files and sessions without a size', () => {
    expect(recalcOverBudgetAtOpen(RECALC_MAX_FILE_BYTES, RECALC_MAX_GRID_CELLS)).toBe(false)
    expect(recalcOverBudgetAtOpen(undefined, 200_000)).toBe(false)
  })
})

describe('recalcRefusalAtOpen', () => {
  // The engine counts dates from 1900: in a 1904 workbook every date it computes is 1462 days
  // off, however few cells the workbook has
  it('refuses a 1904 workbook of any size', () => {
    expect(recalcRefusalAtOpen(10_000, 100, true)).toBe('appRecalcDate1904')
    expect(recalcRefusalAtOpen(10_000, 100, false)).toBeNull()
    expect(recalcRefusalAtOpen(RECALC_MAX_FILE_BYTES + 1, 100, false)).toBe('appRecalcTooLarge')
  })
})

describe('a recalculation refused for the session', () => {
  function refusedState(refusal: RecalcRefusal): LazyWorkbookState {
    return {
      formulaMode: false,
      closure: { status: 'unavailable' },
      editJournal: { structuralOps: new Map(), cells: new Map() },
      recalc: { timer: null, failures: 0, engineOverBudget: true, refusal, refusalNoticed: false },
    } as unknown as LazyWorkbookState
  }

  // The open's size gate refuses before any run: the queue returns at once, and the person
  // is told why as when the host refuses a run
  it('says why once when the queue declines a workbook the open found too large', () => {
    const state = refusedState('appRecalcTooLarge')
    const messages: string[] = []
    const ref = { current: state }
    queueFormulaRecalc({} as never, ref, (message) => messages.push(message))
    queueFormulaRecalc({} as never, ref, (message) => messages.push(message))
    expect(messages).toEqual([t('appRecalcTooLarge')])
    expect(state.recalc.timer).toBeNull()
  })
})
