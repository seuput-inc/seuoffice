/** Individual passes of the shared PDF analyzer. The host retains images,
 * source references and the list sequence across calls. */
import type { Interval, Rect } from '../geometry'
import type {
  Dir,
  FootnoteIR,
  ImageBlock,
  Line,
  ListInfo,
  PageSection,
  PageShapes,
  PdfChar,
  Span,
  Stroke,
  TableBlock,
  TextBlock,
} from '../ir'
import { analyze, unitRef } from './engine'

export interface RawLine {
  /** visible chars in order (whitespace kept for the word layer) */
  chars: PdfChar[]
  baseline: number
  box: Rect
  endsWithHyphen: boolean
}

export interface Word {
  chars: PdfChar[]
  text: string
  box: Rect
  /** separated from the previous word by a (real or inferred) space */
  spaceBefore: boolean
  /**
   * measured advance of the single REAL space char before this word (pt):
   * how wide that space actually renders (P15 A). Absent for inferred
   * spaces, generated spaces and multi-space runs.
   */
  spaceAdvancePt?: number
}

export interface WordOptions {
  /**
   * Infer word gaps from x geometry (default). Reordered RTL lines pass false:
   * their gaps were materialized as space chars while the sequence was still
   * visual, and x distances between logical neighbours mean nothing.
   */
  inferSpaces?: boolean
}

export interface LineUnit {
  /** chars in x order; interior whitespace kept (word boundaries), edges trimmed */
  chars: PdfChar[]
  box: Rect
  baseline: number
  /** index of the source RawLine; units of one visual line share it */
  lineIndex: number
  /** word count (CJK counts one per char) — the "sentence-ness" signal */
  wordCount: number
  /** median font size of the unit's chars */
  fontSize: number
}

export interface UnitRow {
  units: LineUnit[]
  box: Rect
  baseline: number
}

export interface SectionElement {
  box: Rect
  unit?: LineUnit
  block?: TableBlock | ImageBlock | TextBlock
}

export interface LayoutColumn {
  box: Rect
  elements: SectionElement[]
}

export interface LayoutSection {
  box: Rect
  /** columns in LAYOUT order (left → right); reading order comes from `dir` */
  columns: LayoutColumn[]
  /** surviving internal gutters, layout order */
  gutters: Interval[]
  /** first-strong direction over the section's text (column reading order) */
  dir: Dir
}

interface ParsedMarker {
  kind: 'bullet' | 'ordered'
  /** dash-family bullet: needs hanging-indent corroboration */
  weak: boolean
  value?: number
  /** multi style: all outline ordinals ("3.1.15." → [3, 1, 15]) */
  values?: number[]
  style?: ListInfo['style']
  /** marker text incl. trailing whitespace, in text units (to strip) */
  text: string
}

export interface ListSeq {
  next: number
  /** the ordered run accepted last, with its terminal ordinal */
  lastOrdered?: {
    value: number
    style: NonNullable<ListInfo['style']>
    level: number
    seqId: number
    start: number
  }
}

export interface DecorResult {
  /** vertical decorative strays seen and skipped (doc-level warning) */
  ignoredVertical: number
  /** hostless bars dropped over the per-page cap (doc-level warning) */
  droppedBars: number
}

export interface DetectedFootnotes {
  /** page chars with note lines removed and anchors collapsed */
  bodyChars: PdfChar[]
  footnotes: FootnoteIR[]
}

export interface EmptyFrame {
  box: Rect
  color: string
  widthPt: number
}

export interface StyledChars {
  chars: PdfChar[]
  warnings: string[]
  /** strokes that became run underline/strikethrough (the P7 decor pass skips them) */
  consumedStrokes: Set<Stroke>
}

export interface DetectedTocRows {
  blocks: TextBlock[]
  /** units that stay in the regular flow */
  remainingUnits: LineUnit[]
}

export function clusterCombiningMarks(chars: readonly PdfChar[]): PdfChar[] {
  return analyze('cluster', chars)
}
export function groupIntoLines(chars: readonly PdfChar[]): RawLine[] {
  return analyze('lines', chars)
}
export function groupIntoWords(chars: readonly PdfChar[], options: WordOptions = {}): Word[] {
  const words = analyze<
    (Omit<Word, 'chars' | 'spaceAdvancePt'> & { chars: number[]; spaceAdvancePt: number | null })[]
  >('words', chars, options.inferSpaces ?? true)
  return words.map(({ chars: indices, spaceAdvancePt, ...word }) => ({
    ...word,
    chars: indices.map((i) => chars[i]!),
    ...(spaceAdvancePt === null ? {} : { spaceAdvancePt }),
  }))
}
export function spaceGapThreshold(fontSize: number, medianCharGap: number): number {
  return analyze('spaceGap', fontSize, medianCharGap)
}
export function isLetterSpacedLine(chars: readonly PdfChar[]): boolean {
  return analyze('letterSpaced', chars)
}
export function medianCharGap(chars: readonly PdfChar[]): number {
  return analyze('medianGap', chars)
}
export function buildSpans(words: readonly Word[]): Span[] {
  return analyze('spans', words)
}
export function isBoldChar(c: PdfChar): boolean {
  return analyze('bold', c)
}
export function normalizeArabicForms(chars: readonly PdfChar[]): PdfChar[] {
  return analyze('arabic', chars)
}
export function reorderVisualToLogical(chars: readonly PdfChar[]): PdfChar[] {
  return analyze('logical', chars)
}
export function lineHasRtl(chars: readonly PdfChar[]): boolean {
  return analyze('rtl', chars)
}
export function firstStrongDir(lines: readonly Line[]): Dir {
  return analyze('direction', lines)
}
export function columnGapThreshold(fontSize: number, lineGap: number): number {
  return analyze('columnGap', fontSize, lineGap)
}
export function splitIntoUnits(lines: readonly RawLine[]): LineUnit[] {
  const groups = analyze<Omit<LineUnit, 'lineIndex'>[][]>('units', lines)
  return groups.flatMap((units, lineIndex) => units.map((unit) => ({ ...unit, lineIndex })))
}
export function clusterUnitRows(units: readonly LineUnit[]): UnitRow[] {
  const rows = analyze<(Omit<UnitRow, 'units'> & { units: number[] })[]>('rows', units.map(unitRef))
  return rows.map((row) => ({ ...row, units: row.units.map((i) => units[i]!) }))
}

type SectionRefs = Omit<LayoutSection, 'columns'> & {
  columns: { box: Rect; elements: { source: number }[] }[]
}
function restoreSections(
  sections: SectionRefs[],
  elements: readonly SectionElement[],
): LayoutSection[] {
  return sections.map((s) => ({
    ...s,
    columns: s.columns.map((c) => ({ ...c, elements: c.elements.map((e) => elements[e.source]!) })),
  }))
}

export function detectSections(
  elements: readonly SectionElement[],
  pageHeightPt: number,
  pageWidthPt?: number,
): LayoutSection[] {
  return restoreSections(analyze('sections', elements, pageHeightPt, pageWidthPt ?? null), elements)
}
export function mergeTwinSections(sections: LayoutSection[]): LayoutSection[] {
  const elements: SectionElement[] = []
  const refs = sections.map((s) => ({
    ...s,
    columns: s.columns.map((c) => ({
      ...c,
      elements: c.elements.map((e) => ({ box: e.box, source: elements.push(e) - 1 })),
    })),
  }))
  return restoreSections(analyze('mergeSections', refs), elements)
}

function textBlocks(blocks: TextBlock[]): TextBlock[] {
  for (const b of blocks) b.kind = 'text'
  return blocks
}

export function parseListMarker(line: Line): ParsedMarker | null {
  return analyze('marker', line)
}
export function detectListBlocks(
  blocks: TextBlock[],
  seq: ListSeq,
  fallbackBodyLeftX0?: number,
): TextBlock[] {
  const [result, next] = analyze<[TextBlock[], ListSeq]>(
    'lists',
    blocks,
    seq,
    fallbackBodyLeftX0 ?? null,
  )
  seq.next = next.next
  seq.lastOrdered = next.lastOrdered
  return textBlocks(result)
}
export function hasDotLeaderRun(chars: readonly PdfChar[]): boolean {
  return analyze('leader', chars)
}
export function detectTocBlocks(blocks: TextBlock[]): TextBlock[] {
  const result = analyze<TextBlock[]>('toc', blocks)
  return result.some((block) => block.tocEntry) ? textBlocks(result) : blocks
}
export function detectTocRows(units: readonly LineUnit[]): DetectedTocRows {
  const [blocks, remaining] = analyze<[TextBlock[], number[]]>('tocRows', units.map(unitRef))
  return { blocks: textBlocks(blocks), remainingUnits: remaining.map((i) => units[i]!) }
}
export function applyTextShapeStyles(
  chars: readonly PdfChar[],
  shapes: PageShapes,
  tableBoxes: readonly Rect[],
  pageArea: number,
): StyledChars {
  const [styled, warnings, consumed] = analyze<[PdfChar[], string[], number[]]>(
    'styles',
    chars,
    shapes,
    tableBoxes,
    pageArea,
  )
  return {
    chars: styled,
    warnings,
    consumedStrokes: new Set(consumed.map((i) => shapes.strokes[i]!)),
  }
}
export function detectFootnotes(
  chars: readonly PdfChar[],
  shapes: PageShapes,
  pageIndex: number,
  widthPt: number,
  heightPt: number,
): DetectedFootnotes {
  const [bodyChars, footnotes, separator] = analyze<[PdfChar[], FootnoteIR[], number | null]>(
    'footnotes',
    chars,
    shapes,
    pageIndex,
    widthPt,
    heightPt,
  )
  if (separator !== null) shapes.strokes.splice(separator, 1)
  for (const note of footnotes) textBlocks(note.blocks)
  return { bodyChars, footnotes }
}
export function extractEmptyFrames(
  strokes: Stroke[],
  chars: ReadonlyArray<{ box: Rect; code: number }>,
  gridBoxes: readonly Rect[],
): EmptyFrame[] {
  const [frames, consumed] = analyze<[EmptyFrame[], number[]]>(
    'emptyFrames',
    strokes,
    chars,
    gridBoxes,
  )
  for (const i of consumed.sort((a, b) => b - a)) strokes.splice(i, 1)
  return frames
}
export function applySpacingChain(sections: readonly PageSection[]): string[] {
  const [warnings, gaps] = analyze<[string[], (number | null)[]]>('spacing', sections)
  let index = 0
  for (const s of sections)
    for (const c of s.columns)
      for (const b of c.blocks) {
        const gap = gaps[index++]!
        if (gap !== null) b.spacingBeforePt = gap
      }
  return warnings
}

export function applyDecorBorders(
  sections: PageSection[],
  strokes: readonly Stroke[],
  excludeBoxes: readonly Rect[],
  consumedStrokes: ReadonlySet<Stroke>,
): DecorResult {
  const consumed = strokes.flatMap((s, i) => (consumedStrokes.has(s) ? [i] : []))
  const [updated, inserted, ignoredVertical, droppedBars] = analyze<
    [PageSection[], [number, number, number][], number, number]
  >('decor', sections, strokes, excludeBoxes, consumed)
  // Undo insertions in reverse so a later bar cannot mask an earlier
  // one at the same index. The remaining blocks match the host by position.
  const bars = inserted.reverse().map(([si, ci, at]) => {
    const [bar] = updated[si]!.columns[ci]!.blocks.splice(at, 1)
    return { column: sections[si]!.columns[ci]!, at, bar: bar! }
  })
  updated.forEach((s, si) => {
    const section = sections[si]!
    section.box = s.box
    s.columns.forEach((c, ci) => {
      const column = section.columns[ci]!
      column.box = c.box
      c.blocks.forEach((b, i) => {
        const original = column.blocks[i]!
        if (b.kind === 'text' && original.kind === 'text' && b.border) original.border = b.border
      })
    })
  })
  for (const { column, at, bar } of bars.reverse()) column.blocks.splice(at, 0, bar)
  return { ignoredVertical, droppedBars }
}
