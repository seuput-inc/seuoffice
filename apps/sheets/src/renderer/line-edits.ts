import {
  isSheetRemoved,
  recordStructuralOp,
  type EditJournal,
  type JournalEntry,
  type StructuralJournalOp,
} from './edit-journal'
import { sheetOps } from './sheet-ops'

/** The file's formulas are shifted by the save planner. Journal entries are
 * applied afterwards and need their own shift, even for cells no longer in
 * the streamed viewport. Later grid mutations assign final formulas verbatim. */
export function recordLineEdit(
  journal: EditJournal,
  sheetId: string,
  op: Extract<StructuralJournalOp, { index: number }>,
  sheetName?: string,
): void {
  recordStructuralOp(journal, sheetId, op, sheetName)
  if (!sheetName || op.kind === 'move-rows') return

  for (const [id, cells] of journal.cells) {
    if (isSheetRemoved(journal, id)) continue
    const batch: [string, JournalEntry][] = []
    const flush = () => {
      if (batch.length === 0) return
      const formulas = batch.map(([, entry]) => [id === sheetId, entry.formula])
      const shifted = sheetOps<string[]>('rows', { ...op, sheetName, formulas })
      batch.forEach(([key, entry], index) => {
        const formula = shifted[index]
        if (formula !== undefined && formula !== entry.formula)
          cells.set(key, { ...entry, formula })
      })
      batch.length = 0
    }
    for (const [key, entry] of cells) {
      if (!entry.formula) continue
      batch.push([key, entry])
      if (batch.length >= 1024) flush()
    }
    flush()
  }
}
