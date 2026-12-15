import type { Paragraph, TextRun } from '../../../pptx-engine/src/types'
import { convert } from '../convert'
import type { TextBlock } from '../ir'

export interface TextBlockOptions {
  hardBreaks?: boolean
}

export function blockRuns(block: TextBlock, scale = 1, opts: TextBlockOptions = {}): TextRun[] {
  return convert('pptxRuns', block, scale, opts.hardBreaks ?? true)
}

export function textBlockParagraph(
  block: TextBlock,
  scale = 1,
  opts: TextBlockOptions = {},
): Paragraph {
  return convert('pptxParagraph', block, scale, opts.hardBreaks ?? true)
}
