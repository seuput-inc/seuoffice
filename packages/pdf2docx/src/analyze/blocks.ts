import { analyze } from './engine'
import type { Line, TextBlock } from '../ir'

export interface BodyContext {
  bodyLeft: number
  bodyRight: number
}

export interface BlockOptions {
  /**
   * pin EVERY open-leaded line break as a hard break (P14 A). Slide pages
   * pass true: their layouts are hand-placed, their sections hug the content
   * (so the wrap-frame gates cannot fire), and rebuild widths far beyond the
   * content extent would otherwise fuse the stack into one line.
   */
  pinOpenLeadedBreaks?: boolean
}

export function bodyContextOf(lines: readonly Line[]): BodyContext {
  return analyze('body', lines)
}

export function isVerseStack(lines: readonly Line[]): boolean {
  return analyze('verse', lines)
}

export function groupIntoBlocks(
  rawLines: readonly Line[],
  body?: BodyContext,
  options: BlockOptions = {},
): TextBlock[] {
  const blocks = analyze<TextBlock[]>(
    'blocks',
    rawLines,
    body ?? null,
    options.pinOpenLeadedBreaks ?? false,
  )
  for (const block of blocks) block.kind = 'text'
  return blocks
}
