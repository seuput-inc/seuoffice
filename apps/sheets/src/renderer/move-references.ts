import { ObjectMatrix, type IRange } from '@univerjs/core'
import type { IFormulaData, IUnitSheetNameMap } from '@univerjs/engine-formula'
import { UpdateFormulaController } from '@univerjs/sheets-formula'
import { sheetOps } from './sheet-ops'
import type { UniverRuntime } from './univer-state'

interface Move {
  unitId: string
  sheetId: string
  targetUnitId?: string
  targetSheetId?: string
  sheetName?: string
  from?: IRange
  to?: IRange
}

interface Controller {
  _getFormulaReferenceMoveInfo(
    data: IFormulaData,
    names: IUnitSheetNameMap,
    move: Move,
  ): { newFormulaData: IFormulaData }
}

// The grid's sheet-name lookup is case-sensitive. A cut can leave an
// explicitly qualified reference behind. Correct the formula text before
// Univer maps the cells to their new locations and builds its undo record.
// Shared formulas and moves between sheets need the grid's group handling
// and sheet qualification respectively.
export function installMoveReferences(runtime: UniverRuntime): { dispose(): void } {
  const controller = runtime.univer
    .__getInjector()
    .get(UpdateFormulaController) as unknown as Controller
  const original = controller._getFormulaReferenceMoveInfo
  controller._getFormulaReferenceMoveInfo = function (data, names, move) {
    const result = original.call(this, data, names, move)
    const { unitId, sheetId, sheetName, from, to } = move
    if (
      !from ||
      !to ||
      !sheetName ||
      move.targetUnitId !== unitId ||
      move.targetSheetId !== sheetId
    )
      return result
    const changes = result.newFormulaData[unitId]
    if (!changes) return result
    for (const [id, cells] of Object.entries(data[unitId] ?? {})) {
      if (!cells) continue
      const batch: [number, number, string][] = []
      const flush = () => {
        if (!batch.length) return
        const formulas = batch.map(([, , f]) => [id === sheetId, f])
        const shifted = sheetOps<string[]>('move', { sheetName, from, to, formulas })
        batch.forEach(([row, col, old], i) => {
          const f = shifted[i]
          if (!f || f === old) return
          const sheet = (changes[id] ??= {})
          ;(sheet[row] ??= {})[col] = { f }
        })
        batch.length = 0
      }
      new ObjectMatrix(cells).forValue((row, col, cell) => {
        if (cell?.f && !cell.si && cell.f.includes('!')) {
          batch.push([row, col, cell.f])
          if (batch.length >= 1024) flush()
        }
      })
      flush()
    }
    return result
  }
  return {
    dispose() {
      controller._getFormulaReferenceMoveInfo = original
    },
  }
}
