import { describe, expect, it } from 'vitest'
import { xlsxBufferFromSheets } from '../src/gateway/csv-import-xlsx'
import {
  createBufferEntrySource,
  planCellEditsToXlsx,
  type EntrySource,
} from '../src/gateway/xlsx-gateway'

// A source that extracts each entry into one shared slot (the web engine's
// /save) cannot serve two reads at once: the planner must ask one at a time.
function oneReadAtATime(source: EntrySource): EntrySource {
  let reading = 0
  const exclusive = async <T>(read: () => Promise<T>): Promise<T> => {
    if (reading > 0) throw new Error('two reads overlapped')
    reading += 1
    try {
      // a turn of the event loop, as an engine command takes
      await new Promise((resolve) => setTimeout(resolve, 1))
      return await read()
    } finally {
      reading -= 1
    }
  }
  return {
    paths: () => source.paths(),
    has: (path) => source.has(path),
    readText: (path) => exclusive(() => source.readText(path)),
    canPatch: () => exclusive(async () => true),
    containsText: (path, needle) =>
      exclusive(async () => (await source.readText(path)).includes(needle)),
  }
}

describe('the save planner over an entry source', () => {
  it('reads one entry at a time', async () => {
    const book = await xlsxBufferFromSheets([
      { name: 'Data', rows: [['a', 'b']] },
      { name: 'More', rows: [['c']] },
    ])
    const source = oneReadAtATime(await createBufferEntrySource(book))
    const plan = await planCellEditsToXlsx(source, [
      { sheetName: 'Data', row: 1, column: 0, writeValue: true, cell: { value: 'x' } },
      { sheetName: 'More', row: 1, column: 0, writeValue: true, cell: { value: 'y' } },
    ])
    expect(plan.replaced.get('xl/worksheets/sheet1.xml')).toContain('x')
    expect(plan.replaced.get('xl/worksheets/sheet2.xml')).toContain('y')
  })
})
