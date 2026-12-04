import { beforeEach, describe, expect, it } from 'vitest'
import { ObjectMatrix, type ICellData } from '@univerjs/core'
import type { CellState } from '@seuoffice/xlsx-gateway/domain/workbook.types'
import {
  clearVerifiedFormulaValues,
  formulaTargetsFromOps,
  hasUncomputedFormulaCells,
  rememberFormulaValue,
  verifiedFormulaValues,
} from '../src/renderer/formula-values'

const reader =
  (cells: Record<string, Record<string, CellState>>) => (addresses: string[], sheetId: string) => {
    const sheet = cells[sheetId]
    if (!sheet) throw new Error(`no sheet ${sheetId}`)
    return Object.fromEntries(addresses.filter((a) => a in sheet).map((a) => [a, sheet[a]!]))
  }

describe('formulaTargetsFromOps', () => {
  it('keeps only set_formula ops, once per cell', () => {
    const ops = [
      { op: 'set_cell', sheetId: 's1', address: 'A1', value: 5 },
      { op: 'set_formula', sheetId: 's1', address: 'B1', formula: '=A1*2' },
      { op: 'set_formula', sheetId: 's1', address: 'B1', formula: '=A1*3' },
      { op: 'set_formula', sheetId: 's1', address: 'C1', formula: 'A1' },
    ]
    expect(formulaTargetsFromOps(ops)).toEqual([{ sheetId: 's1', address: 'B1' }])
  })
})

describe('verifiedFormulaValues', () => {
  beforeEach(() => clearVerifiedFormulaValues())

  // The grid's engine types any value spelled like an error as one, so text a formula passes
  // on would be cached t="e" where Excel caches t="str"
  it("keeps a formula's text result that spells an error as text", () => {
    rememberFormulaValue('s1', 'A1', { formula: '="#N/A"' })
    rememberFormulaValue('s1', 'A2', { formula: '=Sheet2!B4' })
    rememberFormulaValue('s1', 'A3', { formula: '=IF(B1>0,"#VALUE!",1)' })
    rememberFormulaValue('s1', 'A4', { formula: '=NA()' })
    const read = reader({
      s1: {
        A1: { value: '#N/A', formula: '="#N/A"' },
        A2: { value: '#N/A', formula: '=Sheet2!B4' },
        A3: { value: '#VALUE!', formula: '=IF(B1>0,"#VALUE!",1)' },
        A4: { value: '#N/A', formula: '=NA()' },
      },
    })
    expect(verifiedFormulaValues(read)).toEqual([
      { sheetId: 's1', row: 0, column: 0, value: '#N/A' },
      { sheetId: 's1', row: 3, column: 0, value: { error: '#N/A' } },
    ])
  })

  // `=A1` and `=T(A1)` over a cell that holds the text "#N/A" pass that text on: Excel caches
  // it t="str", and an error cache would turn a label into an error for every reader
  it('keeps text a formula passes on from another cell as text', () => {
    rememberFormulaValue('s1', 'B1', { formula: '=T(A1)' })
    rememberFormulaValue('s1', 'B2', { formula: '=A1' })
    rememberFormulaValue('s1', 'B3', { formula: '=$B$2' })
    rememberFormulaValue('s1', 'B4', { formula: '=A4' })
    rememberFormulaValue('s1', 'B5', { formula: '=t( A9 )' })
    const read = reader({
      s1: {
        A1: { value: '#N/A' },
        A4: { value: '#N/A', formula: '=NA()' },
        B1: { value: '#N/A', formula: '=T(A1)' },
        B2: { value: '#N/A', formula: '=A1' },
        B3: { value: '#N/A', formula: '=$B$2' },
        B4: { value: '#N/A', formula: '=A4' },
        B5: { value: '#N/A', formula: '=t( A9 )' },
      },
    })
    expect(verifiedFormulaValues(read)).toEqual([
      { sheetId: 's1', row: 0, column: 1, value: '#N/A' },
      { sheetId: 's1', row: 1, column: 1, value: '#N/A' },
      // through a formula that itself passes the text on
      { sheetId: 's1', row: 2, column: 1, value: '#N/A' },
      // the source is the error itself, so the error passes on
      { sheetId: 's1', row: 3, column: 1, value: { error: '#N/A' } },
      // B5's source (A9) is not in the grid: no cache, the forced recalculation fills it
    ])
  })

  // An error constant (t="e") reads as the same "#N/A" as text; passed on, it stays an error,
  // as Excel caches it, never text
  it('keeps an error a formula passes on from an error constant as an error', () => {
    rememberFormulaValue('s1', 'B1', { formula: '=T(A1)' })
    rememberFormulaValue('s1', 'B2', { formula: '=A1' })
    rememberFormulaValue('s1', 'B3', { formula: '=B2' })
    const read = reader({
      s1: {
        A1: { value: '#N/A', isError: true },
        B1: { value: '#N/A', formula: '=T(A1)' },
        B2: { value: '#N/A', formula: '=A1' },
        B3: { value: '#N/A', formula: '=B2' },
      },
    })
    expect(verifiedFormulaValues(read)).toEqual([
      { sheetId: 's1', row: 0, column: 1, value: { error: '#N/A' } },
      { sheetId: 's1', row: 1, column: 1, value: { error: '#N/A' } },
      { sheetId: 's1', row: 2, column: 1, value: { error: '#N/A' } },
    ])
  })

  // Excel's data-type and dynamic-array codes the grid's engine has no type for reach a formula
  // only as the string of the cell it passes on
  it('caches an error code the engine has no type for by the kind of the cell passing it on', () => {
    rememberFormulaValue('s1', 'B1', { formula: '=A1' })
    rememberFormulaValue('s1', 'B2', { formula: '=T(A2)' })
    rememberFormulaValue('s1', 'B3', { formula: '=A3' })
    rememberFormulaValue('s1', 'B4', { formula: '=IF(TRUE,A1)' })
    const read = reader({
      s1: {
        A1: { value: '#FIELD!', isError: true },
        A2: { value: '#GETTING_DATA', isError: true },
        A3: { value: '#BLOCKED!' },
        B1: { value: '#FIELD!', formula: '=A1' },
        B2: { value: '#GETTING_DATA', formula: '=T(A2)' },
        B3: { value: '#BLOCKED!', formula: '=A3' },
        B4: { value: '#FIELD!', formula: '=IF(TRUE,A1)' },
      },
    })
    expect(verifiedFormulaValues(read)).toEqual([
      { sheetId: 's1', row: 0, column: 1, value: { error: '#FIELD!' } },
      { sheetId: 's1', row: 1, column: 1, value: { error: '#GETTING_DATA' } },
      { sheetId: 's1', row: 2, column: 1, value: '#BLOCKED!' },
    ])
  })

  it('writes the live value, not the one observed when the batch settled', () => {
    rememberFormulaValue('s1', 'B1', { formula: '=A1*2' })
    const read = reader({ s1: { B1: { value: 14, formula: '=A1*2' } } })
    expect(verifiedFormulaValues(read)).toEqual([{ sheetId: 's1', row: 0, column: 1, value: 14 }])
  })

  it('drops a cell whose formula changed, is unsettled, or whose sheet is gone', () => {
    rememberFormulaValue('s1', 'B1', { formula: '=A1*2' })
    rememberFormulaValue('s1', 'B2', { formula: '=A1' })
    rememberFormulaValue('gone', 'A1', { formula: '=1' })
    const read = reader({
      s1: { B1: { value: 7, formula: '=A1*3' }, B2: { value: null, formula: '=A1' } },
    })
    expect(verifiedFormulaValues(read)).toEqual([])
  })

  it('prefers the raw model value, maps Excel errors and skips the engine failure literal', () => {
    rememberFormulaValue('s1', 'A1', { formula: '=TODAY()' })
    rememberFormulaValue('s1', 'A2', { formula: '=1/0' })
    rememberFormulaValue('s1', 'A3', { formula: '=NOSUCHFN()' })
    const read = reader({
      s1: {
        A1: { value: '2026-09-17', formula: '=TODAY()', rawValue: 46282 },
        A2: { value: '#DIV/0!', formula: '=1/0' },
        A3: { value: '#ERROR!', formula: '=NOSUCHFN()' },
      },
    })
    expect(verifiedFormulaValues(read)).toEqual([
      { sheetId: 's1', row: 0, column: 0, value: 46282 },
      { sheetId: 's1', row: 1, column: 0, value: { error: '#DIV/0!' } },
    ])
  })
})

describe('hasUncomputedFormulaCells', () => {
  const matrix = (cells: Record<number, Record<number, ICellData>>) =>
    new ObjectMatrix<ICellData>(cells)

  it('reports a formula cell installed without a value (plain arithmetic, recomputed on open)', () => {
    expect(
      hasUncomputedFormulaCells(matrix({ 0: { 0: { v: 1 }, 1: { v: 2 }, 3: { f: '=A1+B1' } } })),
    ).toBe(true)
  })

  it('reports a shared-formula follower without a value', () => {
    expect(hasUncomputedFormulaCells(matrix({ 1: { 3: { si: 'abc' } } }))).toBe(true)
  })

  it('is settled once every formula cell holds a result, empty text and errors included', () => {
    expect(
      hasUncomputedFormulaCells(
        matrix({
          0: { 0: { v: 1 }, 3: { f: '=A1+B1', v: 3 } },
          1: { 3: { f: '=IF(A1,"","x")', v: '' } },
          2: { 3: { f: '=1/0', v: '#DIV/0!' } },
        }),
      ),
    ).toBe(false)
  })

  it('ignores plain values and empty sheets', () => {
    expect(hasUncomputedFormulaCells(matrix({ 0: { 0: { v: 'a' }, 1: {} } }))).toBe(false)
    expect(hasUncomputedFormulaCells(matrix({}))).toBe(false)
  })
})
