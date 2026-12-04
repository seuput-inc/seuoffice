/**
 * A sheet whose drawing, table or OLE part is too large for the save to
 * rewrite cannot have its rows or columns inserted, removed or moved: the
 * save could not move what is anchored to them. The open result marks such a
 * sheet (`structureLocked`), and the commands are refused before they change
 * the grid, rather than failing at save time with the grid already changed.
 * The row and column mutations are refused too: a paste that grows the grid,
 * undo and redo run them directly, without a structural command around them.
 */
import { ICommandService } from '@univerjs/core'

import type { WorkbookFile } from '../shared/desktop-api'
import type { LazyWorkbookState, UniverRuntime } from './univer-state'
import { vetoUniverCommand } from './very-hidden-sheets'

/// Every command that inserts, removes or moves whole rows or columns. The
/// before/after/by-range variants share the prefixes.
const ROW_COLUMN_COMMAND =
  /^sheet\.command\.(?:insert-(?:row|col|multi-rows|multi-cols)|remove-(?:row|col)|move-(?:rows|cols)|append-row)(?:$|-)/
/// The mutations that apply them, whoever runs them.
const ROW_COLUMN_MUTATION =
  /^sheet\.mutation\.(?:insert-row|insert-col|remove-rows|remove-col|move-rows|move-columns)$/

export function isStructureLockedSheet(file: WorkbookFile | undefined, sheetId: string): boolean {
  return file?.sheets.find((sheet) => sheet.id === sheetId)?.structureLocked === true
}

/// The locked sheet a command would shift, or null. Commands without a target
/// in their params act on the active sheet.
export function lockedSheetShiftedBy(
  file: WorkbookFile | undefined,
  command: { id: string; params?: unknown },
  activeSheetId: string | undefined,
): string | null {
  if (!ROW_COLUMN_COMMAND.test(command.id) && !ROW_COLUMN_MUTATION.test(command.id)) return null
  const subUnitId = (command.params as { subUnitId?: unknown } | undefined)?.subUnitId
  const sheetId = typeof subUnitId === 'string' ? subUnitId : activeSheetId
  return sheetId !== undefined && isStructureLockedSheet(file, sheetId) ? sheetId : null
}

export function installStructureLockedSheetGuard(
  runtime: UniverRuntime,
  lazyWorkbookRef: { readonly current: LazyWorkbookState | null },
  onRefused: (sheetName: string) => void,
): void {
  const commandService = runtime.univer.__getInjector().get(ICommandService)
  commandService.beforeCommandExecuted((command) => {
    const file = lazyWorkbookRef.current?.file
    if (!file?.sheets.some((sheet) => sheet.structureLocked === true)) return
    const workbook = runtime.univerAPI.getActiveWorkbook()
    const sheetId = lockedSheetShiftedBy(file, command, workbook?.getActiveSheet()?.getSheetId())
    if (sheetId === null) return
    onRefused(
      workbook?.getSheetBySheetId(sheetId)?.getSheetName() ??
        file.sheets.find((sheet) => sheet.id === sheetId)?.name ??
        sheetId,
    )
    vetoUniverCommand(commandService, command, 'structure-locked sheet')
  })
}
