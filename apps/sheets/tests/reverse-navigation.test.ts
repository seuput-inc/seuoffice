import { describe, expect, it } from 'vitest'
import {
  Direction,
  ICommandService,
  IContextService,
  IUniverInstanceService,
  Styles,
  Worksheet,
  type IAccessor,
  type ICommand,
  type IWorksheetData,
} from '@univerjs/core'
import { IShortcutService, KeyCode, MetaKeys, type IShortcutItem } from '@univerjs/ui'
import {
  ScrollToCellOperation,
  SetSelectionsOperation,
  SheetsSelectionsService,
  type ISelectionWithStyle,
} from '@univerjs/sheets'
import { MoveSelectionCommand, MoveSelectionEnterAndTabCommand } from '@univerjs/sheets-ui'
import { registerExcelJumpNav } from '../src/renderer/excel-jump-nav'
import { registerExcelShortcuts } from '../src/renderer/excel-shortcuts'
import type { UniverRuntime } from '../src/renderer/univer-state'

// Run the real Univer movement commands and app shortcuts, without a canvas.
function grid(row: number, column: number, span = 1) {
  const sheet = new Worksheet(
    'unit',
    {
      id: 's1',
      name: 'Test',
      rowCount: 10,
      columnCount: 10,
      cellData: { 0: { 0: { v: 'Hello' }, 2: { v: 5 } } },
      mergeData: [],
    } as unknown as IWorksheetData,
    new Styles(),
  )
  const cell = { startRow: row, endRow: row, startColumn: column, endColumn: column }
  let selections: ISelectionWithStyle[] = [
    {
      range: { ...cell, endColumn: column + span - 1 },
      primary: {
        ...cell,
        actualRow: row,
        actualColumn: column,
        isMerged: false,
        isMergedMainCell: true,
      },
    },
  ]
  const bindings: IShortcutItem[] = [
    {
      id: MoveSelectionCommand.id,
      binding: KeyCode.ARROW_RIGHT,
      staticParameters: { direction: Direction.RIGHT },
    },
    ...(
      [
        [KeyCode.TAB, Direction.RIGHT, 0],
        [KeyCode.TAB, Direction.LEFT, MetaKeys.SHIFT],
        [KeyCode.ENTER, Direction.UP, MetaKeys.SHIFT],
      ] as const
    ).map(([keycode, direction, modifier]) => ({
      id: MoveSelectionEnterAndTabCommand.id,
      binding: keycode | modifier,
      priority: 100,
      staticParameters: { keycode, direction },
    })),
  ]
  const commands = new Map<string, ICommand>()
  const dispatch = (id: string, params: object): unknown =>
    commands.get(id)!.handler(accessor, params)
  const accessor = {
    get(token: unknown) {
      if (token === IUniverInstanceService)
        return {
          getCurrentUnitOfType: () => ({ getActiveSheet: () => sheet, getUnitId: () => 'unit' }),
        }
      if (token === IContextService) return { getContextValue: () => false }
      if (token === SheetsSelectionsService)
        return {
          getCurrentSelections: () => selections,
          getCurrentLastSelection: () => selections.at(-1),
          setSelections: (_unit: string, _sheet: string, next: ISelectionWithStyle[]) => {
            selections = next
          },
        }
      if (token === IShortcutService)
        return { registerShortcut: (item: IShortcutItem) => bindings.push(item) }
      if (token === ICommandService)
        return {
          registerCommand: (item: ICommand) => commands.set(item.id, item),
          executeCommand: dispatch,
          syncExecuteCommand: (id: string, params: object) =>
            id === ScrollToCellOperation.id || dispatch(id, params),
        }
      return {
        getCurrentBySearch: () => null,
        addOrUpdate: () => {},
        remove: () => {},
        getRenderById: () => null,
      }
    },
  } as unknown as IAccessor
  for (const command of [
    MoveSelectionCommand,
    MoveSelectionEnterAndTabCommand,
    SetSelectionsOperation,
  ])
    commands.set(command.id, command as ICommand)
  const runtime = { univer: { __getInjector: () => accessor } } as unknown as UniverRuntime
  registerExcelShortcuts(runtime)
  registerExcelJumpNav(runtime)
  const press = async (binding: number) => {
    const item = bindings
      .filter((item) => item.binding === binding)
      .sort((a, b) => (b.priority ?? 0) - (a.priority ?? 0))[0]!
    await dispatch(item.id, item.staticParameters ?? {})
    const primary = selections.find((s) => s.primary)?.primary
    return primary ? [primary.actualRow, primary.actualColumn] : null
  }
  return { press, range: () => selections[0]?.range }
}

describe('reverse grid navigation', () => {
  it('keeps an active cell when Tab to B1 is followed by Shift+Tab', async () => {
    const { press, range } = grid(0, 0)
    expect(await press(KeyCode.TAB)).toEqual([0, 1])
    expect(await press(KeyCode.TAB | MetaKeys.SHIFT)).toEqual([0, 0])
    expect(await press(KeyCode.ARROW_RIGHT)).toEqual([0, 1])
    expect(await press(36)).toEqual([0, 0]) // Home
    expect(await press(KeyCode.ARROW_RIGHT | MetaKeys.CTRL_COMMAND)).toEqual([0, 2])
    await press(KeyCode.ARROW_LEFT | MetaKeys.CTRL_COMMAND | MetaKeys.SHIFT)
    expect(range()).toMatchObject({ startColumn: 0, endColumn: 2 })
  })
  it('moves up on Shift+Enter and stops at the first row', async () => {
    const { press } = grid(1, 2)
    expect(await press(KeyCode.ENTER | MetaKeys.SHIFT)).toEqual([0, 2])
    expect(await press(KeyCode.ENTER | MetaKeys.SHIFT)).toEqual([0, 2])
  })
  it('cycles back inside a multi-cell selection without losing the range', async () => {
    const { press, range } = grid(0, 0, 3)
    expect(await press(KeyCode.TAB | MetaKeys.SHIFT)).toEqual([0, 2])
    expect(await press(KeyCode.TAB | MetaKeys.SHIFT)).toEqual([0, 1])
    expect(range()).toMatchObject({ startColumn: 0, endColumn: 2 })
  })
})
