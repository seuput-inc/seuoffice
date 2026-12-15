import type { TableBlock } from '../ir'
import { convert } from '../convert'

export function splitBandRows(block: TableBlock): TableBlock {
  const result = convert<TableBlock>('xlsx.split', block)
  result.kind = 'table'
  for (const row of result.rows)
    for (const cell of row) for (const text of cell.blocks) text.kind = 'text'
  return result
}
