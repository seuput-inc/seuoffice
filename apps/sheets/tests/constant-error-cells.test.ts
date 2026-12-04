/**
 * The sidecar reads an error constant (`t="e"`) and text spelled like an error as the same
 * string. The grid keeps which is which on the cell, so a reader of the cell can tell a formula
 * that passes an error on from one that passes text on.
 */
import type { ICellData } from '@univerjs/core'
import { describe, expect, it } from 'vitest'

import { createEditJournal, recordBulkConstantFill } from '../src/renderer/edit-journal'
import { CELL_LOCKED_KEY } from '../src/renderer/sheet-protection'
import {
  applyJournalOverlay,
  CELL_ERROR_KEY,
  clearReplacedErrorConstants,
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

  // Formula mode keeps an array master's cache as a plain value (its formula stays out of the
  // engine); #FIELD! is no error of the engine's, so the cache counts as usable and was installed
  // as text without the flag
  it('flags an error cache a formula keeps as its value in formula mode', () => {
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
      { startRow: 0, endRow: 0, startColumn: 0, endColumn: 1 },
      [
        {
          row: 0,
          column: 0,
          value: '#FIELD!',
          formula: '=A2:A3.Price',
          arrayRef: 'A1',
          isError: true,
        },
        { row: 0, column: 1, value: '#N/A', formula: '=NA()', isError: true },
      ],
      [],
      [],
      [],
      null,
      true,
    )
    const row = captured[0]!
    expect(row[0]?.f).toBeUndefined()
    expect(row[0]?.custom?.[CELL_ERROR_KEY]).toBe(true)
    // a formula the engine computes is no constant
    expect(row[1]?.f).toBe('=NA()')
    expect(row[1]?.custom?.[CELL_ERROR_KEY]).toBeUndefined()
    expect(reader(row)('A1')).toMatchObject({ value: '#FIELD!', isError: true })
  })
})

describe('a value written over an error constant', () => {
  const flagged = (): ICellData => ({ v: '#REF!', t: 1, custom: { [CELL_ERROR_KEY]: true } })

  it('drops the flag for a typed value, a paste and a clear alike', () => {
    const current = [
      flagged(),
      flagged(),
      flagged(),
      { ...flagged(), custom: { [CELL_ERROR_KEY]: true, [CELL_LOCKED_KEY]: false } },
    ]
    const payload: Record<number, Record<number, ICellData>> = {
      0: {
        0: { v: '#REF!', t: 1 },
        1: { p: { body: { dataStream: 'pasted\r\n' } } } as ICellData,
        2: { v: null, p: null, f: null, si: null },
        3: { f: '=1+1' },
      },
    }
    clearReplacedErrorConstants((_row, column) => current[column], payload)
    expect(payload[0]![0]!.custom).toBeNull()
    expect(payload[0]![1]!.custom).toBeNull()
    expect(payload[0]![2]!.custom).toBeNull()
    expect(payload[0]![3]!.custom).toEqual({ [CELL_LOCKED_KEY]: false })
  })

  it('leaves a style write and a cell without the flag alone', () => {
    const payload: Record<number, Record<number, ICellData>> = {
      0: {
        0: { s: { bl: 1 } },
        1: { v: 'x' },
      },
    }
    const current = [flagged(), { v: 'y' }]
    clearReplacedErrorConstants((_row, column) => current[column], payload)
    expect('custom' in payload[0]![0]!).toBe(false)
    expect('custom' in payload[0]![1]!).toBe(false)
  })

  // Univer's editor writes the value with the custom it copied from the cell: text forced over
  // an error constant ('#REF!) arrived still flagged, and `=A1` saved its cache as the error
  it('drops the flag from a custom the write copied from the cell', () => {
    const payload: Record<number, Record<number, ICellData>> = {
      0: {
        0: { v: '#REF!', t: 1, custom: { [CELL_ERROR_KEY]: true, [CELL_LOCKED_KEY]: false } },
        1: { v: '#N/A', t: 1, custom: { [CELL_ERROR_KEY]: true } },
      },
    }
    const current = [
      { ...flagged(), custom: { [CELL_ERROR_KEY]: true, [CELL_LOCKED_KEY]: false } },
      flagged(),
    ]
    clearReplacedErrorConstants((_row, column) => current[column], payload)
    expect(payload[0]![0]).toEqual({ v: '#REF!', t: 1, custom: { [CELL_LOCKED_KEY]: false } })
    // a pasted error constant too: the save writes the person's write as the text it is
    expect(payload[0]![1]!.custom).toBeNull()
  })

  // A range command may hand every cell of the range one value object: dropping the flag on it
  // in place gave the next cell the custom of the first, and with it the first cell's lock
  it('keeps each cell of a range its own custom when the cells share one value', () => {
    const shared: ICellData = { v: 'typed' }
    const payload: Record<number, Record<number, ICellData>> = { 0: { 0: shared, 1: shared } }
    const current = [
      { ...flagged(), custom: { [CELL_ERROR_KEY]: true, [CELL_LOCKED_KEY]: false } },
      { ...flagged(), custom: { [CELL_ERROR_KEY]: true, [CELL_LOCKED_KEY]: true } },
    ]
    clearReplacedErrorConstants((_row, column) => current[column], payload)
    expect(payload[0]![0]!.custom).toEqual({ [CELL_LOCKED_KEY]: false })
    expect(payload[0]![1]!.custom).toEqual({ [CELL_LOCKED_KEY]: true })
    expect(shared).toEqual({ v: 'typed' })
  })

  // A reload installs the file's cell (the error constant) and replays the session's edit on it
  it('loses the flag when the journal replays an edit over a reloaded cell', () => {
    const cells: ICellData[] = [flagged(), flagged()]
    const write = (column: number, data: ICellData) => {
      const cell: Record<string, unknown> = { ...cells[column] }
      for (const [key, value] of Object.entries(data)) {
        if (value === null) delete cell[key]
        else if (value !== undefined) cell[key] = value
      }
      cells[column] = cell as ICellData
    }
    const worksheet = {
      getSheetId: () => 's1',
      getRange: (_row: number, column: number) => ({
        setValues: (matrix: ICellData[][]) =>
          matrix[0]!.forEach((data, offset) => write(column + offset, data)),
        clearContent: () => write(column, { v: null }),
      }),
      getSheet: () => ({
        getCellRaw: (_row: number, column: number) => cells[column],
        getComposedCellStyle: () => ({}),
      }),
    }
    const journal = createEditJournal()
    journal.cells.set(
      's1',
      new Map([['0:0', { row: 0, column: 0, hasValue: true, value: '#REF!' }]]),
    )
    recordBulkConstantFill(journal, {
      sheetId: 's1',
      startRow: 0,
      endRow: 0,
      startColumn: 1,
      endColumn: 1,
      value: '#N/A',
    })
    applyJournalOverlay(worksheet as never, journal, {
      startRow: 0,
      endRow: 0,
      startColumn: 0,
      endColumn: 1,
    })
    expect(cells[0]).toMatchObject({ v: '#REF!' })
    expect(cells[0]?.custom).toBeUndefined()
    expect(cells[1]).toMatchObject({ v: '#N/A' })
    expect(cells[1]?.custom).toBeUndefined()
  })
})
