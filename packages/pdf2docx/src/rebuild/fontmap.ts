import { engineInvoke } from '../../../engine-wasm/src/index'
import { isFamilyInstalled } from '../../../font-metrics/src/index'
import type { FurnitureHf } from '../analyze/furniture'
import type { IrPage, Span, TextBlock } from '../ir'

export type InstalledCheck = (family: string) => boolean
type Target = Pick<Span, 'fontFamily' | 'charSpacingPt'> & Partial<Pick<Span, 'fontSize'>>

// The host owns font discovery and the span objects shared by the flat
// reading order and the column view. Rust returns one edit per span.
function substitute(targets: Target[], installed: InstalledCheck): void {
  if (!targets.length) return
  const input = targets.map((s) => [s.fontFamily, s.fontSize, s.charSpacingPt])
  const edits = engineInvoke('pdfConvert.docx.families', [
    JSON.stringify(input),
    { installed, normalize: (name: string) => name.normalize('NFKC') },
  ]) as Array<[string, boolean]>
  for (const [i, target] of targets.entries()) {
    const [name, drop] = edits[i]!
    target.fontFamily = name
    if (drop) delete target.charSpacingPt
  }
}

export function resolveOutputFamily(family: string, installed: InstalledCheck): string {
  const target = { fontFamily: family }
  substitute([target], installed)
  return target.fontFamily
}

export function applyOutputFontSubstitutions(
  pages: IrPage[],
  furnitureHf: readonly FurnitureHf[] = [],
  installed: InstalledCheck = isFamilyInstalled,
): void {
  const targets: Target[] = []
  const add = (block: TextBlock): void => {
    for (const line of block.lines) for (const span of line.spans) targets.push(span)
  }
  for (const page of pages) {
    for (const block of page.blocks) {
      if (block.kind === 'text') add(block)
      if (block.kind === 'table')
        for (const row of block.rows) for (const cell of row) cell.blocks.forEach(add)
    }
    for (const note of page.footnotes ?? []) note.blocks.forEach(add)
  }
  for (const hf of furnitureHf) targets.push(hf)
  substitute(targets, installed)
}
