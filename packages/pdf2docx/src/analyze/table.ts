import type { Rect } from '../geometry'
import type { Fill, PageShapes, PdfChar, Stroke, TableBlock } from '../ir'
import { analyze, tableKinds } from './engine'

export interface TableGrid {
  box: Rect
  /** column boundaries, left → right */
  xs: number[]
  /** row boundaries, top → bottom (descending y) */
  ys: number[]
  /** parallel to ys / xs */
  hLines: BoundaryLine[]
  vLines: BoundaryLine[]
  /** under-2×2 grid accepted as a closed text box (P18 C) — needs vetting */
  lowRank?: boolean
}

export interface CellLayout {
  rows: number
  cols: number
  /** [r][c] → anchor {r,c} of the covering cell */
  anchorOf: Array<Array<{ r: number; c: number }>>
  /** spans keyed by `r:c` anchor */
  spanOf: Map<string, { colSpan: number; rowSpan: number }>
}

export interface DetectedTables {
  tables: TableBlock[]
  /** chars that stay in the regular paragraph flow */
  remainingChars: PdfChar[]
}
interface BoundaryLine {
  pos: number
  /** covered intervals along the perpendicular axis */
  segments: Array<[number, number]>
  virtual: boolean
}

export function groupStrokes(strokes: readonly Stroke[]): Stroke[][] {
  return analyze<number[][]>('groupStrokes', strokes).map((group) => group.map((i) => strokes[i]!))
}

export function solveGrid(group: readonly Stroke[], allowLowRank = false): TableGrid | null {
  return analyze('grid', group, allowLowRank)
}

export function layoutCells(grid: TableGrid): CellLayout {
  type Pair = [number, number]
  const { rows, cols, anchors, spans } = analyze<{
    rows: number
    cols: number
    anchors: Pair[][]
    spans: [Pair, Pair][]
  }>('cells', grid)
  return {
    rows,
    cols,
    anchorOf: anchors.map((row) => row.map(([r, c]) => ({ r, c }))),
    spanOf: new Map(
      spans.map(([[r, c], [colSpan, rowSpan]]) => [r + ':' + c, { colSpan, rowSpan }]),
    ),
  }
}

export function trimGhostEdgeColumns(
  grid: TableGrid,
  chars: readonly PdfChar[],
  fills: readonly Fill[],
): TableGrid {
  return analyze('trimGrid', grid, chars, fills)
}

export function detectCellVAlign(
  cellBox: Rect,
  chars: readonly PdfChar[],
): 'center' | 'bottom' | undefined {
  return analyze<'center' | 'bottom' | null>('vAlign', cellBox, chars) ?? undefined
}

export function detectCellHAlign(
  cellBox: Rect,
  lines: readonly { box: Rect }[],
): 'center' | 'right' | undefined {
  return (
    analyze<'center' | 'right' | null>(
      'cellAlign',
      cellBox,
      lines.map(({ box }) => ({ box })),
    ) ?? undefined
  )
}

export function solveLatticeGrids(strokes: readonly Stroke[]): TableGrid[] {
  return analyze('lattice', strokes)
}

export function solvePageGrids(shapes: PageShapes): TableGrid[] {
  return analyze('pageGrids', shapes)
}

export function detectTables(
  shapes: PageShapes,
  chars: readonly PdfChar[],
  pageHeightPt?: number,
  pageWidthPt?: number,
): DetectedTables {
  const { tables, remaining } = analyze<{ tables: TableBlock[]; remaining: number[] }>(
    'tables',
    shapes,
    chars,
    pageHeightPt ?? null,
    pageWidthPt ?? null,
  )
  return { tables: tableKinds(tables), remainingChars: remaining.map((i) => chars[i]!) }
}
