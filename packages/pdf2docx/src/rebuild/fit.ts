import { engineInvoke } from '../../../engine-wasm/src/index'
import { advanceWidths } from '../../../font-metrics/src/index'
import type { TextBlock } from '../ir'

export type SpanMeasurer = (
  text: string,
  family: string,
  sizePt: number,
  bold: boolean,
  italic: boolean,
) => number | null

export const systemFontMeasurer: SpanMeasurer = (text, family, sizePt, bold, italic) => {
  const widths = advanceWidths(family, text, sizePt, { bold, italic })
  if (!widths) return null
  const total = widths.reduce((a, b) => a + b, 0)
  return Number.isNaN(total) ? null : total / 20
}

export function preflightFitBlock(
  block: TextBlock,
  availWidthPt: number,
  measure: SpanMeasurer = systemFontMeasurer,
  opts: { strict?: boolean } = {},
): void {
  const updates = engineInvoke('pdfConvert.docx.fit', [
    JSON.stringify(block),
    JSON.stringify(availWidthPt),
    JSON.stringify(opts.strict === true),
    { measure },
  ]) as Array<[number, number | null]>
  let i = 0
  for (const line of block.lines)
    for (const span of line.spans) {
      const [size, spacing] = updates[i++]!
      span.fontSize = size
      if (spacing !== null) span.charSpacingPt = spacing
    }
}
