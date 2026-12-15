import { describe, expect, it } from 'vitest'

import { DefinedNameError } from '@seuoffice/xlsx-gateway/gateway/xlsx-defined-names'
import { book, save } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

const BOOK = book({
  sheets: [{ name: 'Data' }],
  workbookTail:
    '<definedNames><definedName name="MyName">Data!$A$1</definedName></definedNames><calcPr/>',
})

describe('defined-names scope', () => {
  it('allows a preserved workbook name alongside the same sheet-scoped name', async () => {
    const xml = (
      await save(BOOK, {
        definedNamesState: {
          names: [{ name: 'MyName', formula: 'Data!$B$1', sheetIndex: 0 }],
          preserveNames: ['MyName'],
        },
      })
    ).workbook()
    expect(xml).toContain('<definedName name="MyName">Data!$A$1</definedName>')
    expect(xml).toContain('<definedName name="MyName" localSheetId="0">Data!$B$1</definedName>')
  })

  it('still rejects a preserved name in the same scope', async () => {
    await expect(
      save(BOOK, {
        definedNamesState: {
          names: [{ name: 'MyName', formula: 'Data!$B$1' }],
          preserveNames: ['MyName'],
        },
      }),
    ).rejects.toThrow(DefinedNameError)
  })
})
