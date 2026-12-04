import { FormulaExecutedStateType } from '@univerjs/engine-formula'

/** The formula engine's cycle events (FFormula), as the wait reads them */
export interface FormulaCycles {
  calculationStart(callback: (forceCalculation: boolean) => void): { dispose(): void }
  calculationEnd(callback: (state: FormulaExecutedStateType) => void): { dispose(): void }
}

/**
 * Resolves true once the full recalculation the open asked for has run to its end and its
 * results are in the grid, false when the workbook was replaced first (`alive` turned false).
 * Call it before asking for the recalculation. The forced cycle starts some time after the
 * request (the stream hold merges it with the last chunks), and a cycle still running from the
 * stream can end first: only a completed end after a forced start counts. A forced cycle that
 * ends any other way (an edit stopped it, it failed) computed nothing whole, and the cycle the
 * edit starts next computes only what the edit dirtied, so the wait asks for the full one again
 * (`again`) and counts only that. Nothing else stands in for it, not a deadline either: a
 * formula column said to be computed must be.
 */
export function fullRecalcApplied(
  formula: FormulaCycles,
  alive: () => boolean,
  again: () => void,
): Promise<boolean> {
  return new Promise((resolve) => {
    let forced = false
    const finish = (applied: boolean): void => {
      starts.dispose()
      ends.dispose()
      // the result mutations of the cycle land a task after its end notice
      setTimeout(() => resolve(applied), 0)
    }
    const starts = formula.calculationStart((forceCalculation) => {
      if (forceCalculation) forced = true
    })
    const ends = formula.calculationEnd((state) => {
      if (!alive()) return finish(false)
      if (!forced) return
      if (
        state === FormulaExecutedStateType.SUCCESS ||
        state === FormulaExecutedStateType.NOT_EXECUTED
      ) {
        finish(true)
        return
      }
      forced = false
      again()
    })
  })
}
