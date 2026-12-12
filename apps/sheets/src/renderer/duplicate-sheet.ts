import {
  ICommandService,
  IUndoRedoService,
  IUniverInstanceService,
  sequenceExecute,
  type IWorksheetData,
} from '@univerjs/core'
import {
  CopySheetCommand,
  getSheetCommandTarget,
  InsertSheetMutation,
  InsertSheetUndoMutationFactory,
  RemoveSheetMutation,
  SheetInterceptorService,
  type ICopySheetCommandParams,
} from '@univerjs/sheets'
import { sheetOps } from './sheet-ops'
import type { UniverRuntime } from './univer-state'

interface CopyParams extends ICopySheetCommandParams {
  /** Omitted inserts after the source. Null appends. */
  beforeId?: string | null
}

/**
 * Keep the stock command id so protection, read-only mode, collaboration
 * and plugin interceptors still apply. Insert at the requested position in
 * one history entry. A separate move would leave a copy behind after undo.
 */
export function installSheetDuplication(runtime: UniverRuntime): void {
  const commands = runtime.univer.__getInjector().get(ICommandService)
  commands.unregisterCommand(CopySheetCommand.id)
  commands.registerCommand({
    ...CopySheetCommand,
    handler(accessor, params: CopyParams = {}) {
      const target = getSheetCommandTarget(accessor.get(IUniverInstanceService), params)
      if (!target) return false
      const { workbook, worksheet, unitId, subUnitId } = target
      const index =
        params.beforeId === undefined
          ? workbook.getSheetIndex(worksheet) + 1
          : params.beforeId === null
            ? workbook.getSheetSize()
            : workbook.getConfig().sheetOrder.indexOf(params.beforeId)
      if (index < 0) return false
      const sheet = sheetOps<IWorksheetData>('duplicate', {
        names: workbook.getSheetsName(),
        sheet: worksheet.getSnapshot(),
        id: crypto.randomUUID(),
      })
      const insert = { unitId, index, sheet, copySourceId: subUnitId }
      // Filters, conditional formats, validations and notes have models
      // outside the worksheet snapshot. Include their mutations in history.
      const hooks = accessor.get(SheetInterceptorService).onCommandExecute({
        id: CopySheetCommand.id,
        params: { unitId, subUnitId, targetSubUnitId: sheet.id },
      })
      const redoMutations = [
        ...(hooks.preRedos ?? []),
        { id: InsertSheetMutation.id, params: insert },
        ...hooks.redos,
      ]
      const undoMutations = [
        ...(hooks.preUndos ?? []),
        { id: RemoveSheetMutation.id, params: InsertSheetUndoMutationFactory(accessor, insert) },
        ...hooks.undos,
      ]
      if (!sequenceExecute(redoMutations, commands).result) return false
      accessor.get(IUndoRedoService).pushUndoRedo({ unitID: unitId, undoMutations, redoMutations })
      return true
    },
  })
}
