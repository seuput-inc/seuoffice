/**
 * An error constant and text spelled like an error, from the file through the grid and a save
 * back to the file: the cache a save writes for a formula that passes a cell on (`=A1`) must be
 * of the kind that cell has once the session is done with it, and a reopen must read it so. The
 * grid is a stand-in with Univer's merge rules; the file, the save and the reopen are the
 * sidecar's own.
 */
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import type { ICellData } from '@univerjs/core'
import JSZip from 'jszip'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

import { saveWorkbookViaSidecar } from '@seuoffice/xlsx-gateway/gateway/xlsx-package-io'
import type { CellEdit } from '@seuoffice/xlsx-gateway/gateway/xlsx-gateway'
import { XlsxSidecarClient } from '../src/main/xlsx-sidecar-client'
import { formulaCacheValue, type SourceCellReader } from '../src/renderer/formula-values'
import {
  clearReplacedErrorConstants,
  lazyCellReader,
  modelCellValue,
  patchWorksheetRangeInner,
} from '../src/renderer/univer-sync'
import type { WorkbookRangeResult } from '../src/shared/desktop-api'

const SML = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'

/// Row 1: A1 the error constant #REF!, B1 a formula whose cache is the error #REF!, C1 the
/// error constant #FIELD! (a code of Excel's data types the grid's engine has no type for)
async function workbook(path: string): Promise<void> {
  const zip = new JSZip()
  zip.file(
    '[Content_Types].xml',
    `<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>`,
  )
  zip.file(
    '_rels/.rels',
    `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
  )
  zip.file(
    'xl/workbook.xml',
    `<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="${SML}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`,
  )
  zip.file(
    'xl/_rels/workbook.xml.rels',
    `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`,
  )
  zip.file(
    'xl/worksheets/sheet1.xml',
    `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="${SML}"><sheetData><row r="1">` +
      `<c r="A1" t="e"><v>#REF!</v></c>` +
      `<c r="B1" t="e"><f>A1</f><v>#REF!</v></c>` +
      `<c r="C1" t="e"><v>#FIELD!</v></c>` +
      `<c r="G1" t="e"><f t="array" ref="G1">C1</f><v>#FIELD!</v></c>` +
      `</row></sheetData></worksheet>`,
  )
  await writeFile(path, await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' }))
}

/// One row of grid cells, written the way Univer's set-range-values mutation merges a write
class Grid {
  readonly cells: ICellData[] = []

  write(column: number, data: ICellData): void {
    const cell: Record<string, unknown> = { ...this.cells[column] }
    for (const [key, value] of Object.entries(data)) {
      if (value === undefined) continue
      if (value === null) delete cell[key]
      else cell[key] = value
    }
    this.cells[column] = cell as ICellData
  }

  /// what the person typing into a cell sends: a set-range-values payload
  type(column: number, data: ICellData): void {
    const payload: Record<number, Record<number, ICellData>> = { 0: { [column]: { ...data } } }
    clearReplacedErrorConstants((_row, at) => this.cells[at], payload)
    this.write(column, payload[0]![column]!)
  }

  worksheet(): never {
    return {
      getRange: (rowOrAddress: number | string, column?: number) => {
        if (typeof rowOrAddress === 'string') {
          const cell = this.cells[rowOrAddress.charCodeAt(0) - 65]
          return {
            getFormula: () => cell?.f ?? '',
            getValue: () => cell?.v ?? null,
            getCellDatas: () => [[cell]],
          }
        }
        return {
          setValues: (matrix: ICellData[][]) =>
            matrix[0]!.forEach((data, offset) => this.write((column ?? 0) + offset, data)),
        }
      },
      getSheet: () => ({ getMergedCell: () => null, getColumnWidth: () => 64 }),
    } as never
  }

  /// the cells of the sheet as the save's cache follows a value passed on
  source(): SourceCellReader {
    const read = lazyCellReader(this.worksheet())
    return (address) => {
      const cell = read(address)
      return { formula: cell.formula, value: modelCellValue(cell), isError: cell.isError }
    }
  }
}

function sidecarBinaryPath(): string {
  const executable = process.platform === 'win32' ? 'xlsx-sidecar.exe' : 'xlsx-sidecar'
  return fileURLToPath(
    new URL(`../native/xlsx-engine/target/release/${executable}`, import.meta.url),
  )
}

type Opened = { sessionId: string; sheets: { id: string; columnCount: number }[] }

let directory = ''
let client: XlsxSidecarClient
const sessions: string[] = []

async function readRow(path: string): Promise<WorkbookRangeResult['cells']> {
  const opened = (await client.open(path)) as Opened
  sessions.push(opened.sessionId)
  const result = (await client.readRange({
    sessionId: opened.sessionId,
    sheetId: opened.sheets[0]!.id,
    range: { startRow: 0, endRow: 0, startColumn: 0, endColumn: opened.sheets[0]!.columnCount - 1 },
  })) as WorkbookRangeResult
  return result.cells
}

/// Opens the workbook into a grid that holds formulas as their cached values (a streamed sheet),
/// or in formula mode, where the engine computes them but for the caches it keeps
async function openInGrid(source: string, formulaMode = false): Promise<Grid> {
  const grid = new Grid()
  patchWorksheetRangeInner(
    grid.worksheet(),
    undefined,
    { startRow: 0, endRow: 0, startColumn: 0, endColumn: 6 },
    await readRow(source),
    [],
    [],
    [],
    null,
    formulaMode,
  )
  return grid
}

/// Saves `edits` with the cache each new formula of `formulas` gets, reopens, and reads row 1
async function saveAndReopen(
  source: string,
  grid: Grid,
  edits: CellEdit[],
  formulas: { column: number; formula: string; live: string }[],
): Promise<WorkbookRangeResult['cells']> {
  const target = join(directory, `saved-${sessions.length}.xlsx`)
  const cells = formulas.map(({ column, formula, live }) => {
    const value = formulaCacheValue(formula, live, grid.source())
    if (value === null) throw new Error(`no cache for ${formula}`)
    return { row: 0, column, value }
  })
  await saveWorkbookViaSidecar({
    client,
    sourcePath: source,
    targetPath: target,
    edits: [
      ...edits,
      ...formulas.map(({ column, formula }) => ({
        sheetName: 'Sheet1',
        row: 0,
        column,
        writeValue: true,
        cell: { value: null, formula },
      })),
    ],
    formulaValues: [{ sheetName: 'Sheet1', cells }],
  })
  return readRow(target)
}

const at = (cells: WorkbookRangeResult['cells'], column: number) =>
  cells.find((cell) => cell.column === column)

beforeAll(async () => {
  directory = await mkdtemp(join(tmpdir(), 'constant-error-save-'))
  client = new XlsxSidecarClient(sidecarBinaryPath())
})

afterAll(async () => {
  for (const sessionId of sessions) await client.close(sessionId).catch(() => undefined)
  client.stop()
  await rm(directory, { recursive: true, force: true })
})

describe('an error constant across a save and a reopen', () => {
  it('becomes text once text spelled like it is typed over it', async () => {
    const source = join(directory, 'typed-over.xlsx')
    await workbook(source)
    const grid = await openInGrid(source)
    // forced text ('#REF!), written as Univer's editor writes it: with the custom it copied
    grid.type(0, { v: '#REF!', t: 1, custom: { ...grid.cells[0]?.custom } })

    const row = await saveAndReopen(
      source,
      grid,
      [{ sheetName: 'Sheet1', row: 0, column: 0, writeValue: true, cell: { value: '#REF!' } }],
      [
        { column: 3, formula: '=A1', live: '#REF!' },
        { column: 4, formula: '=T(A1)', live: '#REF!' },
      ],
    )
    expect(at(row, 0)).toMatchObject({ value: '#REF!' })
    expect(at(row, 0)?.isError).toBeUndefined()
    expect(at(row, 3)).toMatchObject({ value: '#REF!', formula: '=A1' })
    expect(at(row, 3)?.isError).toBeUndefined()
    expect(at(row, 4)?.isError).toBeUndefined()
  })

  it('keeps the error a formula cached when the grid holds it as a value', async () => {
    const source = join(directory, 'streamed.xlsx')
    await workbook(source)
    const grid = await openInGrid(source)

    const row = await saveAndReopen(
      source,
      grid,
      [],
      [{ column: 3, formula: '=B1', live: '#REF!' }],
    )
    expect(at(row, 3)).toMatchObject({ value: '#REF!', formula: '=B1', isError: true })
  })

  it('keeps an error code the grid has no type for an error', async () => {
    const source = join(directory, 'field.xlsx')
    await workbook(source)
    const grid = await openInGrid(source)

    const row = await saveAndReopen(
      source,
      grid,
      [],
      [
        { column: 3, formula: '=C1', live: '#FIELD!' },
        { column: 4, formula: '=T(C1)', live: '#FIELD!' },
      ],
    )
    expect(at(row, 3)).toMatchObject({ value: '#FIELD!', formula: '=C1', isError: true })
    expect(at(row, 4)).toMatchObject({ value: '#FIELD!', isError: true })
  })

  // An array master whose cache is an error the engine has no type for keeps that cache in
  // formula mode, installed as a value: a formula passing it on saved its cache as text
  it('keeps the error an array formula cached in formula mode', async () => {
    const source = join(directory, 'array.xlsx')
    await workbook(source)
    const grid = await openInGrid(source, true)

    const row = await saveAndReopen(
      source,
      grid,
      [],
      [{ column: 3, formula: '=G1', live: '#FIELD!' }],
    )
    expect(at(row, 3)).toMatchObject({ value: '#FIELD!', formula: '=G1', isError: true })
  })
})
