// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'

import { ICommandService } from '@univerjs/core'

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

  it('leaves cell edits, sizing and range moves alone', () => {
    for (const id of [
      'sheet.command.set-range-values',
      'sheet.command.set-row-height',
      'sheet.command.set-worksheet-col-width',
      'sheet.command.move-range',
      'sheet.command.insert-range-move-down',
      'sheet.command.remove-sheet',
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
    const state = {
      file: { sheets: [{ id: 'sheet-1', name: 'Sheet1', structureLocked: locked }] },
    } as unknown as LazyWorkbookState
    const refused: string[] = []
    installStructureLockedSheetGuard(runtime, { current: state }, (name) => refused.push(name))
    const mutations: string[] = []
    runtime.univer
      .__getInjector()
      .get(ICommandService)
      .onCommandExecuted((command) => {
        if (
          /^sheet\.mutation\.(insert-row|remove-rows|insert-col|remove-col|move-rows|move-cols)$/.test(
            command.id,
          )
        )
          mutations.push(command.id)
      })
    const sheet = () => runtime.univerAPI.getActiveWorkbook()!.getActiveSheet()
    return { runtime, refused, mutations, sheet }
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
})
