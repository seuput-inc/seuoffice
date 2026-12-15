/// HTML "spreadsheet" import for the open path. Web systems (Korean school and
/// government exports especially) hand out an HTML table named `.xls`; Excel
/// sniffs the content and opens it, so refusing it looks like a broken file.
/// Values only, like the CSV import: colspan/rowspan become merges and `<br>`
/// becomes a line break; styles and scripts are dropped.

import { decodeCsvBuffer, decoderFor } from './csv-import'
import { callGateway } from './gateway-wasm'
import { xlsxBufferFromSheets } from './csv-import-xlsx'

/// A workbook with more cells than this would not be usable in the grid and
/// would hold the main process too long while parsing a mislabelled page.
export const MAX_HTML_CELLS = 1_000_000
export const MAX_HTML_TABLES = 64

export interface HtmlTable {
  /// Sheet name declared by Excel's HTML export, when one could be matched.
  readonly name?: string
  readonly rows: readonly (readonly string[])[]
  /// A1 ranges to merge, e.g. "A1:B2".
  readonly merges: readonly string[]
}

export function decodeHtmlEntities(text: string): string {
  return callGateway('imports.entities', [text])
}

/// True when these bytes are a web page rather than an Excel/ODF container.
/// SpreadsheetML 2003 carries a `<Table>` element too, so it is excluded
/// explicitly and left to the workbook converter.
export function looksLikeHtmlWorkbook(head: Uint8Array): boolean {
  if (head.length === 0) return false
  // Real containers are never HTML, even if compressed bytes happen to spell
  // a tag in the first block.
  if (head[0] === 0x50 && head[1] === 0x4b) return false
  if (head[0] === 0xd0 && head[1] === 0xcf && head[2] === 0x11 && head[3] === 0xe0) return false
  let text: string
  if (head[0] === 0xff && head[1] === 0xfe) {
    text = new TextDecoder('utf-16le').decode(head.subarray(2))
  } else if (head[0] === 0xfe && head[1] === 0xff) {
    text = new TextDecoder('utf-16be').decode(head.subarray(2))
  } else {
    text = new TextDecoder('windows-1252').decode(head)
  }
  return callGateway('imports.probe', [text.slice(0, 8193)])
}

/// Reads the charset the page declares, then falls back to the CSV sniffing
/// (BOM, strict UTF-8, then the legacy charsets Excel writes).
export async function decodeHtmlBuffer(bytes: Uint8Array, preferred?: string): Promise<string> {
  const bom =
    (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) ||
    (bytes[0] === 0xff && bytes[1] === 0xfe) ||
    (bytes[0] === 0xfe && bytes[1] === 0xff)
  if (!bom) {
    const head = new TextDecoder('windows-1252').decode(bytes.subarray(0, 4_096))
    const declared = callGateway<string | null>('imports.charset', [head])
    if (declared !== null) {
      try {
        const Decoder = await decoderFor(declared)
        const decoded = new Decoder(declared).decode(bytes)
        // A wrong declaration (a UTF-8 page labelled euc-kr or the reverse)
        // shows up as replacement characters; let the sniffer try instead.
        if (!decoded.includes('\uFFFD')) return decoded
      } catch {
        // an unknown label: let the sniffer decide
      }
    }
  }
  return decodeCsvBuffer(bytes, preferred)
}

export function parseHtmlTables(html: string): HtmlTable[] {
  return callGateway('imports.html', [html])
}

/// Builds the workbook. `name` on a table is used only when the caller mapped
/// the tables to declared worksheet names; otherwise the names are numbered.
export async function htmlTablesToXlsxBuffer(
  tables: readonly HtmlTable[],
  defaultSheetName = 'Sheet1',
): Promise<Buffer> {
  if (tables.length === 0) throw new Error('The HTML page has no tables.')
  const names = callGateway<string[]>('imports.names', [
    tables.map((table) => table.name ?? null),
    defaultSheetName,
  ])
  return xlsxBufferFromSheets(tables.map((table, index) => ({ ...table, name: names[index]! })))
}
