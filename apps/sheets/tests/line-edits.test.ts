import { describe, expect, it } from 'vitest'
import {
  createEditJournal,
  recordSetRangeValues,
  toSaveEdits,
  toSaveStructuralOps,
} from '../src/renderer/edit-journal'
import { recordLineEdit } from '../src/renderer/line-edits'

describe('formula references across structural edits', () => {
  it('keeps pending formulas in screen coordinates even if the grid has evicted them', () => {
    const journal = createEditJournal()
    recordSetRangeValues(journal, 'a', { 4: { 1: { f: '=SUM($A$2:A4)' } } })
    recordSetRangeValues(journal, 'b', { 0: { 0: { f: '=Data!B5+B5' } } })
    recordLineEdit(journal, 'a', { kind: 'insert-rows', index: 2, count: 3 }, 'Data')
    expect(toSaveEdits(journal)).toMatchObject([
      { sheetId: 'a', row: 7, column: 1, formula: '=SUM($A$2:A7)' },
      { sheetId: 'b', row: 0, column: 0, formula: '=Data!B8+B5' },
    ])

    // Loaded cells can also receive a subsequent explicit formula rewrite
    // from the grid. Its coordinates and references are already final.
    recordSetRangeValues(journal, 'a', { 7: { 1: { f: '=SUM($A$2:A7)' } } })
    expect(toSaveEdits(journal)[0]?.formula).toBe('=SUM($A$2:A7)')
    recordLineEdit(journal, 'a', { kind: 'remove-rows', index: 2, count: 3 }, 'Data')
    expect(toSaveStructuralOps(journal)).toEqual([])
    expect(toSaveEdits(journal)).toMatchObject([
      { sheetId: 'a', row: 4, column: 1, formula: '=SUM($A$2:A4)' },
      { sheetId: 'b', row: 0, column: 0, formula: '=Data!B5+B5' },
    ])
  })

  it('does not replay a previous insertion on a later formula write', () => {
    const journal = createEditJournal()
    recordLineEdit(journal, 'a', { kind: 'insert-cols', index: 1, count: 2 }, 'Data')
    recordSetRangeValues(journal, 'a', { 3: { 0: { f: '=SUM(C:D)' } } })
    recordLineEdit(journal, 'a', { kind: 'remove-cols', index: 3, count: 1 }, 'Data')
    expect(toSaveEdits(journal)[0]?.formula).toBe('=SUM(C:C)')
  })
})
