/**
 * The archive half of the CSV import: a delimited text becomes an xlsx.
 *
 * Desktop only. The parser lives in csv-import, which the sheets renderer
 * imports as well (Data › From Text/CSV), and a browser bundle cannot carry
 * a node stream — so the part that writes the archive stays here, where the
 * node APIs are.
 */

import { Readable } from 'node:stream'

import JSZip from 'jszip'

import {
  buildWorksheetXml,
  csvGridShape,
  csvRows,
  resolveImportDelimiter,
  worksheetXmlChunks,
  type CsvGridShape,
  type CsvImportOptions,
} from './csv-import'
import { callGateway } from './gateway-wasm'
import { DEFAULT_THEME_XML } from './xlsx-default-theme'
import { MINIMAL_STYLESHEET_XML } from './xlsx-default-styles'
import { validateSheetName } from './xlsx-sheets'

export async function csvToXlsxBuffer(
  csvText: string,
  sheetName = 'Sheet1',
  options?: CsvImportOptions,
): Promise<Buffer> {
  const delimiter = resolveImportDelimiter(csvText)
  const shape = csvGridShape(csvText, delimiter, options)
  if (shape.rows === 0) throw new Error('The CSV file has no data rows.')
  return xlsxBufferFromGrid(csvRows(csvText, delimiter), shape, sheetName, options)
}

/**
 * Open-path conversion. `delimiter` pins the split for callers that already
 * know the format (a .tsv); leaving it unset lets the sniffer and its
 * prose-shatter guard decide, which is right for a bare .csv but unreliable
 * for a tab-delimited file whose fields hold enough commas to out-count tabs.
 */
export async function csvToXlsxBufferForOpen(
  csvText: string,
  sheetName = 'Sheet1',
  delimiter?: string,
  options?: CsvImportOptions,
): Promise<{ buffer: Buffer; empty: boolean }> {
  const resolved = delimiter ?? resolveImportDelimiter(csvText)
  const shape = csvGridShape(csvText, resolved, options)
  const buffer = await xlsxBufferFromGrid(csvRows(csvText, resolved), shape, sheetName, options)
  return { buffer, empty: shape.rows === 0 }
}

/**
 * xlsx from the app's OWN comma-serialized sheet grid (AI create_document):
 * unlike the import path above, the delimiter is fixed to comma — cell text
 * may legitimately hold more semicolons/tabs than commas (csvField quotes
 * neither), and sniffing would then split the wrong columns — and an
 * all-empty grid becomes a valid blank workbook instead of an import error.
 */
export async function sheetCsvToXlsxBuffer(
  csvText: string,
  sheetName = 'Sheet1',
  options?: CsvImportOptions,
): Promise<Buffer> {
  const shape = csvGridShape(csvText, ',', options)
  return xlsxBufferFromGrid(csvRows(csvText, ','), shape, sheetName, options)
}

/** minimal empty workbook: the backing file for a "new blank spreadsheet" tab */
export async function blankXlsxBuffer(sheetName = 'Sheet1'): Promise<Buffer> {
  const shape: CsvGridShape = { rows: 0, columns: 1 }
  return xlsxBufferFromGrid([], shape, sheetName)
}

/**
 * The workbook for a grid, with the worksheet streamed into the archive: the
 * XML never exists as one string, and the archive takes it as it comes.
 */
async function xlsxBufferFromGrid(
  rows: Iterable<readonly string[]>,
  shape: CsvGridShape,
  sheetName: string,
  options?: CsvImportOptions,
): Promise<Buffer> {
  const zip = workbookArchive([sheetName])
  zip.file('xl/worksheets/sheet1.xml', worksheetXmlStream(rows, shape, options))
  return zip.generateAsync({
    type: 'nodebuffer',
    compression: 'DEFLATE',
    // the worksheet is a stream: without this the archive would collect it in
    // memory before compressing it, which is the cost the import cannot afford
    streamFiles: true,
  })
}

/**
 * The worksheet as a byte stream. The chunks go in as UTF-8, the encoding the
 * worksheet declares: the archive turns a string into UTF-16 bytes, which
 * would leave the XML unreadable.
 */
function worksheetXmlStream(
  rows: Iterable<readonly string[]>,
  shape: CsvGridShape,
  options?: CsvImportOptions,
): Readable {
  return Readable.from(
    (function* (): Generator<Buffer> {
      // The archive reads the worksheet as it compresses it, so the rows
      // arrive at the compressor's pace: the row count is the progress, and an
      // abort lands while the compression is still running (the error the
      // generator throws ends the archive).
      const chunks = worksheetXmlChunks(rows, shape, [], {
        onRow: (rowsWritten) => {
          options?.onProgress?.({
            phase: 'write',
            fraction: Math.min(rowsWritten / Math.max(shape.rows, 1), 1),
          })
        },
      })
      for (const chunk of chunks) {
        options?.signal?.throwIfAborted()
        yield Buffer.from(chunk, 'utf8')
      }
    })(),
  )
}

export interface MinimalWorksheet {
  readonly name: string
  readonly rows: readonly (readonly string[])[]
  /// A1 ranges to merge, e.g. "A1:B2".
  readonly merges?: readonly string[]
}

/** A minimal workbook of several sheets from plain cell text (the HTML table import). */
export async function xlsxBufferFromSheets(
  worksheets: readonly MinimalWorksheet[],
): Promise<Buffer> {
  if (worksheets.length === 0) throw new Error('A workbook needs at least one worksheet.')
  const zip = workbookArchive(worksheets.map((sheet) => sheet.name))
  worksheets.forEach((worksheet, index) => {
    zip.file(
      `xl/worksheets/sheet${index + 1}.xml`,
      buildWorksheetXml(worksheet.rows, worksheet.merges ?? []),
    )
  })
  return zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
}

function workbookArchive(names: readonly string[]): JSZip {
  for (const name of names) validateSheetName(name)
  const zip = new JSZip()
  const parts = callGateway<Record<string, string>>('imports.workbook', [names])
  for (const [path, xml] of Object.entries(parts)) zip.file(path, xml)
  zip.file('xl/theme/theme1.xml', DEFAULT_THEME_XML)
  zip.file('xl/styles.xml', MINIMAL_STYLESHEET_XML)
  return zip
}
