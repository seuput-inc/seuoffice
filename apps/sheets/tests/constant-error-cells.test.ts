/**
 * The sidecar reads an error constant (`t="e"`) and text spelled like an error as the same
 * string. The grid keeps which is which on the cell, so a reader of the cell can tell a formula
 * that passes an error on from one that passes text on.
 */
import type { ICellData } from '@univerjs/core'
import { describe, expect, it } from 'vitest'

import {
  CELL_ERROR_KEY,
  lazyCellReader,
  patchWorksheetRangeInner,
} from '../src/renderer/univer-sync'
import type { WorkbookRangeResult } from '../src/shared/desktop-api'

function installed(cells: WorkbookRangeResult['cells']): ICellData[][] {
  let captured: ICellData[][] = []
  const worksheet = {
    getRange: () => ({
      setValues: (matrix: ICellData[][]) => {
        captured = matrix
      },
    }),
    getSheet: () => ({ getMergedCell: () => null, getColumnWidth: () => 64 }),
  }
  patchWorksheetRangeInner(
    worksheet as never,
    undefined,
    { startRow: 0, endRow: 0, startColumn: 0, endColumn: 2 },
    cells,
    [],
    [],
    [],
    null,
    false,
  )
  return captured
}

/// A one-row worksheet holding `cells`, read the way the save and the AI read cells
function reader(cells: ICellData[]) {
  const worksheet = {
    getRange: (address: string) => {
      const cell = cells[address.charCodeAt(0) - 65]
      return {
        getFormula: () => cell?.f ?? '',
        getValue: () => cell?.v ?? null,
        getCellDatas: () => [[cell]],
      }
    },
  }
  return lazyCellReader(worksheet as never)
}

describe('an error constant in the grid', () => {
  it('is told apart from text spelled like an error', () => {
    const row = installed([
      { row: 0, column: 0, value: '#N/A', isError: true },
      { row: 0, column: 1, value: '#N/A' },
      { row: 0, column: 2, value: '#N/A', formula: '=NA()', isError: true },
    ])[0]!
    expect(row[0]?.custom?.[CELL_ERROR_KEY]).toBe(true)
    expect(row[1]?.custom?.[CELL_ERROR_KEY]).toBeUndefined()

    const read = reader(row)
    expect(read('A1')).toMatchObject({ value: '#N/A', isError: true })
    expect(read('B1').isError).toBeUndefined()
  })
})
