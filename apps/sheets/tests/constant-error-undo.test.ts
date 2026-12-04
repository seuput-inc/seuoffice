/**
 * The error flag of a file's error constant through Univer's own commands and its own undo and
 * redo: a write over the constant drops the flag, an undo that puts the constant back keeps it.
 * The flag is dropped by the hook the app installs on the command service.
 */
import {
  CellValueType,
  ICommandService,
  IUniverInstanceService,
  LocaleType,
  LogLevel,
  RedoCommand,
  UndoCommand,
  Univer,
  UniverInstanceType,
  type ICellData,
  type Nullable,
  type Workbook,
} from '@univerjs/core'
import { FUniver } from '@univerjs/core/facade'
import { SetRangeValuesCommand, SetRangeValuesMutation, UniverSheetsPlugin } from '@univerjs/sheets'
import '@univerjs/sheets/facade'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

import { formulaCacheValue } from '../src/renderer/formula-values'
import {
  CELL_ERROR_KEY,
  clearErrorConstantsBeforeWrite,
  lazyCellReader,
  modelCellValue,
} from '../src/renderer/univer-sync'

const errorConstant = (): ICellData => ({
  v: '#REF!',
  t: CellValueType.STRING,
  custom: { [CELL_ERROR_KEY]: true },
})

describe('an error constant across Univer commands, undo and redo', () => {
  let univer: Univer
  let commands: ICommandService
  let instances: IUniverInstanceService
  let api: FUniver

  beforeEach(() => {
    univer = new Univer({
      locale: LocaleType.EN_US,
      locales: { [LocaleType.EN_US]: {} },
      logLevel: LogLevel.SILENT,
    })
    univer.registerPlugin(UniverSheetsPlugin)
    univer.createUnit(UniverInstanceType.UNIVER_SHEET, {
      id: 'wb',
      sheetOrder: ['s1'],
      sheets: {
        s1: {
          id: 's1',
          name: 'Sheet1',
          rowCount: 10,
          columnCount: 5,
          cellData: { 0: { 0: errorConstant() } },
        },
      },
    })
    const injector = univer.__getInjector()
    commands = injector.get(ICommandService)
    instances = injector.get(IUniverInstanceService)
    instances.focusUnit('wb')
    api = FUniver.newAPI(univer)
    // what the app installs
    api.addEvent(api.Event.BeforeCommandExecute, (event) => {
      if (event.id !== SetRangeValuesMutation.id) return
      clearErrorConstantsBeforeWrite(
        (subUnitId) => api.getActiveWorkbook()?.getSheetBySheetId(subUnitId)?.getSheet(),
        event.params,
      )
    })
  })

  afterEach(() => univer.dispose())

  const raw = (row: number, column: number): Nullable<ICellData> =>
    instances
      .getUnit<Workbook>('wb', UniverInstanceType.UNIVER_SHEET)!
      .getSheetBySheetId('s1')!
      .getCellRaw(row, column)

  /// the cache a save writes for `=A1` while A1 shows #REF!
  const cacheOfReference = () => {
    const read = lazyCellReader(api.getActiveWorkbook()!.getActiveSheet() as never)
    return formulaCacheValue('=A1', '#REF!', (address) => {
      const cell = read(address)
      return { formula: cell.formula, value: modelCellValue(cell), isError: cell.isError }
    })
  }

  const write = (column: number, value: ICellData) =>
    commands.syncExecuteCommand(SetRangeValuesCommand.id, {
      unitId: 'wb',
      subUnitId: 's1',
      range: { startRow: 0, startColumn: column, endRow: 0, endColumn: column },
      value,
    })

  // Deleting the constant and undoing it put the cell back without its flag: `=A1` then saved
  // its cache as text
  it('keeps the flag of the constant an undo puts back', () => {
    write(0, { v: null })
    expect(raw(0, 0)?.custom?.[CELL_ERROR_KEY]).toBeUndefined()

    commands.syncExecuteCommand(UndoCommand.id)
    expect(raw(0, 0)).toMatchObject({ v: '#REF!', custom: { [CELL_ERROR_KEY]: true } })
    expect(cacheOfReference()).toEqual({ error: '#REF!' })

    commands.syncExecuteCommand(RedoCommand.id)
    expect(raw(0, 0)?.v ?? null).toBeNull()
  })

  it('drops the flag again when a redo puts back the write over the constant', () => {
    // forced text, as Univer's editor writes it: with the custom it copied from the cell
    write(0, { v: '#REF!', t: CellValueType.STRING, custom: { [CELL_ERROR_KEY]: true } })
    expect(raw(0, 0)?.custom?.[CELL_ERROR_KEY]).toBeUndefined()
    expect(cacheOfReference()).toBe('#REF!')

    commands.syncExecuteCommand(UndoCommand.id)
    expect(raw(0, 0)?.custom?.[CELL_ERROR_KEY]).toBe(true)
    commands.syncExecuteCommand(RedoCommand.id)
    expect(raw(0, 0)?.custom?.[CELL_ERROR_KEY]).toBeUndefined()
    expect(cacheOfReference()).toBe('#REF!')
  })
})
