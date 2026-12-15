import { convert } from '../convert'
export type CellValue = { kind: 'text'; text: string } | { kind: 'number'; value: number }

export const MAX_XLSX_ROWS = 1_048_576
export const MAX_XLSX_COLUMNS = 16_384
export const MAX_XLSX_CELL_TEXT = 32_767
export const MAX_XLSX_CELL_LINE_FEEDS = 253
export const MAX_XLSX_COLUMN_WIDTH = 255
export const MAX_XLSX_ROW_HEIGHT_PT = 409
export const MAX_XLSX_HEADER_FOOTER_TEXT = 255

export interface SheetCell {
  /** 0-based */
  row: number
  /** 0-based */
  col: number
  value?: CellValue
  /** style index; 0 = default */
  styleId: number
}

export interface SheetSpec {
  name: string
  cells: SheetCell[]
  /** per-column width in Excel character units; sparse (undefined = default) */
  colWidths?: Array<number | undefined>
  /** measured row heights in points, by 0-based row index */
  rowHeightsPt?: Map<number, number>
  /** merged ranges in A1 notation ("A1:B2") */
  merges?: string[]
  /** print header/footer strings, already &-encoded (repeated PDF furniture) */
  headerFooter?: { oddHeader?: string; oddFooter?: string }
  /** print setup: source-page paper geometry plus the sheet's printed page
   * number (&P restarts at 1 per sheet otherwise) */
  pageSetup?: {
    /** OOXML paper size code (1 = Letter, 9 = A4, …); omitted when unmatched */
    paperSize?: number
    orientation?: 'portrait' | 'landscape'
    firstPageNumber?: number
  }
}

export interface SheetNormalizationResult {
  sheet: SheetSpec
  warnings: string[]
}
function wire(input: SheetSpec) {
  return {
    ...input,
    rowHeightsPt: input.rowHeightsPt && [...input.rowHeightsPt],
    colWidths: input.colWidths?.map((n) => (n === undefined || Number.isFinite(n) ? n : String(n))),
  }
}
export function restoreSheet(sheet: SheetSpec): SheetSpec {
  if (sheet.rowHeightsPt) sheet.rowHeightsPt = new Map(sheet.rowHeightsPt)
  if (sheet.colWidths) sheet.colWidths = sheet.colWidths.map((n) => n ?? undefined)
  return sheet
}
export function normalizeSheetSpec(input: SheetSpec): SheetNormalizationResult {
  const result = convert<SheetNormalizationResult>('xlsx.normalize', wire(input))
  restoreSheet(result.sheet)
  return result
}
export function worksheetXml(input: SheetSpec): string {
  return convert('xlsx.worksheet', wire(input))
}
