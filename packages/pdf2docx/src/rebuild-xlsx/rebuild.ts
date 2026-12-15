import type { FurnitureHf } from '../analyze/furniture'
import type { IrPage, TextBlock } from '../ir'
import { convert } from '../convert'
import { restoreSheet, type SheetSpec } from './workbook'

export function ptToColumnChars(pt: number): number {
  return convert('xlsx.width', pt)
}
export function flattenBlockText(block: TextBlock): string {
  return convert('xlsx.flatten', block)
}

// The worksheet model needs only text, tables and page geometry. Leave
// bitmap data and duplicate section views in the host.
function model(pages: IrPage[]) {
  if (pages.length > 4096) throw new Error('PDF worksheet limit exceeded')
  return pages.map(
    ({ index, widthPt, heightPt, blocks, scanned, degraded, degradedReason, footnotes }) => ({
      index,
      widthPt,
      heightPt,
      blocks: blocks.filter((b) => b.kind !== 'image'),
      scanned,
      degraded,
      degradedReason,
      footnotes,
    }),
  )
}
export function planPageGroups(pages: IrPage[]): number[][] {
  return convert('xlsx.groups', model(pages))
}
export interface RebuildXlsxResult {
  xlsx: Uint8Array
  warnings: string[]
  sheets: SheetSpec[]
}
export async function rebuildXlsx(
  pages: IrPage[],
  furnitureHf: readonly FurnitureHf[] = [],
): Promise<RebuildXlsxResult> {
  const result = convert<RebuildXlsxResult>('xlsx.rebuild', model(pages), furnitureHf)
  result.sheets.forEach(restoreSheet)
  return result
}
