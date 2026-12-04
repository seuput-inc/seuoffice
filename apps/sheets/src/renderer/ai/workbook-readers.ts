/**
 * Read-only workbook views for the AI skill layer (read_cells, read_formats,
 * sheet feature reports, and the active-sheet context block). Extracted from
 * App.tsx; the App component wires these into SheetsSkillDeps with a
 * WorkbookReadContext closing over its refs.
 */
import type { IRange } from '@univerjs/core'
import {
  columnLabel,
  parseAddress,
  parseRange,
  type RangeBounds,
} from '@seuoffice/xlsx-gateway/domain/cell-address'
import { MAX_PATCH_ENTRY_BYTES } from '../../shared/desktop-api'
import type { InMemoryWorkbookAdapter } from '@seuoffice/xlsx-gateway/domain/in-memory-workbook'
import type { CellFormatState, CellScalar } from '@seuoffice/xlsx-gateway/domain/workbook.types'
import { planFileTableRegistrations } from '../file-tables'
import { pivotSourceSheetId } from '../pivot-source'
import { toSelectionFormat } from '../selection-format'
import { lazyCellReader } from '../univer-sync'
import { fileRangeToScreenRange, fileToScreen } from '../view-transform'
import { lazySheetScreenExtent, type LazyWorkbookState, type UniverRuntime } from '../univer-state'
import type { ActiveSheetInfo, FrozenSelection } from './tools'
import { holdsWithheld, NO_REDACTIONS, placeholderSource, type RedactionIndex } from './redact'
import { redactionIndexOf, UNKNOWN_REDACTION_LABEL, type RedactionLoad } from './redact-load'

/** The App refs the readers need; passed per call so they never go stale. */
export interface WorkbookReadContext {
  univerRef: { readonly current: UniverRuntime | null }
  lazyWorkbookRef: { readonly current: LazyWorkbookState | null }
  adapterRef: { readonly current: InMemoryWorkbookAdapter }
  /**
   * What is known about the cells the reader withheld from the model. A state
   * rather than an index, so "not read yet" cannot be mistaken for "nothing
   * withheld" (see `RedactionLoad`). Optional for a context that has no
   * workbook file behind it at all: `redactionsOf` then answers NO_REDACTIONS
   * and every reader below behaves exactly as it did before the feature
   * existed.
   */
  redactionLoadRef?: { readonly current: RedactionLoad } | undefined
}

/// The workbook's withheld cells: every cell while the marks are not known.
export function redactionsOf(ctx: WorkbookReadContext): RedactionIndex {
  return ctx.redactionLoadRef ? redactionIndexOf(ctx.redactionLoadRef.current) : NO_REDACTIONS
}

/// Feature-state report for the AI: what already exists before it edits.
/// Each section is independent so one facade failure never hides the rest.
export function readSheetFeatures(ctx: WorkbookReadContext, sheetIdInput?: string): string {
  const workbook = ctx.univerRef.current?.univerAPI.getActiveWorkbook()
  if (!workbook) return 'No workbook is currently open.'
  const worksheet =
    sheetIdInput === undefined
      ? workbook.getActiveSheet()
      : workbook.getSheetBySheetId(sheetIdInput)
  if (!worksheet) return `Unknown sheet: ${sheetIdInput}`
  const sheetId = worksheet.getSheetId()
  const redactions = redactionsOf(ctx)
  const state = ctx.lazyWorkbookRef.current
  const a1 = (range: IRange): string =>
    `${columnLabel(range.startColumn)}${range.startRow + 1}:${columnLabel(range.endColumn)}${range.endRow + 1}`
  const lines: string[] = [`Feature state of sheet ${worksheet.getSheetName()} (id=${sheetId}):`]

  const fileMeta = state?.file.sheets.find((sheet) => sheet.id === sheetId)
  const hidden = state?.editJournal.sheets.hidden.get(sheetId) ?? fileMeta?.hidden ?? false
  const isProtected =
    state?.editJournal.sheetProtection.get(sheetId) ??
    state?.sheetProtections.get(sheetId)?.protected ??
    false
  const status = [
    fileMeta?.veryHidden ? 'veryHidden (cannot be unhidden)' : hidden ? 'hidden' : 'visible',
    isProtected ? 'protected' : 'unprotected',
  ]
  try {
    const freeze = worksheet.getFreeze()
    if (freeze.ySplit > 0 || freeze.xSplit > 0) {
      status.push(`frozen: first ${freeze.ySplit} row(s), ${freeze.xSplit} column(s)`)
    }
  } catch {
    // freeze state unavailable
  }
  lines.push(`Status: ${status.join(', ')}`)

  // AutoFilter/DV install from the file only once the sheet finishes
  // indexing (captureSheetFileState marks that by filling sheetProtections),
  // so until then the grid-backed sections below under-report.
  if (fileMeta && state && !state.sheetProtections.has(sheetId)) {
    lines.push(
      '⚠️ This sheet is still indexing: the AutoFilter / conditional formatting / data validation ' +
        'sections below may be missing rules that exist in the file. Do NOT modify or clear those ' +
        'features based on this read — retry after indexing completes.',
    )
  }

  // A table column, a pivot field: names that are the text of a header cell,
  // read here as that cell reads everywhere else.
  const nameFrom = (
    name: string | undefined,
    headerSheetId: string,
    row: number,
    column: number,
  ): string | undefined => {
    const withheld = redactions.labelAt(headerSheetId, row, column)
    return withheld === null ? name : placeholderSource(withheld)
  }
  // What the file knows (a table's range, a pivot's source) is in the file's
  // coordinates; the marks are asked where the cells are on screen now, after
  // the rows and columns inserted or removed this session.
  const opsOf = (id: string) => state?.editJournal.structuralOps.get(id) ?? []
  const onScreen = (id: string, range: RangeBounds): RangeBounds | null =>
    opsOf(id).length === 0 ? range : fileRangeToScreenRange(opsOf(id), range)
  const nameFromFileCell = (
    name: string | undefined,
    headerSheetId: string,
    fileRow: number,
    fileColumn: number,
  ): string | undefined => {
    if (redactions.isEmpty) return name
    const row = fileToScreen(opsOf(headerSheetId), 'row', fileRow)
    const column = fileToScreen(opsOf(headerSheetId), 'column', fileColumn)
    // The header cell was deleted this session. The name outlives it, and
    // whether the cell was hidden can no longer be asked.
    if (row === null || column === null) return placeholderSource(UNKNOWN_REDACTION_LABEL)
    return nameFrom(name, headerSheetId, row, column)
  }
  const tableLines: string[] = []
  if (state) {
    for (const table of planFileTableRegistrations(state.file.sheets)) {
      if (table.sheetId !== sheetId) continue
      const columns = (table.columns ?? []).map((name, index) =>
        nameFromFileCell(name, sheetId, table.range.startRow, table.range.startColumn + index),
      )
      tableLines.push(
        `- ${table.tableName}: ${a1(onScreen(sheetId, table.range) ?? table.range)} columns[${columns.join(', ')}] (from file; structure read-only)`,
      )
    }
    for (const table of state.editJournal.tableAdds) {
      if (table.sheetId !== sheetId) continue
      const columns = table.columnNames.map((name, index) =>
        nameFrom(name, sheetId, table.area.startRow, table.area.startColumn + index),
      )
      tableLines.push(
        `- ${table.name}: ${a1(table.area)} columns[${columns.join(', ')}] (added this session)`,
      )
    }
  }
  if (tableLines.length > 0) {
    lines.push('Tables (formulas may use TableName[Column] with this exact casing):', ...tableLines)
  }

  if (fileMeta && fileMeta.pivotTables.length > 0) {
    lines.push(
      `Pivot tables: ${fileMeta.pivotTables.length} (output region read-only; recompute from source data with refresh_pivot):`,
    )
    for (const pivot of fileMeta.pivotTables) {
      const definition = state?.pivotDefinitions.get(pivot.path)
      if (!definition) {
        lines.push(`- ${pivot.outputRef}: definition not loaded`)
        continue
      }
      // Field names are the header row of the source range. A source that is
      // not a range of this workbook cannot say which cell a name came from,
      // so in a workbook that withholds anything every name is withheld. The
      // definition names the sheet as the file did, whatever it is called now.
      const fileSourceId = state ? pivotSourceSheetId(state, definition.sourceSheet) : undefined
      const sourceSheetId =
        fileSourceId !== undefined && workbook.getSheetBySheetId(fileSourceId)
          ? fileSourceId
          : undefined
      let source: RangeBounds | null = null
      try {
        if (sourceSheetId !== undefined)
          source = parseRange(definition.sourceRef.replace(/\$/g, ''))
      } catch {
        // a named or external source
      }
      const unknownName = placeholderSource(UNKNOWN_REDACTION_LABEL)
      /** whether a part of the source range (in file coordinates) holds a withheld cell now */
      const sourceHoldsWithheld = (sheet: string, part: RangeBounds): boolean => {
        const now = onScreen(sheet, part)
        return now === null || holdsWithheld(redactions, sheet, now)
      }
      const fieldName = (field: number, name: string | undefined): string | undefined => {
        if (redactions.isEmpty) return name
        if (source === null || sourceSheetId === undefined) return unknownName
        const cacheField = definition.fields[field]
        if (field > source.endColumn - source.startColumn) {
          // Past the source's columns. A calculated field is named by the
          // person. Anything else is a group Excel added (Years, Quarters,
          // "Phone2"): it is named after a base field and its members are
          // built from that column, and the definition does not say which
          // one, so any withheld cell in the source withholds it.
          if (cacheField?.formula !== undefined) return name
          return sourceHoldsWithheld(sourceSheetId, source) ? unknownName : name
        }
        const column = source.startColumn + field
        // A field grouped in place: its members are made from its column.
        if (
          cacheField?.grouping !== undefined &&
          sourceHoldsWithheld(sourceSheetId, { ...source, startColumn: column, endColumn: column })
        ) {
          return unknownName
        }
        return nameFromFileCell(name, sourceSheetId, source.startRow, column)
      }
      const axis = (fields: readonly number[]): (string | undefined)[] =>
        fields
          .filter((field) => field >= 0)
          .map((field) => fieldName(field, definition.fields[field]?.name))
          .filter(Boolean)
      const rows = axis(definition.rowFields)
      const cols = axis(definition.colFields)
      const values = definition.dataFields.map((dataField) =>
        fieldName(dataField.field, dataField.name),
      )
      // where the source is now: the sheet under its current name, the range on screen
      const sourceNow =
        sourceSheetId === undefined || source === null ? null : onScreen(sourceSheetId, source)
      const sourceLabel =
        sourceNow === null
          ? `${definition.sourceSheet}!${definition.sourceRef}`
          : `${workbook.getSheetBySheetId(sourceSheetId!)?.getSheetName() ?? definition.sourceSheet}!${a1(sourceNow)}`
      lines.push(
        `- ${pivot.outputRef}: rows[${rows.join(',')}] cols[${cols.join(',')}] values[${values.join(',')}]` +
          ` source=${sourceLabel}` +
          // The reasons quote field names: given whole only when nothing is withheld.
          (definition.unsupported.length === 0
            ? ' (recomputable)'
            : redactions.isEmpty
              ? ` (recompute unsupported: ${definition.unsupported.join('; ')})`
              : ' (recompute unsupported)'),
      )
    }
  } else if (fileMeta && fileMeta.pivotRanges.length > 0) {
    lines.push(
      `Pivot table output regions (read-only, writes are rejected): ${fileMeta.pivotRanges.map(a1).join(', ')}`,
    )
  }

  try {
    const filter = worksheet.getFilter()
    if (filter) {
      const bounds = filter.getRange().getRange()
      const criteria: string[] = []
      for (let column = bounds.startColumn; column <= bounds.endColumn; column += 1) {
        const columnCriteria = filter.getColumnFilterCriteria(column)
        if (!columnCriteria) continue
        const values = (columnCriteria.filters?.filters ?? []) as string[]
        // The kept values are cell values of that column.
        const withheld = holdsWithheld(redactions, sheetId, {
          startRow: bounds.startRow,
          endRow: bounds.endRow,
          startColumn: column,
          endColumn: column,
        })
        criteria.push(
          values.length === 0
            ? `${columnLabel(column)} has custom criteria`
            : withheld
              ? `${columnLabel(column)} keeps (withheld)`
              : `${columnLabel(column)} keeps [${values.slice(0, 10).join(', ')}${values.length > 10 ? ', …' : ''}]`,
        )
      }
      lines.push(
        `AutoFilter: ${a1(bounds)}${criteria.length > 0 ? `;${criteria.join(';')}` : ' (no column criteria)'}`,
      )
    } else {
      lines.push('AutoFilter: none')
    }
  } catch {
    lines.push('AutoFilter: read failed')
  }

  try {
    const rules = worksheet.getConditionalFormattingRules()
    if (rules.length === 0) {
      lines.push('Conditional formatting: none')
    } else {
      lines.push(
        `Conditional formatting: ${rules.length} rule(s) (clear_conditional_formats removes them all):`,
      )
      for (const rule of rules.slice(0, 20)) {
        const detail = rule.rule as unknown as Record<string, unknown>
        // A rule compares against a value the person typed, often the very
        // one in the cells it formats: dropped like a validation literal.
        const covered = (rule.ranges ?? []).some((range) =>
          holdsWithheld(redactions, sheetId, range),
        )
        const summary = ['type', 'subType', 'operator', 'value']
          .filter((key) => detail[key] !== undefined)
          .map((key) =>
            key === 'value' && covered
              ? 'value=(withheld)'
              : `${key}=${JSON.stringify(detail[key])}`,
          )
          .join(' ')
        lines.push(`- ${(rule.ranges ?? []).map(a1).join(',')}: ${summary}`)
      }
      if (rules.length > 20) lines.push(`- …${rules.length - 20} more`)
    }
  } catch {
    lines.push('Conditional formatting: read failed')
  }

  try {
    const validations = worksheet.getDataValidations()
    if (validations.length === 0) {
      lines.push('Data validation: none')
    } else {
      lines.push(`Data validation: ${validations.length} rule(s):`)
      for (const validation of validations.slice(0, 20)) {
        const rangeList = validation.getRanges()
        const ranges = rangeList.map((range) => range.getA1Notation()).join(',')
        const rule = validation.rule
        // A validation formula can carry the value itself — `cellIs equal
        // "13800138000"` is a rule that stores the secret. The rule still has
        // to be reported (the model must not break it), but on a range holding
        // withheld cells the formulas are dropped: their shape is the only part
        // that is not the reader's data.
        const covered = rangeList.some((range) =>
          holdsWithheld(redactions, sheetId, {
            startRow: range.getRow(),
            endRow: range.getLastRow(),
            startColumn: range.getColumn(),
            endColumn: range.getLastColumn(),
          }),
        )
        const parts = [rule.type, rule.operator, rule.formula1, rule.formula2].filter(
          (part) => part !== undefined && part !== '',
        )
        lines.push(
          covered
            ? `- ${ranges}: ${[rule.type, rule.operator, '(withheld)'].filter(Boolean).join(' ')}`
            : `- ${ranges}: ${parts.join(' ')}`,
        )
      }
    }
  } catch {
    lines.push('Data validation: read failed')
  }

  try {
    const names = workbook.getDefinedNames()
    lines.push(
      names.length === 0
        ? 'Defined names: none'
        : `Defined names: ${names
            .slice(0, 30)
            .map((name) => `${name.getName()} = ${name.getFormulaOrRefString()}`)
            .join('; ')}`,
    )
  } catch {
    lines.push('Defined names: read failed')
  }

  try {
    const notes = worksheet.getNotes()
    if (notes.length > 0) {
      lines.push(`Notes: ${notes.length}:`)
      for (const note of notes.slice(0, 20)) {
        // A note is cell-attached content, exactly like the cell's value, and
        // readers routinely write the same secret in both. Withholding the cell
        // without withholding its note would leak through the side door.
        const withheld = redactions.labelAt(sheetId, note.row, note.col)
        const text =
          withheld !== null
            ? placeholderSource(withheld)
            : note.note.length > 80
              ? `${note.note.slice(0, 80)}…`
              : note.note
        lines.push(`- ${columnLabel(note.col)}${note.row + 1}: ${text.replace(/\n/g, ' ')}`)
      }
    }
  } catch {
    // notes unavailable
  }

  if (state) {
    const visuals = [...state.file.visuals, ...state.editJournal.visualAdds].filter(
      (visual) => visual.sheetId === sheetId && visual.kind !== 'chart',
    )
    if (visuals.length > 0) {
      lines.push(`Shapes/images: ${visuals.length} (charts are listed in get_workbook_context):`)
      for (const visual of visuals.slice(0, 20)) {
        const origin = visual.id.startsWith('added-shape-')
          ? `id=${visual.id}, editable via edit_shape`
          : visual.id.startsWith('added-')
            ? 'added this session'
            : 'came with the file, not modifiable by the AI'
        const label =
          visual.kind === 'image'
            ? 'image'
            : visual.kind === 'ole'
              ? `embedded object ${visual.progId ?? ''}`
              : visual.kind === 'slicer'
                ? 'slicer'
                : `shape ${visual.shapeType ?? ''}`
        // A shape's text is typed or linked to a cell, and a slicer is
        // captioned with a field name, which is a header cell. The session
        // holds the text and not where it came from, so in a workbook that
        // withholds anything only text typed this session is given.
        const text =
          redactions.isEmpty || visual.id.startsWith('added-shape-')
            ? visual.text
            : placeholderSource(UNKNOWN_REDACTION_LABEL)
        lines.push(
          `- ${label} @ ` +
            `${columnLabel(visual.anchor.fromColumn)}${visual.anchor.fromRow + 1}` +
            `${visual.text ? ` text "${text}"` : ''} (${origin})`,
        )
      }
    }
    const pageSetup = state.editJournal.pageSetup.get(sheetId)
    if (pageSetup && Object.keys(pageSetup).length > 0) {
      lines.push(`Page setup pending save this session: ${JSON.stringify(pageSetup)}`)
    }
  }
  return lines.join('\n')
}

/// Explicit formatting only: cells whose merged style resolves to all
/// defaults are omitted, so the model sees a compact "what is styled" map.
export function readFormats(
  ctx: WorkbookReadContext,
  addresses: readonly string[],
  sheetId?: string,
): Record<string, CellFormatState> {
  const workbook = ctx.univerRef.current?.univerAPI.getActiveWorkbook()
  const worksheet =
    sheetId === undefined ? workbook?.getActiveSheet() : workbook?.getSheetBySheetId(sheetId)
  if (!worksheet) return {}
  const result: Record<string, CellFormatState> = {}
  for (const address of addresses) {
    const range = worksheet.getRange(address)
    let pattern = ''
    try {
      pattern = range.getNumberFormat()
    } catch {
      // number-format resolution can fail on never-touched cells; treat as General
    }
    const echo = toSelectionFormat(range.getCellStyleData() ?? {}, pattern)
    const format: Record<string, unknown> = {}
    if (echo.bold) format.bold = true
    if (echo.italic) format.italic = true
    if (echo.underline) format.underline = true
    if (echo.strike) format.strikethrough = true
    if (echo.fontFamily) format.fontFamily = echo.fontFamily
    if (echo.fontSize) format.fontSize = echo.fontSize
    if (echo.fontColor) format.fontColor = echo.fontColor
    if (echo.fillColor) format.fillColor = echo.fillColor
    if (echo.numberFormat && echo.numberFormat !== 'General')
      format.numberFormat = echo.numberFormat
    if (
      echo.horizontalAlignment === 'left' ||
      echo.horizontalAlignment === 'center' ||
      echo.horizontalAlignment === 'right'
    ) {
      format.horizontalAlign = echo.horizontalAlignment
    }
    if (
      echo.verticalAlignment === 'top' ||
      echo.verticalAlignment === 'center' ||
      echo.verticalAlignment === 'bottom'
    ) {
      format.verticalAlign = echo.verticalAlignment
    }
    if (echo.wrap) format.wrapText = true
    if (Object.keys(format).length > 0) result[address] = format as CellFormatState
  }
  return result
}

/**
 * `frozen` is the selection scope of the run in flight: `undefined` when no run
 * owns one (report the live grid selection), `null` when the user dropped the
 * scope off the composer chip, otherwise the send-time snapshot.
 */
export function getActiveSheetInfo(
  ctx: WorkbookReadContext,
  frozen?: FrozenSelection | null,
): ActiveSheetInfo {
  const workbook = ctx.univerRef.current?.univerAPI.getActiveWorkbook()
  const live = workbook?.getActiveRange()?.getA1Notation() ?? undefined
  // A frozen snapshot taken on another sheet has to carry its sheet name, or
  // the model reads a bare A1 as an address on whatever sheet is active now.
  const frozenLabel = frozen
    ? frozen.sheetId === workbook?.getActiveSheet()?.getSheetId()
      ? frozen.a1
      : `${workbook?.getSheetBySheetId(frozen.sheetId)?.getSheetName() ?? frozen.sheetId}!${frozen.a1}`
    : undefined
  const selection = frozen === undefined ? live : frozenLabel
  // The names are the text of the row-1 cells of the selected columns. With
  // one of those cells withheld the selection goes out as its range alone.
  const namedColumns = (): readonly string[] | undefined => {
    if (!frozen?.columns?.length) return undefined
    const redactions = redactionsOf(ctx)
    if (redactions.isEmpty) return frozen.columns
    let first: number
    try {
      first = parseRange(frozen.a1).startColumn
    } catch {
      return undefined
    }
    return frozen.columns.some(
      (_, index) => redactions.labelAt(frozen.sheetId, 0, first + index) !== null,
    )
      ? undefined
      : frozen.columns
  }
  const columns = frozenLabel ? namedColumns() : undefined
  const frozenFields = frozenLabel
    ? { selectionFrozen: true, ...(columns ? { selectionColumns: columns } : {}) }
    : {}
  // A chart's title is either typed or the text of a cell: a title linked to
  // a cell, or the name of the chart's only series, which is a header cell.
  // The chart the session holds carries the text and not where it came from,
  // so in a workbook that withholds anything the title is withheld unless it
  // was typed this session. Series values and category labels are not handed
  // to the model at all.
  const withholdsCells = !redactionsOf(ctx).isEmpty
  const chartTitle = (title: string, typed?: string): string =>
    typed !== undefined
      ? typed
      : withholdsCells && title !== ''
        ? placeholderSource(UNKNOWN_REDACTION_LABEL)
        : title
  const state = ctx.lazyWorkbookRef.current
  if (state) {
    const worksheet = workbook?.getActiveSheet()
    if (!workbook || !worksheet)
      return { mode: 'none', sheetId: '', sheetName: '', knownAddresses: [], sheets: [] }
    const sheetId = worksheet.getSheetId()
    const loaded = state.loadedRanges.get(sheetId)
    const loadedRange = loaded
      ? `${columnLabel(loaded.startColumn)}${loaded.startRow + 1}:` +
        `${columnLabel(loaded.endColumn)}${loaded.endRow + 1}`
      : undefined
    return {
      mode: 'lazy',
      streaming: !state.formulaMode,
      sheetId,
      sheetName: worksheet.getSheetName(),
      knownAddresses: [],
      loadedRange,
      sheets: workbook.getSheets().map((sheet) => {
        const extent = lazySheetScreenExtent(state, sheet.getSheetId())
        const meta = state.file.sheets.find((candidate) => candidate.id === sheet.getSheetId())
        const oversized = (meta?.sourceXmlBytes ?? 0) > MAX_PATCH_ENTRY_BYTES
        return {
          id: sheet.getSheetId(),
          name: sheet.getSheetName(),
          ...(extent ? { rows: extent.rows, columns: extent.columns } : {}),
          ...(oversized ? { readOnlyOversized: true } : {}),
        }
      }),
      selection,
      ...frozenFields,
      merges: worksheet.getMergedRanges().map((range) => range.getA1Notation()),
      // Session-added charts have no chart part yet; their visual id
      // doubles as the edit_chart path.
      charts: [...state.file.visuals, ...state.editJournal.visualAdds]
        .filter((visual) => visual.kind === 'chart' && (visual.chartPath || visual.chart))
        .map((visual) => {
          const path = visual.chartPath ?? visual.id
          return {
            path,
            title: chartTitle(
              visual.chart?.title ?? '',
              state.editJournal.chartEdits.get(path)?.title,
            ),
            types: visual.chart?.chartTypes.join('+') ?? '',
            sheetId: visual.sheetId,
          }
        }),
    }
  }
  const snapshot = ctx.adapterRef.current.getSnapshot()
  // The adapter has no active-sheet notion — resolve it from the grid (demo
  // Univer sheets reuse the snapshot ids), falling back to the first sheet.
  const activeId = workbook?.getActiveSheet()?.getSheetId()
  const sheet = snapshot.sheets.find((entry) => entry.id === activeId) ?? snapshot.sheets[0]
  if (!sheet) return { mode: 'none', sheetId: '', sheetName: '', knownAddresses: [], sheets: [] }
  return {
    mode: 'demo',
    sheetId: sheet.id,
    sheetName: sheet.name,
    revision: snapshot.revision,
    knownAddresses: Object.keys(sheet.cells),
    sheets: snapshot.sheets.map((entry) => {
      let maxRow = -1
      let maxColumn = -1
      for (const address of Object.keys(entry.cells)) {
        const cell = parseAddress(address)
        if (cell.row > maxRow) maxRow = cell.row
        if (cell.column > maxColumn) maxColumn = cell.column
      }
      return {
        id: entry.id,
        name: entry.name,
        ...(maxRow >= 0 ? { rows: maxRow + 1, columns: maxColumn + 1 } : {}),
      }
    }),
    selection,
    ...frozenFields,
    merges: sheet.merges ?? [],
    charts: snapshot.sheets.flatMap((entry) =>
      (entry.visuals ?? []).map((visual) => ({
        path: visual.id,
        title: chartTitle(visual.chart.title),
        types: visual.chart.chartTypes.join('+'),
        sheetId: visual.sheetId,
      })),
    ),
  }
}

export function readCells(
  ctx: WorkbookReadContext,
  addresses: readonly string[],
  sheetId?: string,
): Record<
  string,
  { value: CellScalar; formula?: string; rawValue?: CellScalar | undefined; isError?: boolean }
> {
  const result: Record<
    string,
    { value: CellScalar; formula?: string; rawValue?: CellScalar | undefined; isError?: boolean }
  > = {}
  const workbook = ctx.univerRef.current?.univerAPI.getActiveWorkbook()
  const state = ctx.lazyWorkbookRef.current
  const redactions = redactionsOf(ctx)
  if (state) {
    const worksheet =
      sheetId === undefined ? workbook?.getActiveSheet() : workbook?.getSheetBySheetId(sheetId)
    if (!worksheet) return result
    const targetId = sheetId ?? worksheet.getSheetId()
    const reader = lazyCellReader(worksheet)
    for (const address of addresses) {
      // All three fields, not just the rendered value: `formula` is the cell's
      // own text and `rawValue` the model value behind it, so projecting only
      // `value` would hand over the very number the reader hid.
      const withheld = redactions.labelAt(
        targetId,
        parseAddress(address).row,
        parseAddress(address).column,
      )
      if (withheld !== null) {
        result[address] = { value: placeholderSource(withheld) }
        continue
      }
      const cell = reader(address)
      // `value` is the rendered text and `rawValue` the model value behind it;
      // machine-facing callers (the MCP bridge, the save pipeline) need the
      // latter — see modelCellValue in univer-sync.ts.
      result[address] = cell.formula
        ? { value: cell.value, formula: cell.formula, rawValue: cell.rawValue }
        : cell.isError
          ? { value: cell.value, rawValue: cell.rawValue, isError: true }
          : { value: cell.value, rawValue: cell.rawValue }
    }
    return result
  }
  const sheets = ctx.adapterRef.current.getSnapshot().sheets
  const targetId = sheetId ?? workbook?.getActiveSheet()?.getSheetId()
  const sheet =
    sheets.find((s) => s.id === targetId) ?? (sheetId === undefined ? sheets[0] : undefined)
  if (!sheet) return result
  // The in-memory model stores only value:null for formula cells; computed
  // values live in Univer's formula engine, backfilled by reading the grid
  const worksheet =
    sheetId === undefined ? workbook?.getActiveSheet() : workbook?.getSheetBySheetId(sheetId)
  for (const address of addresses) {
    const position = parseAddress(address)
    const withheld = redactions.labelAt(sheet.id, position.row, position.column)
    if (withheld !== null) {
      result[address] = { value: placeholderSource(withheld) }
      continue
    }
    const cell = sheet.cells[address] ?? { value: null }
    if (cell.formula) {
      let computed = cell.value
      if (computed === null && worksheet) {
        try {
          computed = worksheet.getRange(address).getValue() ?? null
        } catch {
          /* fail-open */
        }
      }
      result[address] = { value: computed, formula: cell.formula }
    } else {
      result[address] = { value: cell.value }
    }
  }
  return result
}
