import { convert } from '../convert'
export interface ParsedNumber {
  kind: 'number'
  value: number
  /** numFmt code; 'General' for plain numbers */
  numFmt: string
}

export interface ParsedText {
  kind: 'text'
  text: string
}

export type ParsedCell = ParsedNumber | ParsedText

export function parseCellValue(raw: string): ParsedCell {
  return convert('xlsx.parse', raw)
}
