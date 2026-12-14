import type { Line } from '../../../pdf2docx/src/ir'
import { structure } from '../structure'
import type { InlineRun } from './types'

export interface RunContext {
  pageNumberOf: (index: number) => number | undefined
  onNoteRef?: (id: string) => void
}

export function linesToRuns(
  lines: Line[],
  ctx: RunContext,
  seams: ReadonlySet<number> = new Set(),
): InlineRun[] {
  // Resolve only page links that actually call the host's index mapping.
  const pages: Record<number, number | undefined> = {}
  for (const line of lines)
    for (const span of line.spans) {
      const target = span.href?.match(/^#_pdfpage(\d+)$/)
      if (target && !span.invisible)
        pages[Number(target[1]) - 1] = ctx.pageNumberOf(Number(target[1]) - 1)
    }
  const { runs, refs } = structure<{ runs: InlineRun[]; refs: string[] }>('tree.inline', {
    lines,
    pages,
    seams: [...seams],
  })
  for (const id of refs) ctx.onNoteRef?.(id)
  return runs
}

export function runsText(runs: readonly InlineRun[]): string {
  return structure('tree.runsText', runs)
}
