import { invokePdf } from '../convert'
import type { ExtractedPage } from '../extract'
import { encodeRgbaPng } from '../extract/png'
import type { ImageBlock, IrPage, PdfChar, TextBlock, PageShapes, TableBlock, RawPath } from '../ir'
import type { LineUnit, ListSeq } from './passes'

// Serde also accepts a struct as a sequence in declaration order. Avoid
// repeating every PdfChar and Rect field name on dense drawing pages.
function glyphTuple(c: PdfChar): unknown[] {
  const tight = c.box
  const loose = c.looseBox
  const glyph = [
    c.code,
    c.text,
    [tight.x0, tight.y0, tight.x1, tight.y1],
    [loose.x0, loose.y0, loose.x1, loose.y1],
    c.originX,
    c.originY,
    c.angle,
    c.fontSize,
    c.fontWeight,
    c.fontFamily,
    c.italic,
    c.color,
    Number.isFinite(c.hscale) ? c.hscale : null,
    c.invisible ?? false,
    c.isGenerated,
    c.pdfCharIndex,
    c.textObjId,
    c.isHyphen,
    c.script,
  ]
  if (
    c.highlight !== undefined ||
    c.underline ||
    c.strike ||
    c.noteRef !== undefined ||
    c.href !== undefined
  )
    glyph.push(c.highlight, c.underline ?? false, c.strike ?? false, c.noteRef, c.href)
  return glyph
}

// The loader sends long strings as text blobs. Keep the extracted
// bitmaps on this side and carry non-finite PDF coordinates explicitly.
function wire(key: string, value: unknown): unknown {
  if (key === 'data') return undefined
  if (value && typeof value === 'object' && 'looseBox' in value) return glyphTuple(value as PdfChar)
  if (typeof value === 'number' && !Number.isFinite(value)) {
    // A glyph scale is optional. Only coordinates accept special strings.
    return key === 'hscale' ? undefined : String(value)
  }
  return value
}

export function analyze<T>(name: string, ...args: unknown[]): T {
  const reply = invokePdf(
    'pdfAnalyze.' + name,
    args.map((arg) => JSON.stringify(arg, wire)),
  )
  // Large line arrays travel as UTF-8 so the loader need not recursively
  // revive hundreds of thousands of objects without media references.
  return (ArrayBuffer.isView(reply) ? JSON.parse(new TextDecoder().decode(reply)) : reply) as T
}

export function pathsOf(paths: readonly RawPath[]) {
  return paths.map((path) => ({
    ...path,
    subpaths: path.subpaths.map((sub) => ({
      ...sub,
      points: sub.points.map(({ x, y }) => [x, y]),
    })),
  }))
}

export interface AnalyzeOptions {
  fidelity?: { fallback?: string | null }
  absoluteLayout?: boolean
  listSeq?: ListSeq
}

type GlyphUpdate = [
  source: number,
  code: number,
  text: string,
  fontSize: number,
  fontFamily: string,
]

// Each retained glyph moves at most to the left, so the array can be
// compacted in place while preserving the extractor's object identities.
export function applyGlyphUpdates(chars: PdfChar[], updates: GlyphUpdate[]): void {
  let i = 0
  for (const [source, code, text, fontSize, fontFamily] of updates) {
    const glyph = chars[source]!
    Object.assign(glyph, { code, text, fontSize, fontFamily })
    chars[i++] = glyph
  }
  chars.length = i
}

interface Reply {
  fallback: string | null
  page: IrPage
  chars: GlyphUpdate[]
  pixels: Uint8Array[]
  counts: number[]
  seq: ListSeq
}

// Restore the discriminants on concrete blocks nested outside the PageBlock union.
function textKind(block: TextBlock): void {
  block.kind = 'text'
}

export function analyzePage(raw: ExtractedPage, opts: AnalyzeOptions = {}): IrPage {
  const images = [...raw.images, ...(raw.decorImages ?? [])]
  const { page, chars, pixels, counts, seq, fallback } = analyze<Reply>(
    'page',
    {
      ...raw,
      paths: pathsOf(raw.paths),
      images: raw.images.map((image, source) => ({ ...image, source })),
      decorImages: raw.decorImages?.map((image, i) => ({
        ...image,
        source: raw.images.length + i,
      })),
    },
    opts.listSeq ?? { next: 0 },
    opts.absoluteLayout === true,
  )
  if (opts.fidelity) opts.fidelity.fallback = fallback
  page.rotation = raw.rotation
  page.hasStructTree = raw.hasStructTree
  page.render = raw.render
  page.degradedReason = raw.degradedReason
  if (page.scanned || page.degraded) {
    delete page.sections
    return page
  }
  applyGlyphUpdates(raw.chars, chars)
  if (opts.listSeq) {
    opts.listSeq.next = seq.next
    opts.listSeq.lastOrdered = seq.lastOrdered
  }
  if (raw.bgRender) page.bgRender = raw.bgRender
  function restore(image: ImageBlock & { source?: number }): void {
    image.kind = 'image'
    image.data = images[image.source!]!.data
    delete image.source
  }
  page.decorImages?.forEach(restore)
  page.bgPanels?.forEach((image, i) => {
    image.kind = 'image'
    image.data = encodeRgbaPng(pixels[i]!, image.pixelWidth, image.pixelHeight)
  })
  for (const note of page.footnotes ?? []) note.blocks.forEach(textKind)
  for (const block of page.blocks) {
    if (block.kind === 'image') restore(block)
    if (block.kind === 'table')
      for (const row of block.rows) for (const cell of row) cell.blocks.forEach(textKind)
  }
  // Reuse the flat blocks so later edits are visible in both views.
  let index = 0,
    offset = 0
  for (const section of page.sections ?? [])
    for (const column of section.columns) {
      const end = offset + counts[index++]!
      column.blocks = page.blocks.slice(offset, end)
      offset = end
    }
  return page
}

export function tableKinds(tables: TableBlock[]): TableBlock[] {
  for (const table of tables) {
    table.kind = 'table'
    for (const row of table.rows) for (const cell of row) cell.blocks.forEach(textKind)
  }
  return tables
}

export const unitRef = (unit: LineUnit, id: number) => ({ ...unit, id })

export function tablePass(
  name: string,
  units: readonly LineUnit[],
  shapes: PageShapes,
  ...args: unknown[]
) {
  const { tables, remaining, consumed } = analyze<{
    tables: TableBlock[]
    remaining: number[]
    consumed: number[]
  }>(name, units.map(unitRef), shapes, ...args)
  return {
    tables: tableKinds(tables),
    remainingUnits: remaining.map((id) => units[id]!),
    consumedStrokes: new Set(consumed.map((i) => shapes.strokes[i]!)),
  }
}
