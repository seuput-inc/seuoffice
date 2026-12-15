import { expect, it } from 'vitest'

import { SharedFormulaLookup, indexedFormulas } from '../src/renderer/shared-formula-index'

it('preserves row-major and sparse order across different masters and protects literal references', () => {
  const lookup = new SharedFormulaLookup([
    {
      si: 1,
      row: 1,
      column: 1,
      formula: `=SUM($B2:C$5,A:C,$1:3,"A1",Table1[[#Headers],[Q1]],'Bob''s'!B2)`,
      range: { startRow: 0, endRow: 1, startColumn: 0, endColumn: 1 },
    },
    {
      si: 2,
      row: 2,
      column: 0,
      formula: '=C3+$A$1',
      cells: [
        [8, 2],
        [3, 0],
      ],
    },
  ])
  expect(indexedFormulas([], lookup)).toStrictEqual([
    {
      row: 0,
      column: 0,
      formula: `=SUM($B1:B$5,#REF!,$1:2,"A1",Table1[[#Headers],[Q1]],'Bob''s'!A1)`,
    },
    {
      row: 0,
      column: 1,
      formula: `=SUM($B1:C$5,A:C,$1:2,"A1",Table1[[#Headers],[Q1]],'Bob''s'!B1)`,
    },
    {
      row: 1,
      column: 0,
      formula: `=SUM($B2:B$5,#REF!,$1:3,"A1",Table1[[#Headers],[Q1]],'Bob''s'!A2)`,
    },
    { row: 8, column: 2, formula: '=E9+$A$1' },
    { row: 3, column: 0, formula: '=C4+$A$1' },
  ])
})
