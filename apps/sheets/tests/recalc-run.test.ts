/**
 * The sidecar recalc as it runs: queued, debounced, its requests to the engine, the overlay it
 * puts on the grid, and the run that reads on where one past the request cap stopped. The
 * engine and the grid are stand-ins; the runs, their timers and their state are the app's.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { createEditJournal, type JournalEntry } from '../src/renderer/edit-journal'
import { cellKey } from '../src/renderer/formula-closure'
import { t } from '../src/renderer/i18n/locale'
import type { LazyWorkbookState } from '../src/renderer/univer-state'
import { queueFormulaRecalc } from '../src/renderer/univer-sync'
import type { WorkbookRecalcRequest, WorkbookRecalcResult } from '../src/shared/desktop-api'

const SHEET = 'sheet-1'
/// Formulas in the first and last column of a row this wide: no two rows share a band or a
/// request, so a run reads one row a request
const WIDTH = 12_000
/// One row past what the 201 requests of a run hold, and one more: a run reads rows 0-200 and
/// stops, the next reads on with rows 201 and 202
const ROWS = 203
const WINDOW = { startRow: 0, endRow: ROWS - 1, startColumn: 0, endColumn: WIDTH - 1 }

type EngineCell = Omit<WorkbookRecalcResult['cells'][number], 'sheetId' | 'row' | 'column'>

/// A streamed sheet past what the closure takes, on the sidecar recalc
function harness() {
  const keys = new Set<number>()
  for (let row = 0; row < ROWS; row += 1) {
    keys.add(cellKey(row, 0))
    keys.add(cellKey(row, WIDTH - 1))
  }
  const screen = new Map<string, unknown>()
  const messages: string[] = []
  const requests: WorkbookRecalcRequest[] = []
  const harnessState = {
    /// what the engine answers for a formula cell
    engine: (row: number): EngineCell => ({
      formatted: String(1000 + row),
      number: 1000 + row,
      isFormula: true,
    }),
    /// a request held until the test lets it through
    hold: null as Promise<void> | null,
  }
  const worksheet = {
    getSheetId: () => SHEET,
    getRange: (row: number, column: number) => ({
      setValues: (matrix: { v?: unknown }[][]) => screen.set(`${row}:${column}`, matrix[0]![0]!.v),
    }),
  }
  const runtime = {
    univerAPI: { getActiveWorkbook: () => ({ getActiveSheet: () => worksheet }) },
  } as never
  const state = {
    formulaMode: false,
    closure: { status: 'unavailable' },
    editJournal: createEditJournal(),
    loadedRanges: new Map([[SHEET, WINDOW]]),
    file: { sessionId: 'session-1' },
    formulaText: new Map(),
    sharedFormulaGroups: new Map(),
    cachedFormulaValues: new Map(),
    recalc: {
      timer: null,
      generation: 0,
      failures: 0,
      engineOverBudget: false,
      refusal: null,
      refusalNoticed: false,
      formulaCells: new Map([[SHEET, keys]]),
      overlay: new Map(),
      externalOverlay: new Map(),
      incompleteRuns: new Set(),
      follow: new Map(),
      running: false,
      lastRunAt: 0,
      windowPending: null,
      windowTimer: null,
    },
  } as unknown as LazyWorkbookState
  const ref = { current: state as LazyWorkbookState | null }
  vi.stubGlobal('window', {
    desktopApi: {
      recalcWorkbook: async (request: WorkbookRecalcRequest): Promise<WorkbookRecalcResult> => {
        requests.push(request)
        if (harnessState.hold) await harnessState.hold
        const cells: WorkbookRecalcResult['cells'] = []
        for (const { range } of request.reads) {
          for (const key of keys) {
            const row = Math.floor(key / 16_384)
            const column = key % 16_384
            if (row < range.startRow || row > range.endRow) continue
            if (column < range.startColumn || column > range.endColumn) continue
            cells.push({ sheetId: SHEET, row, column, ...harnessState.engine(row) })
          }
        }
        return { cells }
      },
    },
  })
  const setMessage = (message: string) => messages.push(message)
  return {
    state,
    screen,
    messages,
    requests,
    harness: harnessState,
    /// what an edit, a scroll or the open asks for
    queue: () => queueFormulaRecalc(runtime, ref, setMessage),
    /// lets the run in flight go through its requests to its end
    settle: async () => {
      for (let tick = 0; tick < 20_000 && state.recalc.running; tick += 1) await Promise.resolve()
      for (let tick = 0; tick < 50; tick += 1) await Promise.resolve()
    },
    /// the first row each request read
    firstRows: () => requests.map((request) => request.reads[0]!.range.startRow),
  }
}

function journal(state: LazyWorkbookState, entries: JournalEntry[]): void {
  state.editJournal.cells.set(
    SHEET,
    new Map(entries.map((entry) => [`${entry.row}:${entry.column}`, entry])),
  )
}

const text = (row: number, column: number, value: string): JournalEntry => ({
  row,
  column,
  hasValue: true,
  value,
})

describe('a recalc over a window past the request cap', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.setSystemTime(100_000)
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  /// The open's run, and the run that reads on once the cooldown after it ends
  async function twoRuns(run: ReturnType<typeof harness>, between?: () => void): Promise<void> {
    run.queue()
    await vi.advanceTimersByTimeAsync(600)
    await run.settle()
    between?.()
    await vi.advanceTimersByTimeAsync(3600)
    await run.settle()
  }

  it('reads on from the row the last run stopped at', async () => {
    const run = harness()
    await twoRuns(run)
    expect(run.requests).toHaveLength(ROWS)
    expect(run.firstRows().slice(199)).toEqual([199, 200, 201, 202])
    expect(run.screen.get('0:0')).toBe(1000)
    expect(run.screen.get('202:0')).toBe(1202)
    expect(run.messages.at(-1)).toBe(t('appRecalcDone', { count: 2 * ROWS }))
  })

  // Two edit lists joined with tabs and newlines read the same when a value holds them: the run
  // for the second list read on from the first's rows and kept the first's results
  it('reads from the start once the edits differ, whatever characters they hold', async () => {
    const run = harness()
    journal(run.state, [text(300, 0, `x\n${SHEET}\t300\t1\ty`)])
    await twoRuns(run, () => journal(run.state, [text(300, 0, 'x'), text(300, 1, 'y')]))
    expect(run.requests[201]!.edits).toHaveLength(2)
    expect(run.firstRows()[201]).toBe(0)
  })

  // The person edits a formula cell of the rows read first while the run reading on is in
  // flight: that run put the overlay it carried on, over the new input, and the runs after it
  // leave the person's cells alone, so the old value stayed
  it('drops what a run carried once an edit comes in while it runs', async () => {
    const run = harness()
    run.queue()
    await vi.advanceTimersByTimeAsync(600)
    await run.settle()
    expect(run.screen.get('0:0')).toBe(1000)

    let release = () => {}
    run.harness.hold = new Promise((resolve) => (release = resolve))
    await vi.advanceTimersByTimeAsync(3600)
    expect(run.state.recalc.running).toBe(true)
    // what typing 5 into A1 does: the grid shows it, the journal holds it, a run is asked for
    run.screen.set('0:0', 5)
    journal(run.state, [{ row: 0, column: 0, hasValue: true, value: 5 }])
    run.queue()
    run.harness.hold = null
    release()
    await run.settle()
    expect(run.screen.get('0:0')).toBe(5)
    expect(run.state.recalc.follow.get(SHEET)?.resume).toBeUndefined()

    run.harness.engine = (row) => ({
      formatted: String(2000 + row),
      number: 2000 + row,
      isFormula: true,
    })
    await vi.advanceTimersByTimeAsync(600)
    await run.settle()
    expect(run.screen.get('0:0')).toBe(5)
    expect(run.screen.get('1:0')).toBe(2001)
    expect(run.state.recalc.overlay.get(SHEET)?.has('0:0')).toBe(false)
  })

  // A function the engine lacks in the rows read first makes every value derived from it
  // suspect: the run reading on forgot it, put a clean wrong 0 over the cached 42 and said the
  // recalculation was done
  it('keeps a run incomplete across the rows it reads on', async () => {
    const run = harness()
    run.state.cachedFormulaValues.set(SHEET, new Map([['201:0', 42]]))
    run.harness.engine = (row) =>
      row === 0
        ? { formatted: '#NAME?', isError: true, isFormula: true }
        : row === 201
          ? { formatted: '0', number: 0, isFormula: true }
          : { formatted: String(1000 + row), number: 1000 + row, isFormula: true }
    await twoRuns(run)
    expect(run.firstRows()[201]).toBe(201)
    expect(run.screen.has('201:0')).toBe(false)
    expect(run.state.recalc.overlay.get(SHEET)?.has('201:0')).toBe(false)
    expect(run.state.recalc.incompleteRuns.has(SHEET)).toBe(true)
    // the two formulas of row 0 and the cell of row 201
    expect(run.messages.at(-1)).toBe(t('appRecalcPartial', { count: 3 }))
  })
})
