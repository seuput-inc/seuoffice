import {
  expandToPrimitiveOps,
  formatOpLabel,
  isLayoutOp,
  isStructuralOp,
  layoutOpLabel,
  parseWorkbookCommandBatch,
  structuralOpLabel,
} from './workbook-dsl'
import { callPivotEngine } from './pivot-wasm'
import { DEFAULT_THEME_PALETTE } from './style-color'
import { CHART_EDIT_TYPES, type SheetVisual } from './chart-visual'
import type {
  CellState,
  ChangePlan,
  CommitReceipt,
  FormatChange,
  StructuralChange,
  WorkbookAdapter,
  WorkbookSnapshot,
  WorksheetState,
} from './workbook.types'

export class WorkbookConflictError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'WorkbookConflictError'
  }
}

/// Keep revision ownership and the interactive undo stack on the host.
/// Both preview and commit run on private sheets in the spreadsheet engine.
function runMemory<T>(
  name: 'dsl.preview' | 'dsl.commit',
  snapshot: WorkbookSnapshot,
  input: unknown,
): T {
  try {
    return callPivotEngine(name, [
      snapshot.sheets,
      input,
      {
        chartTypes: CHART_EDIT_TYPES,
        palette: DEFAULT_THEME_PALETTE,
      },
    ]) as T
  } catch (error) {
    throw new WorkbookConflictError(error instanceof Error ? error.message : String(error))
  }
}

export interface AuditRecord {
  readonly transactionId: string
  readonly action: 'apply' | 'undo'
  readonly previousRevision: number
  readonly revision: number
  readonly changedCellCount: number
  readonly renamedSheetCount: number
  readonly structuralChangeCount: number
}

export class InMemoryWorkbookAdapter implements WorkbookAdapter {
  private snapshot: WorkbookSnapshot
  private readonly history: WorkbookSnapshot[] = []
  private readonly committedTransactions = new Set<string>()
  private readonly auditLog: AuditRecord[] = []

  constructor(snapshot: WorkbookSnapshot) {
    this.snapshot = structuredClone(snapshot)
  }

  getSnapshot(): WorkbookSnapshot {
    return structuredClone(this.snapshot)
  }

  getAuditLog(): readonly AuditRecord[] {
    return structuredClone(this.auditLog)
  }

  plan(input: unknown): ChangePlan {
    const batch = parseWorkbookCommandBatch(input)
    if (batch.baseRevision !== this.snapshot.revision) {
      throw new WorkbookConflictError('The workbook changed after the AI context was captured.')
    }
    if (this.committedTransactions.has(batch.transactionId)) {
      throw new WorkbookConflictError('This transaction was already committed.')
    }

    const structuralChanges: StructuralChange[] = []
    const formatChanges: FormatChange[] = []

    const readCell = (address: string, sheetId: string): CellState => {
      const sheet = this.snapshot.sheets.find((candidate) => candidate.id === sheetId)
      if (!sheet) throw new WorkbookConflictError(`Unknown sheet: ${sheetId}`)
      return sheet.cells[address] ?? { value: null }
    }

    const operations = expandToPrimitiveOps(batch.operations, readCell)
    const edits = runMemory<Pick<ChangePlan, 'cellChanges' | 'sheetRenames' | 'warnings'>>(
      'dsl.preview',
      this.snapshot,
      operations,
    )
    for (const operation of operations) {
      if (isLayoutOp(operation)) {
        structuralChanges.push({ op: operation, label: layoutOpLabel(operation) })
      } else if (isStructuralOp(operation)) {
        structuralChanges.push({ op: operation, label: structuralOpLabel(operation) })
      } else if (operation.op === 'format_range') {
        formatChanges.push({
          sheetId: operation.sheetId,
          range: operation.range,
          format: operation.format,
          label: formatOpLabel(operation),
        })
      }
    }
    return {
      transactionId: batch.transactionId,
      baseRevision: batch.baseRevision,
      cellChanges: edits.cellChanges,
      sheetRenames: edits.sheetRenames,
      structuralChanges,
      formatChanges,
      warnings: edits.warnings,
    }
  }

  apply(plan: ChangePlan): CommitReceipt {
    if (plan.baseRevision !== this.snapshot.revision) {
      throw new WorkbookConflictError('The workbook changed after preview.')
    }
    if (this.committedTransactions.has(plan.transactionId)) {
      throw new WorkbookConflictError('This transaction was already committed.')
    }

    const previous = this.snapshot
    const sheets = runMemory<WorksheetState[]>('dsl.commit', previous, plan)
    this.history.push(previous)
    this.snapshot = { ...previous, sheets, revision: previous.revision + 1 }
    this.committedTransactions.add(plan.transactionId)
    const receipt = {
      transactionId: plan.transactionId,
      previousRevision: previous.revision,
      revision: this.snapshot.revision,
    }
    this.auditLog.push({
      ...receipt,
      action: 'apply',
      changedCellCount: plan.cellChanges.length,
      renamedSheetCount: plan.sheetRenames.length,
      structuralChangeCount: plan.structuralChanges.length,
    })
    return receipt
  }

  findVisual(visualId: string): SheetVisual | null {
    for (const sheet of this.snapshot.sheets) {
      const visual = sheet.visuals?.find((candidate) => candidate.id === visualId)
      if (visual) return structuredClone(visual)
    }
    return null
  }

  /// Direct visual mutation for interactive edits (ribbon, drag, delete).
  /// Deliberately no history entry and no revision bump: these ride the
  /// editor's own undo stack via closures holding the previous state, and
  /// a pending AI preview's CAS base must not be invalidated by them.
  /// `next: null` removes; a missing id with a non-null `next` re-inserts
  /// (the undo of a removal). Returns the replaced visual.
  replaceVisual(visualId: string, next: SheetVisual | null): SheetVisual | null {
    for (const sheet of this.snapshot.sheets) {
      const visuals = sheet.visuals ?? []
      const index = visuals.findIndex((candidate) => candidate.id === visualId)
      if (index < 0) continue
      const previous = structuredClone(visuals[index]) ?? null
      replaceSheet(this.snapshot, {
        ...sheet,
        visuals:
          next === null
            ? visuals.filter((candidate) => candidate.id !== visualId)
            : visuals.map((candidate) =>
                candidate.id === visualId ? structuredClone(next) : candidate,
              ),
      })
      return previous
    }
    if (next !== null) {
      const sheet = this.snapshot.sheets.find((candidate) => candidate.id === next.sheetId)
      if (sheet) {
        replaceSheet(this.snapshot, {
          ...sheet,
          visuals: [...(sheet.visuals ?? []), structuredClone(next)],
        })
      }
    }
    return null
  }

  /** Whether undo() has a transaction to revert (drives the QAT button gray state). */
  get canUndo(): boolean {
    return this.history.length > 0
  }

  undo(): CommitReceipt {
    const previous = this.history.pop()
    if (!previous) {
      throw new WorkbookConflictError('There is no transaction to undo.')
    }
    const currentRevision = this.snapshot.revision
    this.snapshot = { ...structuredClone(previous), revision: currentRevision + 1 }
    const receipt = {
      transactionId: `undo-${currentRevision}`,
      previousRevision: currentRevision,
      revision: this.snapshot.revision,
    }
    this.auditLog.push({
      ...receipt,
      action: 'undo',
      changedCellCount: 0,
      renamedSheetCount: 0,
      structuralChangeCount: 0,
    })
    return receipt
  }
}

function replaceSheet(snapshot: WorkbookSnapshot, replacement: WorksheetState): void {
  const sheets = snapshot.sheets as WorksheetState[]
  const index = sheets.findIndex((sheet) => sheet.id === replacement.id)
  sheets[index] = replacement
}
