import type { Rect } from '../geometry'
import type { PdfChar, RawPath } from '../ir'
import { analyze, pathsOf } from './engine'

export function detectVectorRegions(
  paths: readonly RawPath[],
  chars: readonly PdfChar[],
  pageRect: Rect,
): Rect[] {
  return analyze('vector', pathsOf(paths), chars, pageRect)
}
