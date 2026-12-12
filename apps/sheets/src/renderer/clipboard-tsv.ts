/**
 * Clipboard plain-text interop. Univer's copy joins raw cell text with
 * tabs — booleans land as 1/0 and embedded newlines go out unquoted (as bare
 * \r), so Excel/Numbers/scripts mis-parse the paste. Wrap the clipboard
 * service's content generation and rebuild the plain slice with Excel's TSV
 * conventions: TRUE/FALSE for booleans, CSV-style quoting for fields carrying
 * tabs/newlines/quotes, newlines normalized to \n.
 */
import {
  CellModeEnum,
  CellValueType,
  IUniverInstanceService,
  extractPureTextFromCell,
  type ICellData,
} from '@univerjs/core'
import { LexerTreeBuilder } from '@univerjs/engine-formula'
import { ISheetClipboardService } from '@univerjs/preset-sheets-core'
import { IClipboardInterfaceService } from '@univerjs/ui'
import { clipboardPictureIsRendering } from '@seuoffice/ui/clipboard-picture'

import { sheetOps } from './sheet-ops'
import type { UniverRuntime } from './univer-state'

type ClipboardCell = ICellData & { displayV?: string }

/// Extract the grid's formatted cell text before passing it to the codec.
export function clipboardCellText(cell: ClipboardCell | null | undefined): string {
  if (!cell) return ''
  if (
    cell.t === CellValueType.BOOLEAN &&
    (cell.v === null || cell.v === undefined || cell.v === '')
  ) {
    return ''
  }
  return cell.t === CellValueType.BOOLEAN
    ? Number(cell.v) === 0
      ? 'FALSE'
      : 'TRUE'
    : (cell.displayV ??
        // extractPureTextFromCell strips \r line breaks — keep string values
        // verbatim so embedded newlines survive to be quoted below
        (typeof cell.v === 'string' ? cell.v : extractPureTextFromCell(cell)))
}

export function serializeClipboardRows(rows: readonly (readonly string[])[]): string {
  return sheetOps<string>('clipboard', { kind: 'serialize', rows })
}

export function clipboardField(cell: ClipboardCell | null | undefined): string {
  return serializeClipboardRows([[clipboardCellText(cell)]])
}

export function relocateClipboardFormula(formula: string, rows: number, columns: number): string {
  return sheetOps<string>('clipboard', { kind: 'shift', formula, rows, columns })
}

/// The whole plain-text clipboard slice: fields per (row, column) of the
/// copied discrete range (absolute coordinates, filtered rows already gone).
export function plainTextFromCells(
  rows: readonly number[],
  columns: readonly number[],
  cellAt: (row: number, column: number) => ClipboardCell | null | undefined,
): string {
  return serializeClipboardRows(
    rows.map((row) => columns.map((column) => clipboardCellText(cellAt(row, column)))),
  )
}

interface CopyContent {
  plain: string
  discreteRange: { rows: number[]; cols: number[] }
}

interface CellBounds {
  startRow: number
  endRow: number
  startColumn: number
  endColumn: number
}

interface CellMatrixLike {
  getValue(row: number, column: number): ClipboardCell | null | undefined
}

interface MatrixSource {
  getMatrixWithMergedCells(
    row: number,
    column: number,
    endRow: number,
    endColumn: number,
    dataMode?: CellModeEnum,
  ): CellMatrixLike
}

/// Runs `generate` (Univer's copy) while recording the merged-cell matrix it
/// reads in both-value mode. Reading it a second time for the plain slice runs
/// every copied cell through the interceptor chain again — on a large bordered
/// range with formatting rules that was a sizable share of the copy freeze.
/// The recording is returned only when it covers `bounds()`.
export function generateWithCapturedMatrix<T>(
  worksheet: MatrixSource,
  generate: () => T,
  bounds: (result: T) => CellBounds | null,
): { result: T; matrix: CellMatrixLike | null } {
  let captured: { area: CellBounds; matrix: CellMatrixLike } | null = null
  const read = worksheet.getMatrixWithMergedCells
  const recorder: MatrixSource['getMatrixWithMergedCells'] = function (
    this: MatrixSource,
    row,
    column,
    endRow,
    endColumn,
    dataMode,
  ) {
    const matrix = read.call(this, row, column, endRow, endColumn, dataMode)
    if (!captured && dataMode === CellModeEnum.Both) {
      captured = { area: { startRow: row, endRow, startColumn: column, endColumn }, matrix }
    }
    return matrix
  }
  Object.defineProperty(worksheet, 'getMatrixWithMergedCells', {
    value: recorder,
    configurable: true,
    writable: true,
  })
  let result: T
  try {
    result = generate()
  } finally {
    // drop the shadow so the prototype method shows through again
    delete (worksheet as Partial<MatrixSource>).getMatrixWithMergedCells
  }
  const wanted = bounds(result)
  const hit = captured as { area: CellBounds; matrix: CellMatrixLike } | null
  const covers =
    hit !== null &&
    wanted !== null &&
    hit.area.startRow <= wanted.startRow &&
    hit.area.endRow >= wanted.endRow &&
    hit.area.startColumn <= wanted.startColumn &&
    hit.area.endColumn >= wanted.endColumn
  return { result, matrix: covers ? hit.matrix : null }
}

function discreteBounds(content: CopyContent | null | undefined): CellBounds | null {
  const rows = content?.discreteRange.rows
  const cols = content?.discreteRange.cols
  if (!rows?.length || !cols?.length) return null
  return {
    // The discrete range is ordered. Spreading a whole column into min/max
    // can exceed the JS engine's argument limit before the copy completes.
    startRow: rows[0]!,
    endRow: rows[rows.length - 1]!,
    startColumn: cols[0]!,
    endColumn: cols[cols.length - 1]!,
  }
}

// Keyboard and toolbar paste enter the grid through different methods.
// Convert TSV to a table before either path splits fields or treats the
// entire text as a single cell. Existing HTML keeps its styles and copy id.
export interface ClipboardPaste {
  legacyPaste(html?: string, text?: string, files?: File[]): Promise<boolean>
  _pastePlainText(text: string, pasteType: string): Promise<boolean>
  _pasteHTML(html: string, pasteType: string): Promise<boolean>
  _pasteUSM(
    data: unknown,
    target: unknown,
    pasteType: string,
    source?: { copyType: string },
  ): boolean
}

function tableForPaste(text: string): string | undefined {
  return /[\r\n\t]|^"/.test(text)
    ? sheetOps<string>('clipboard', { kind: 'table', text })
    : undefined
}

// A click puts DOM focus on the button. Paste cells through the same sheet
// command as Ctrl+V, preserving the original HTML's copy id and withheld mark.
// Leave pictures and the guarded cache fallback to the native paste command.
export async function pasteFromRibbon(
  read: () => Promise<readonly Pick<ClipboardItem, 'types' | 'getType'>[]>,
  execute: (
    id: string,
    params?: { htmlContent?: string; textContent?: string },
  ) => Promise<unknown>,
): Promise<void> {
  const [item] = await read()
  if (item) {
    const slice = async (mime: string) =>
      item.types.includes(mime) ? (await item.getType(mime)).text() : ''
    const htmlContent = await slice('text/html')
    if (clipboardPictureIsRendering(htmlContent, '')) {
      await execute('sheet.command.paste-by-short-key', { htmlContent })
      return
    }
    if (!htmlContent) {
      const textContent = await slice('text/plain')
      if (clipboardPictureIsRendering('', textContent)) {
        await execute('sheet.command.paste-by-short-key', { textContent })
        return
      }
    }
  }
  await execute('univer.command.paste')
}

export function installClipboardPaste(
  service: ClipboardPaste,
  lexer: Pick<LexerTreeBuilder, 'moveFormulaRefOffset'>,
  system: Pick<IClipboardInterfaceService, 'read'>,
): { dispose(): void } {
  const { legacyPaste, _pastePlainText, _pasteUSM } = service
  service.legacyPaste = (html, text, files) =>
    legacyPaste.call(
      service,
      html || (!files?.length && text ? tableForPaste(text) : undefined),
      text,
      files,
    )
  service._pastePlainText = (text, pasteType) => {
    const table = tableForPaste(text)
    return table
      ? service._pasteHTML(table, pasteType)
      : _pastePlainText.call(service, text, pasteType)
  }
  // The grid builds clipboard mutations synchronously. Use the same offset
  // rule as Paste Special while it resolves shared and tiled formulas.
  service._pasteUSM = (data, target, pasteType, source) => {
    if (source?.copyType !== 'COPY') return _pasteUSM.call(service, data, target, pasteType, source)
    const move = lexer.moveFormulaRefOffset
    lexer.moveFormulaRefOffset = (formula, dx, dy, ignoreAbsolute) =>
      ignoreAbsolute
        ? move.call(lexer, formula, dx, dy, ignoreAbsolute)
        : relocateClipboardFormula(formula, dy, dx)
    try {
      return _pasteUSM.call(service, data, target, pasteType, source)
    } finally {
      lexer.moveFormulaRefOffset = move
    }
  }
  // The browser can expose the clipboard API while rejecting its promise
  // in an embedded frame. An empty read lets the grid use its guarded copy
  // cache, just as it does on browsers without the API.
  const read = system.read
  // The injected reader is lazy. Its proxy caches a bound method on the
  // first read, so a normal assignment would only change the backing object.
  const readOrCache = async () => {
    try {
      return await read.call(system)
    } catch (error) {
      if (error instanceof DOMException && error.name === 'NotAllowedError') return []
      throw error
    }
  }
  Object.defineProperty(system, 'read', { value: readOrCache, configurable: true, writable: true })
  return {
    dispose() {
      service.legacyPaste = legacyPaste
      service._pastePlainText = _pastePlainText
      service._pasteUSM = _pasteUSM
      Object.defineProperty(system, 'read', { value: read, configurable: true, writable: true })
    },
  }
}

export function installTsvClipboardFix(runtime: UniverRuntime): { dispose(): void } {
  const injector = runtime.univer.__getInjector()
  const instanceService = injector.get(IUniverInstanceService)
  const clipboardService = injector.get(ISheetClipboardService) as {
    generateCopyContent(
      workbookId: string,
      worksheetId: string,
      range: unknown,
      options?: { copyHookType?: string },
    ): CopyContent | null | undefined
  }
  const paste = installClipboardPaste(
    clipboardService as unknown as ClipboardPaste,
    injector.get(LexerTreeBuilder),
    injector.get(IClipboardInterfaceService),
  )
  const original = clipboardService.generateCopyContent.bind(clipboardService)
  clipboardService.generateCopyContent = (workbookId, worksheetId, range, options) => {
    // Special copies (formula-only) keep Univer's plain text.
    if (options?.copyHookType && options.copyHookType !== 'default-copy') {
      return original(workbookId, worksheetId, range, options)
    }
    const worksheet = instanceService
      .getUniverSheetInstance(workbookId)
      ?.getSheetBySheetId(worksheetId)
    if (!worksheet) return original(workbookId, worksheetId, range, options)
    const { result: content, matrix: captured } = generateWithCapturedMatrix(
      worksheet as unknown as MatrixSource,
      () => original(workbookId, worksheetId, range, options),
      discreteBounds,
    )
    if (!content) return content
    try {
      const { rows, cols } = content.discreteRange
      const bounds = discreteBounds(content)
      if (!bounds) return content
      const matrix =
        captured ??
        worksheet.getMatrixWithMergedCells(
          bounds.startRow,
          bounds.startColumn,
          bounds.endRow,
          bounds.endColumn,
          CellModeEnum.Both,
        )
      const plain = plainTextFromCells(
        rows,
        cols,
        (row, column) => matrix.getValue(row, column) ?? null,
      )
      return { ...content, plain }
    } catch {
      return content
    }
  }
  return {
    dispose: () => {
      paste.dispose()
      clipboardService.generateCopyContent = original
    },
  }
}
