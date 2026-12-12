import { expect, it } from 'vitest'
import { sheetOps } from '../src/renderer/sheet-ops'

it('returns independent, numbered worksheets with sparse cells intact across WASM calls', () => {
  const sheet = {
    id: 'source',
    name: 'Sheet1',
    cellData: { 56: { 23: { v: 1.2345678901234567, f: '=A1', s: { bl: 1 } } } },
    rowData: { 56: { h: 30 } },
    mergeData: [{ startRow: 4, endRow: 5, startColumn: 1, endColumn: 2 }],
  }
  const first = sheetOps<typeof sheet>('duplicate', { sheet, id: 'first', names: [sheet.name] })
  expect(first).toEqual({ ...sheet, id: 'first', name: 'Sheet1 (2)' })
  first.cellData[56][23].s.bl = 0
  const second = sheetOps<typeof sheet>('duplicate', {
    sheet,
    id: 'second',
    names: [sheet.name, first.name],
  })
  expect(second.name).toBe('Sheet1 (3)')
  expect(second.cellData[56][23].s.bl).toBe(1)
})

it('keeps the reactor usable after a malformed copy request', () => {
  expect(() => sheetOps('duplicate', [])).toThrow()
  const sheet = { id: 's1', name: 'Data' }
  expect(sheetOps('duplicate', { sheet, names: ['Data'], id: 's2' })).toEqual({
    id: 's2',
    name: 'Data (2)',
  })
})
