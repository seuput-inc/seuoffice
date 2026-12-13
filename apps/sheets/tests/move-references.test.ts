import { IUniverInstanceService, LocaleType, LogLevel, Univer } from '@univerjs/core'
import { FUniver } from '@univerjs/core/facade'
import { UniverFormulaEnginePlugin } from '@univerjs/engine-formula'
import { UniverSheetsPlugin } from '@univerjs/sheets'
import '@univerjs/sheets/facade'
import { UniverSheetsFormulaPlugin } from '@univerjs/sheets-formula'
import { expect, it } from 'vitest'
import { installMoveReferences } from '../src/renderer/move-references'
import type { UniverRuntime } from '../src/renderer/univer-state'

it('cut follows the moved cells even for absolute and mixed-case references', async () => {
  const univer = new Univer({
    locales: { [LocaleType.EN_US]: {} },
    locale: LocaleType.EN_US,
    logLevel: LogLevel.ERROR,
  })
  univer.registerPlugin(UniverFormulaEnginePlugin)
  univer.registerPlugin(UniverSheetsPlugin)
  univer.registerPlugin(UniverSheetsFormulaPlugin)
  const api = FUniver.newAPI(univer)
  const original = '=A1+$A1+A$1+$A$1+C1'
  const external = "=data!A1+Data!$A$1+'Data'!$A1+A1"
  const book = api.createWorkbook({
    id: 'wb',
    sheetOrder: ['s1', 's2'],
    sheets: {
      s1: {
        id: 's1',
        name: 'Data',
        cellData: { 0: { 0: { v: 5 }, 1: { f: original }, 2: { v: 7 } } },
      },
      s2: { id: 's2', name: 'Other', cellData: { 0: { 1: { f: external } } } },
    },
  })
  univer.__getInjector().get(IUniverInstanceService).focusUnit('wb')
  const patch = installMoveReferences({ univer, univerAPI: api } as unknown as UniverRuntime)
  const read = () => book.getSheets().map((s) => s.getRange('B1').getFormula())
  const expected = ['=C1+$C1+C$1+$C$1+C1', "=data!C1+Data!$C$1+'Data'!$C1+A1"]
  try {
    expect(read()).toEqual([original, external])
    expect(
      await api.executeCommand('sheet.command.move-range', {
        fromUnitId: 'wb',
        fromSubUnitId: 's1',
        toUnitId: 'wb',
        toSubUnitId: 's1',
        fromRange: { startRow: 0, endRow: 0, startColumn: 0, endColumn: 0 },
        toRange: { startRow: 0, endRow: 0, startColumn: 2, endColumn: 2 },
      }),
    ).toBe(true)
    expect(read()).toEqual(expected)
    await api.undo()
    expect(read()).toEqual([original, external])
    await api.redo()
    expect(read()).toEqual(expected)
  } finally {
    patch.dispose()
    univer.dispose()
  }
})
