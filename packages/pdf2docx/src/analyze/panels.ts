import type { TableBlock } from '../ir'
import { analyze, tableKinds } from './engine'

export function rowBoundaries(t: TableBlock): number[] | null {
  return analyze('rowBoundaries', t)
}

export function mergeSideBySidePanels(tables: TableBlock[]): {
  tables: TableBlock[]
  notes: string[]
} {
  const [merged, notes] = analyze<[TableBlock[], string[]]>('panels', tables)
  return { tables: tableKinds(merged), notes }
}
