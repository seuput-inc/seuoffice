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
