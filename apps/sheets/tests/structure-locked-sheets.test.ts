// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'

import { ICommandService, sequenceExecute } from '@univerjs/core'

import type { WorkbookFile } from '../src/shared/desktop-api'
import {
  installStructureLockedSheetGuard,
  lockedSheetShiftedBy,
} from '../src/renderer/structure-locked-sheets'
import type { LazyWorkbookState } from '../src/renderer/univer-state'
import { bootWorkbook, cellOf } from './univer-workbook'

const file = {
  sheets: [
    { id: 'open', name: 'Open' },
    { id: 'locked', name: 'Locked', structureLocked: true },
  ],
} as unknown as WorkbookFile

describe('structure-locked sheet guard', () => {
  it('refuses every row and column insert, removal and move on the locked sheet', () => {
    for (const id of [
      'sheet.command.insert-row',
      'sheet.command.insert-row-before',
      'sheet.command.insert-row-by-range',
      'sheet.command.insert-multi-rows-above',
      'sheet.command.insert-col-after',
      'sheet.command.insert-multi-cols-right',
      'sheet.command.remove-row',
      'sheet.command.remove-col-by-range',
      'sheet.command.move-rows',
      'sheet.command.move-cols',
      'sheet.command.append-row',
    ]) {
      expect(lockedSheetShiftedBy(file, { id, params: { subUnitId: 'locked' } }, 'open'), id).toBe(
        'locked',
      )
      expect(lockedSheetShiftedBy(file, { id, params: { subUnitId: 'open' } }, 'locked'), id).toBe(
        null,
      )
    }
  })

  it('takes the active sheet when the command names none', () => {
    const insert = { id: 'sheet.command.insert-row-before' }
    expect(lockedSheetShiftedBy(file, insert, 'locked')).toBe('locked')
    expect(lockedSheetShiftedBy(file, insert, 'open')).toBe(null)
  })

  it('refuses the row and column mutations that undo, redo and paste run directly', () => {
    for (const id of [
      'sheet.mutation.insert-row',
      'sheet.mutation.insert-col',
      'sheet.mutation.remove-rows',
      'sheet.mutation.remove-col',
      'sheet.mutation.move-rows',
      'sheet.mutation.move-columns',
    ]) {
      expect(lockedSheetShiftedBy(file, { id, params: { subUnitId: 'locked' } }, 'open'), id).toBe(
        'locked',
      )
      expect(lockedSheetShiftedBy(file, { id, params: { subUnitId: 'open' } }, 'locked'), id).toBe(
        null,
      )
    }
  })

  it('leaves cell edits, sizing and range moves alone', () => {
    for (const id of [
      'sheet.command.set-range-values',
      'sheet.command.set-row-height',
      'sheet.command.set-worksheet-col-width',
      'sheet.command.move-range',
      'sheet.command.insert-range-move-down',
      'sheet.command.remove-sheet',
      'sheet.mutation.set-range-values',
      'sheet.mutation.move-range',
    ]) {
      expect(
        lockedSheetShiftedBy(file, { id, params: { subUnitId: 'locked' } }, 'locked'),
        id,
      ).toBe(null)
    }
  })
})

describe('structure-locked sheet guard on a live grid', () => {
  function boot(locked: boolean) {
    const runtime = bootWorkbook()
    const entry = { id: 'sheet-1', name: 'Sheet1', structureLocked: locked }
    const state = { file: { sheets: [entry] } } as unknown as LazyWorkbookState
    const refused: string[] = []
    installStructureLockedSheetGuard(runtime, { current: state }, (name) => refused.push(name))
    const mutations: string[] = []
    runtime.univer
      .__getInjector()
      .get(ICommandService)
      .onCommandExecuted((command) => {
        if (
          /^sheet\.mutation\.(insert-row|remove-rows|insert-col|remove-col|move-rows|move-columns)$/.test(
            command.id,
          )
        )
          mutations.push(command.id)
      })
    const sheet = () => runtime.univerAPI.getActiveWorkbook()!.getActiveSheet()
    const lock = () => {
      entry.structureLocked = true
    }
    return { runtime, refused, mutations, sheet, lock }
  }

  // the veto surfaces as the command's failure; anything else is a broken test
  const attempt = (action: () => unknown) => {
    try {
      action()
    } catch (error) {
      if (error instanceof TypeError) throw error
    }
  }

  it('refuses inserts, removals and moves before any row or column changes', () => {
    const { runtime, refused, mutations, sheet } = boot(true)
    attempt(() => sheet().insertRowBefore(0))
    attempt(() => sheet().deleteRow(0))
    attempt(() => sheet().insertColumnAfter(0))
    attempt(() => sheet().moveRows(sheet().getRange('A2'), 0))
    expect(mutations).toEqual([])
    expect(refused).toEqual(['Sheet1', 'Sheet1', 'Sheet1', 'Sheet1'])
    expect(cellOf(runtime, 'A1')).toBe(10)
    expect(cellOf(runtime, 'A2')).toBe(20)
  })

  it('lets an unlocked sheet insert rows', () => {
    const { runtime, refused, mutations, sheet } = boot(false)
    sheet().insertRowBefore(0)
    expect(mutations).toContain('sheet.mutation.insert-row')
    expect(refused).toEqual([])
    expect(cellOf(runtime, 'A2')).toBe(10)
  })

  it('refuses a paste that grows the grid before it writes anything', () => {
    const { runtime, refused, mutations, sheet } = boot(true)
    const rows = sheet().getMaxRows()
    // what the paste runs when the pasted block reaches past the last row
    const range = { startRow: rows, endRow: rows + 1, startColumn: 0, endColumn: 0 }
    const pasted = sequenceExecute(
      [
        {
          id: 'sheet.mutation.insert-row',
          params: { unitId: 'wb', subUnitId: 'sheet-1', range },
        },
        {
          id: 'sheet.mutation.set-range-values',
          params: {
            unitId: 'wb',
            subUnitId: 'sheet-1',
            cellValue: { [rows]: { 0: { v: 99 } } },
          },
        },
      ],
      runtime.univer.__getInjector().get(ICommandService),
    )
    expect(pasted.result).toBe(false)
    expect(mutations).toEqual([])
    expect(refused).toEqual(['Sheet1'])
    expect(sheet().getMaxRows()).toBe(rows)
  })

  it('refuses a row mutation run on its own', () => {
    const { runtime, refused, mutations } = boot(true)
    attempt(() =>
      runtime.univer
        .__getInjector()
        .get(ICommandService)
        .syncExecuteCommand('sheet.mutation.insert-row', {
          unitId: 'wb',
          subUnitId: 'sheet-1',
          range: { startRow: 0, endRow: 0, startColumn: 0, endColumn: 0 },
        }),
    )
    expect(mutations).toEqual([])
    expect(refused).toEqual(['Sheet1'])
    expect(cellOf(runtime, 'A1')).toBe(10)
    expect(cellOf(runtime, 'A2')).toBe(20)
  })

  it('refuses undo of a row shift once the sheet is locked', async () => {
    const { runtime, refused, mutations, sheet, lock } = boot(false)
    sheet().insertRowBefore(0)
    expect(cellOf(runtime, 'A2')).toBe(10)
    lock()
    mutations.length = 0
    await runtime.univerAPI.undo()
    expect(mutations).toEqual([])
    expect(refused).toEqual(['Sheet1'])
    expect(cellOf(runtime, 'A2')).toBe(10)
  })

  it('refuses redo of a row shift once the sheet is locked', async () => {
    const { runtime, refused, mutations, sheet, lock } = boot(false)
    sheet().insertRowBefore(0)
    await runtime.univerAPI.undo()
    expect(cellOf(runtime, 'A1')).toBe(10)
    lock()
    mutations.length = 0
    await runtime.univerAPI.redo()
    expect(mutations).toEqual([])
    expect(refused).toEqual(['Sheet1'])
    expect(cellOf(runtime, 'A1')).toBe(10)
    expect(cellOf(runtime, 'A2')).toBe(20)
  })
})
