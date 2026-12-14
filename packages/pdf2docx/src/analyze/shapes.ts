import type { Rect } from '../geometry'
import type { RawSubpath, RawPath, PageShapes, Fill } from '../ir'
import { analyze, pathsOf } from './engine'
function takeFills<T>(name: string, fills: Fill[], ...args: unknown[]): T {
  const [remaining, result] = analyze<[Fill[], T]>(name, fills, ...args)
  fills.length = 0
  for (const f of remaining) fills.push(f)
  return result
}

export function rectOfSubpath(sub: RawSubpath): Rect | null {
  return analyze('rect', { ...sub, points: sub.points.map(({ x, y }) => [x, y]) })
}

export function normalizeShapes(
  paths: readonly RawPath[],
  opts?: { roundedRectEdges?: boolean },
): PageShapes {
  return analyze('shapes', pathsOf(paths), opts?.roundedRectEdges ?? false)
}

export function isNearWhite(hex: string): boolean {
  return analyze('nearWhite', hex)
}

export function hexLuminance(hex: string): number {
  return analyze('luminance', hex)
}

export function extractFullBleedTiles(
  shapes: PageShapes,
  charCount: number,
  widthPt: number,
  heightPt: number,
): Fill[] {
  const [remaining, tiles] = analyze<[PageShapes, Fill[]]>(
    'tiles',
    shapes,
    charCount,
    widthPt,
    heightPt,
  )
  Object.assign(shapes, remaining)
  return tiles
}

export function extractPageBackground(
  fills: Fill[],
  widthPt: number,
  heightPt: number,
  /** print content box (uniform margins): a fill covering it is the wash too */
  contentBox?: Rect | null,
): string | undefined {
  return (
    takeFills<string | null>('background', fills, widthPt, heightPt, contentBox ?? null) ??
    undefined
  )
}

export function extractBackgroundPanels(
  fills: Fill[],
  charBoxes: readonly Rect[],
  widthPt: number,
  heightPt: number,
  /** print content box: spines/banners are flush with ITS edges, not the paper's */
  contentBox?: Rect | null,
): Fill[] {
  return takeFills('backgroundPanels', fills, charBoxes, widthPt, heightPt, contentBox ?? null)
}

export function extractTextBackdrops(
  fills: Fill[],
  chars: ReadonlyArray<{ box: Rect; code: number; color: string }>,
  gridBoxes: readonly Rect[],
  widthPt: number,
  heightPt: number,
  curvedFills: readonly Fill[] = [],
  hasPageBackdrop = false,
): Fill[] {
  return takeFills(
    'backdrops',
    fills,
    chars,
    gridBoxes,
    widthPt,
    heightPt,
    curvedFills,
    hasPageBackdrop,
  )
}
