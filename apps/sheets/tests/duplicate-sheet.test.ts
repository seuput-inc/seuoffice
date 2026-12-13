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

it('replays the entire add, rename, reorder, tab color and hide history', async () => {
  const runtime = bootWorkbook()
  installSheetDuplication(runtime)
  const actions = createSheetTabActions({
    univerRef: { current: runtime },
    lazyWorkbookRef: { current: null },
    notify: (message) => {
      throw new Error(message)
    },
  })
  const initial = actions.listSheets()
  const states = [initial]
  await actions.insertBefore('sheet-1')
  const id = actions.activeSheetId()!
  expect(id).not.toBe('sheet-1')
  states.push(actions.listSheets())
  await runtime.univerAPI.executeCommand('sheet.command.set-worksheet-name', {
    subUnitId: id,
    name: 'Budget',
  })
  expect(actions.listSheets()[0]?.name).toBe('Budget')
  states.push(actions.listSheets())
  await actions.moveOrCopy([id], null, false)
  expect(actions.listSheets()[1]?.name).toBe('Budget')
  states.push(actions.listSheets())
  await actions.setTabColor([id], '#336699')
  expect(actions.listSheets()[1]?.tabColor).toBe('#336699')
  states.push(actions.listSheets())
  await actions.hide([id])
  expect(actions.listSheets()[1]?.hidden).toBe(true)
  states.push(actions.listSheets())
  await actions.show([id])
  expect(actions.listSheets()[1]?.hidden).toBe(false)
  states.push(actions.listSheets())
  for (const before of states.slice(0, -1).reverse()) {
    await runtime.univerAPI.undo()
    expect(actions.listSheets()).toEqual(before)
  }
  for (const after of states.slice(1)) {
    await runtime.univerAPI.redo()
    expect(actions.listSheets()).toEqual(after)
  }
})
