import { describe, expect, it } from 'vitest'

import { PageSetupError } from '@seuoffice/xlsx-gateway/gateway/xlsx-page-setup'
import { book, save } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

const titles = async (printTitles: string, workbookTail = ''): Promise<string> =>
  (
    await save(book({ workbookTail }), { pageSetupStates: [{ sheetName: 'Sheet1', printTitles }] })
  ).workbook()

/// The `<definedNames>` (and what follows) of a saved workbook, to save on top of.
const tailOf = (workbook: string): string =>
  workbook.slice(
    workbook.indexOf('</sheets>') + '</sheets>'.length,
    workbook.lastIndexOf('</workbook>'),
  )

describe('print titles columns', () => {
  it('writes column spans and combined row+column titles', async () => {
    const cols = await titles('A:A')
    expect(cols).toContain("'Sheet1'!$A:$A")
    const both = await titles('A:B,1:3')
    expect(both).toContain("'Sheet1'!$A:$B,'Sheet1'!$1:$3")
  })

  it('keeps stored columns when setting rows', async () => {
    const withCols = await titles('A:A')
    const merged = await titles('1:2', tailOf(withCols))
    expect(merged).toContain("'Sheet1'!$A:$A")
    expect(merged).toContain("'Sheet1'!$1:$2")
  })

  it('rejects reversed and mixed spans', async () => {
    for (const spans of ['3:1', 'B:A', 'A:3']) {
      await expect(titles(spans)).rejects.toThrow(PageSetupError)
    }
  })
})
