import { structure } from '../structure'

export function matchInlineMath(text: string): { raw: string; latex: string } | undefined {
  return structure<{ raw: string; latex: string } | null>('export.match', { text }) ?? undefined
}
export function containsMathSyntax(text: string): boolean {
  return structure('export.contains', { text })
}
