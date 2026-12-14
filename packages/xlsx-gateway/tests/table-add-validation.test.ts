import { describe, expect, it } from 'vitest'
import type { SheetTableAddition } from '../src/gateway/xlsx-gateway'
import { TableAddError } from '../src/gateway/xlsx-table-add'
import { MAX_GRID_COLUMNS, MAX_GRID_ROWS } from '../src/shared/grid-bounds'
import { book, save } from './helpers/save-harness'

function addition(overrides: Partial<SheetTableAddition>): SheetTableAddition {
  return {
    sheetName: 'Sheet1',
    area: { startRow: 0, startColumn: 0, endRow: 2, endColumn: 1 },
    name: 'Table1',
    columnNames: ['A', 'B'],
    bandedRows: true,
    ...overrides,
  }
}

async function reject(overrides: Partial<SheetTableAddition>): Promise<void> {
  await expect(save(book(), { tableAdditions: [addition(overrides)] })).rejects.toThrow(
    TableAddError,
  )
}

describe('table addition validation', () => {
  it('rejects names that break the defined-name rules', async () => {
    await reject({ name: 'My Table' })
    await reject({ name: '1Table' })
    await reject({ name: 'A1' })
    await reject({ name: 'R1C1' })
    await reject({ name: 'x'.repeat(256) })
    await reject({ name: '' })
  })

  it('rejects areas outside the worksheet grid', async () => {
    await reject({ area: { startRow: 0, startColumn: 0, endRow: MAX_GRID_ROWS, endColumn: 1 } })
    await reject({
      area: {
        startRow: 0,
        startColumn: MAX_GRID_COLUMNS - 1,
        endRow: 2,
        endColumn: MAX_GRID_COLUMNS,
      },
    })
    await reject({ area: { startRow: -1, startColumn: 0, endRow: 2, endColumn: 1 } })
    await reject({ area: { startRow: 3, startColumn: 0, endRow: 2, endColumn: 1 } })
  })
})
