import { structure } from '../structure'
import type { InlineRun, TreeTable } from './types'

/** one HTML-style cell as written in its row (covered positions omitted) */
export interface SpanCellInput {
  rowSpan?: number
  colSpan?: number
  header?: boolean
  paragraphs: InlineRun[][]
}

export function tableFromSpans(rows: SpanCellInput[][]): TreeTable {
  return structure('tree.spans', rows)
}
