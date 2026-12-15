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
  // Rust strings cannot represent an isolated UTF-16 surrogate. Escape each
  // payload before joining so even pairs split across runs survive the wire.
  const lone = /[\ud800-\udfff]/u
  if (
    !runs.some(
      (r) => (r.kind === 'text' && lone.test(r.text)) || (r.kind === 'math' && lone.test(r.latex)),
    )
  ) {
    return structure('tree.runsText', runs)
  }
  const escaped = runs.map((r) => {
    if (r.kind === 'text') return { kind: r.kind, text: JSON.stringify(r.text).slice(1, -1) }
    if (r.kind === 'math') return { kind: r.kind, latex: JSON.stringify(r.latex).slice(1, -1) }
    return { kind: r.kind }
  })
  const joined = structure<string>('tree.runsText', escaped)
  // Only line-break runs can introduce raw newlines into escaped text.
  return JSON.parse('"' + joined.replaceAll('\n', '\\n') + '"') as string
}
