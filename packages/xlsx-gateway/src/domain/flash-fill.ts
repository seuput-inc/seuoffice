import { callPivotEngine } from './pivot-wasm'
/// Excel Flash-Fill (the common subset): infer a template that rebuilds the
/// example outputs by concatenating source-column fields with literal glue.
/// Substring extraction and case mapping are out of scope — when the
/// examples cannot be explained by concatenation, we return null instead of
/// guessing.

export type FlashFillToken = { kind: 'literal'; text: string } | { kind: 'field'; index: number }

export type FlashFillTemplate = FlashFillToken[]

export interface FlashFillExample {
  readonly source: readonly string[]
  readonly output: string
}

/// Greedy scan of the first example: at each position prefer the longest
/// matching source field, otherwise consume one literal character. The
/// template must reproduce every example to count.
export function inferFlashFillTemplate(
  examples: readonly FlashFillExample[],
): FlashFillTemplate | null {
  return callPivotEngine('domain.inferFlashFillTemplate', [examples]) as FlashFillTemplate | null
}

export function applyFlashFillTemplate(
  template: FlashFillTemplate,
  source: readonly string[],
): string {
  return callPivotEngine('domain.applyFlashFillTemplate', [template, source]) as string
}
