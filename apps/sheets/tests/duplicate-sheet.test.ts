// @vitest-environment jsdom
import { expect, it } from 'vitest'
import { installSheetDuplication } from '../src/renderer/duplicate-sheet'
import { bootWorkbook, cellOf, setCell } from './univer-workbook'
import { createSheetTabActions } from '../src/renderer/sheet-tab-actions'

it('places a copy before the chosen tab and undoes and redoes the whole copy in one step', async () => {
  const runtime = bootWorkbook()
  installSheetDuplication(runtime)
  const actions = createSheetTabActions({
    univerRef: { current: runtime },
    lazyWorkbookRef: { current: null },
    notify: () => {},
  })
  await actions.moveOrCopy(['sheet-1'], 'sheet-1', true)
  const names = () => actions.listSheets().map((sheet) => sheet.name)
  expect(names()).toEqual(['Sheet1 (2)', 'Sheet1'])
  const copy = actions.activeSheetId()!
  expect(cellOf(runtime, 'A1')).toBe(10)
  await runtime.univerAPI.undo()
  expect(names()).toEqual(['Sheet1'])
  await runtime.univerAPI.redo()
  expect(names()).toEqual(['Sheet1 (2)', 'Sheet1'])
  expect(actions.activeSheetId()).toBe(copy)
  setCell(runtime, 'A1', 55)
  await actions.activate('sheet-1')
  expect(cellOf(runtime, 'A1')).toBe(10)
  await actions.activate(copy)
  expect(cellOf(runtime, 'A1')).toBe(55)
})

it('keeps removal undoable when the sheet contains over 6000 populated rows', async () => {
  const runtime = bootWorkbook()
  installSheetDuplication(runtime)
  const wb = runtime.univerAPI.getActiveWorkbook()!
  const sheet = wb.getActiveSheet()
  sheet.setRowCount(6001)
  sheet.getRange('A1:A6001').setValues(Array.from({ length: 6001 }, (_, row) => [row * 10]))
  const copy = wb.duplicateSheet(sheet)
  expect(copy.getRange('A6001').getValue()).toBe(60000)
  wb.deleteSheet(copy)
  expect(wb.getSheets()).toHaveLength(1)
  await runtime.univerAPI.undo()
  expect(wb.getSheets()).toHaveLength(2)
  expect(wb.getSheetBySheetId(copy.getSheetId())?.getRange('A6001').getValue()).toBe(60000)
  await runtime.univerAPI.redo()
  expect(wb.getSheets()).toHaveLength(1)
  await runtime.univerAPI.undo()
  await runtime.univerAPI.undo()
  expect(wb.getSheets()).toHaveLength(1)
  await runtime.univerAPI.redo()
  expect(wb.getSheetBySheetId(copy.getSheetId())?.getRange('A6001').getValue()).toBe(60000)
})

it('surfaces a command exception instead of leaving the tab menu silent', async () => {
  const runtime = bootWorkbook()
  const messages: string[] = []
  const actions = createSheetTabActions({
    univerRef: { current: runtime },
    lazyWorkbookRef: { current: null },
    notify: (message) => messages.push(message),
  })
  runtime.univerAPI.executeCommand = async () => {
    throw new Error('cannot copy')
  }
  await actions.moveOrCopy(['sheet-1'], undefined, true)
  expect(messages).toHaveLength(1)
  expect(actions.listSheets()).toHaveLength(1)
})
