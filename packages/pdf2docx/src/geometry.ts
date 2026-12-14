import { analyze } from './analyze/engine'
/**
 * Geometry primitives shared by every layer. All comparisons go through the
 * tolerance helpers below — exact float equality on PDF coordinates is the
 * single biggest crash source in the reference implementation (pdf2docx).
 */

/** Axis-aligned rectangle in PDF page space: origin bottom-left, y grows up. */
export interface Rect {
  /** left */
  x0: number
  /** bottom */
  y0: number
  /** right */
  x1: number
  /** top */
  y1: number
}

export function minOf(values: readonly number[]): number {
  return Number(analyze('minimum', values))
}

export function maxOf(values: readonly number[]): number {
  return Number(analyze('maximum', values))
}

export const approxEq = (a: number, b: number, tol: number): boolean => analyze('approx', a, b, tol)
export const gteTol = (a: number, b: number, tol: number): boolean => analyze('gte', a, b, tol)
export const lteTol = (a: number, b: number, tol: number): boolean => analyze('lte', a, b, tol)
export const rectWidth = (r: Rect): number => analyze('rectWidth', r)
export const rectHeight = (r: Rect): number => analyze('rectHeight', r)
export const rectArea = (r: Rect): number => analyze('rectArea', r)
export const rectCenterX = (r: Rect): number => analyze('centerX', r)
export const rectCenterY = (r: Rect): number => analyze('centerY', r)
export function rectUnion(a: Rect, b: Rect): Rect {
  return rectUnionAll([a, b])
}

export function rectUnionAll(rects: readonly Rect[]): Rect {
  return analyze('unionAll', rects)
}

/** bounding box of a point list, accumulated in a loop: a single path can carry
 *  100k+ points (maps, CAD, chart exports) and Math.min(...points) would spread
 *  them as arguments, throwing past the engine's argument-count limit */
export function bboxOfPoints(points: readonly { x: number; y: number }[]): Rect {
  if (!points.length) return { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity }
  return analyze(
    'bbox',
    points.map(({ x, y }) => [x, y]),
  )
}

export function intersectArea(a: Rect, b: Rect): number {
  return analyze('intersectArea', a, b)
}

/** intersection ÷ area of `a` (how much of `a` sits inside `b`); 0 for empty `a` */
export function overlapRatio(a: Rect, b: Rect): number {
  return analyze('overlapRatio', a, b)
}

/** vertical overlap length ÷ the shorter rect's height (0 when either is flat) */
export function verticalOverlapRatio(a: Rect, b: Rect): number {
  return analyze('verticalOverlapRatio', a, b)
}

// ── 1-D intervals (x/y projections for tables & column detection, P3) ──

export interface Interval {
  lo: number
  hi: number
}

/** merge overlapping intervals, also closing gaps narrower than `minGap` */
export function mergeIntervals(intervals: readonly Interval[], minGap = 0): Interval[] {
  return analyze('mergeIntervals', intervals, minGap)
}

/** pairwise intersection of two merged interval lists */
export function intersectIntervals(a: readonly Interval[], b: readonly Interval[]): Interval[] {
  return analyze('intersectIntervals', a, b)
}

/** uncovered sub-intervals of [lo, hi] given merged `covered` */
export function complementIntervals(
  covered: readonly Interval[],
  lo: number,
  hi: number,
): Interval[] {
  return analyze('complementIntervals', covered, lo, hi)
}

/** median of a non-empty list; 0 for an empty one */
export function median(values: readonly number[]): number {
  return analyze('median', values.filter(Number.isFinite))
}

export function coverageRatio(boxes: readonly Rect[], widthPt: number, heightPt: number): number {
  return analyze('coverage', boxes, widthPt, heightPt)
}

export function printContentBox(
  candidate: Rect,
  inkBoxes: readonly Rect[],
  widthPt: number,
  heightPt: number,
): Rect | null {
  return analyze('printBox', candidate, inkBoxes, widthPt, heightPt)
}

/** `inner` spans at least `ratio` of `outer` in both dimensions (clipped to `outer`) */
export function coversBox(inner: Rect, outer: Rect, ratio: number): boolean {
  return analyze('coversBox', inner, outer, ratio)
}
