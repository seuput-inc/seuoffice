import { describe, expect, it } from 'vitest'
import { handleRibbonCommand, type RibbonCommandContext } from '../src/renderer/ribbon-actions'

describe('ribbon line edits on a B3:D4 selection', () => {
  const selection = {
    getRow: () => 2,
    getColumn: () => 1,
    getHeight: () => 2,
    getWidth: () => 3,
  }

  const dimensions = { getMaxRows: () => 100, getMaxColumns: () => 26 }

  it.each(['insert', 'delete'])('%s covers every selected line of an opened workbook', (action) => {
    const edits: unknown[] = []
    const ctx = {
      univerRef: {
        current: {
          univerAPI: {
            getActiveWorkbook: () => ({
              getActiveSheet: () => ({ ...dimensions, getSheetId: () => 'data' }),
              getActiveRange: () => selection,
            }),
          },
        },
      },
      lazyWorkbookRef: { current: {} },
      runOps: (ops: unknown[]) => edits.push(...ops),
    } as unknown as RibbonCommandContext
    handleRibbonCommand(ctx, action + '-row-here')
    handleRibbonCommand(ctx, action + '-col-here')
    expect(edits).toEqual([
      { op: action + '_rows', sheetId: 'data', row: 3, count: 2 },
      { op: action + '_cols', sheetId: 'data', column: 'B', count: 3 },
    ])
  })

  it.each(['insert', 'delete'])('%s covers every selected line of a new workbook', (action) => {
    const rows = ['1', '2', '3', '4', '5']
    const cols = ['A', 'B', 'C', 'D', 'E']
    const insert = (lines: string[]) => (start: number, count: number) =>
      lines.splice(start, 0, ...Array<string>(count).fill(''))
    const sheet = {
      ...dimensions,
      insertRowsBefore: insert(rows),
      insertColumnsBefore: insert(cols),
      deleteRows: rows.splice.bind(rows),
      deleteColumns: cols.splice.bind(cols),
    }
    const ctx = {
      univerRef: {
        current: {
          univerAPI: {
            getActiveWorkbook: () => ({
              getActiveSheet: () => sheet,
              getActiveRange: () => selection,
            }),
          },
        },
      },
      lazyWorkbookRef: { current: null },
    } as unknown as RibbonCommandContext
    handleRibbonCommand(ctx, action + '-row-here')
    handleRibbonCommand(ctx, action + '-col-here')
    expect(rows).toEqual(action === 'insert' ? ['1', '2', '', '', '3', '4', '5'] : ['1', '2', '5'])
    expect(cols).toEqual(action === 'insert' ? ['A', '', '', '', 'B', 'C', 'D', 'E'] : ['A', 'E'])
  })
})
