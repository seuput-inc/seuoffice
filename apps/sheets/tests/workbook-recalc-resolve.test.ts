import { describe, expect, it } from 'vitest'

import { recalcResultForRenderer } from '../src/main/workbook-recalc-resolve'
import { overlayCellFromRecalc } from '../src/renderer/univer-sync'

const sheetNames = new Map([['sheet-1', 'Data']])

/// The cells as the engine's recalc_cells serializes them (recalc.rs RecalcCell)
const engineAnswer = {
  cells: [
    {
      sheet: 'Data',
      row: 0,
      column: 2,
      formatted: 'TRUE',
      boolean: true,
      isError: false,
      isFormula: true,
    },
    {
      sheet: 'Data',
      row: 1,
      column: 2,
      formatted: '12',
      number: 12,
      isError: false,
      isFormula: true,
    },
    { sheet: 'Data', row: 2, column: 2, formatted: '#DIV/0!', isError: true, isFormula: true },
  ],
  cached: false,
}

describe('recalcResultForRenderer', () => {
  it('keeps every cell of an answer that holds a boolean result', () => {
    const result = recalcResultForRenderer(sheetNames, engineAnswer)
    expect(result.cells).toEqual([
      { sheetId: 'sheet-1', row: 0, column: 2, formatted: 'TRUE', boolean: true, isFormula: true },
      { sheetId: 'sheet-1', row: 1, column: 2, formatted: '12', number: 12, isFormula: true },
      {
        sheetId: 'sheet-1',
        row: 2,
        column: 2,
        formatted: '#DIV/0!',
        isError: true,
        isFormula: true,
      },
    ])
  })
})

describe('overlayCellFromRecalc', () => {
  it('shows and saves a boolean result as a boolean, not as its text', () => {
    const [boolean, number, error] = recalcResultForRenderer(sheetNames, engineAnswer).cells
    expect(overlayCellFromRecalc(boolean!)).toEqual({ v: true })
    expect(overlayCellFromRecalc(number!)).toEqual({ v: 12 })
    expect(overlayCellFromRecalc(error!)).toEqual({ v: '#DIV/0!', isError: true })
  })
})
