/**
 * Figure regions (decision 0057): drawings made of vector shapes, which the
 * IR has no block for. A chart or a diagram otherwise reaches the tree as
 * loose paragraphs (its labels, flowed as prose) or as an empty table (its
 * grid lines).
 *
 * Read-only: the page's objects are read through PDFium, never changed.
 * A region is a cluster of nearby shapes with curves, diagonals or filled
 * bars in it. Bare rules (tables, underlines), page backgrounds and boxes
 * holding prose are left out, and a cluster with prose inside is not a
 * figure.
 */
import { encodeRgbaPng } from '../../../pdf2docx/src/extract/png'
import type { PdfiumModule } from '../../../pdf2docx/src/extract/pdfium'
import type { IrPage, Line, PageBlock } from '../../../pdf2docx/src/ir'
import { scriptOf, type UnicodeScript } from '../../../pdf2docx/src/script'
import { objectBounds, PageFrame, renderPageBitmap } from '../writeback/pdfium'
import { structure } from '../structure'
import type { Rect } from './types'

const MAX_VISITS = 2_000_000
const MAX_CHARS = 300_000

const FPDF_PAGEOBJ_TEXT = 1
const FPDF_PAGEOBJ_PATH = 2
const FPDF_PAGEOBJ_IMAGE = 3
const FPDF_PAGEOBJ_SHADING = 4
const FPDF_PAGEOBJ_FORM = 5
const FPDF_SEGMENT_LINETO = 0
const FPDF_SEGMENT_BEZIERTO = 1

/** a shape covering this share of the page is a background */
const BACKGROUND_SHARE = 0.5
/** a form covering this share of the page wraps the page content: look inside it */
const WRAPPER_SHARE = 0.8
/** a stroke thinner than this (points) is a rule, not a bar */
const THIN = 2
type ShapeKind = 'curve' | 'rule' | 'bar' | 'image' | 'form'

interface Shape {
  box: Rect
  kind: ShapeKind
}

/** affine [a b c d e f], PDF order */
type Matrix = readonly [number, number, number, number, number, number]

const compose = (outer: Matrix, inner: Matrix): Matrix => [
  inner[0] * outer[0] + inner[1] * outer[2],
  inner[0] * outer[1] + inner[1] * outer[3],
  inner[2] * outer[0] + inner[3] * outer[2],
  inner[2] * outer[1] + inner[3] * outer[3],
  inner[4] * outer[0] + inner[5] * outer[2] + outer[4],
  inner[4] * outer[1] + inner[5] * outer[3] + outer[5],
]

function transformRect(m: Matrix, r: Rect): Rect {
  const pts = [
    [r.x0, r.y0],
    [r.x1, r.y0],
    [r.x0, r.y1],
    [r.x1, r.y1],
  ].map(([x, y]) => [m[0] * x! + m[2] * y! + m[4], m[1] * x! + m[3] * y! + m[5]] as const)
  return {
    x0: Math.min(...pts.map((p) => p[0])),
    y0: Math.min(...pts.map((p) => p[1])),
    x1: Math.max(...pts.map((p) => p[0])),
    y1: Math.max(...pts.map((p) => p[1])),
  }
}

const area = (r: Rect): number => Math.max(0, r.x1 - r.x0) * Math.max(0, r.y1 - r.y0)

/** curve: any Bézier segment or a line neither horizontal nor vertical */
function pathKind(m: PdfiumModule, path: number, box: Rect, visit: (n: number) => void): ShapeKind {
  const n = m._FPDFPath_CountSegments(path)
  visit(n)
  let prev: [number, number] | null = null
  const p = m._malloc(8)
  try {
    if (!p) throw new RangeError('PDFium allocation failed')
    for (let i = 0; i < n; i++) {
      const seg = m._FPDFPath_GetPathSegment(path, i)
      if (!seg) continue
      const type = m._FPDFPathSegment_GetType(seg)
      if (type === FPDF_SEGMENT_BEZIERTO) return 'curve'
      if (!m._FPDFPathSegment_GetPoint(seg, p, p + 4)) continue
      const pt: [number, number] = [m.HEAPF32[p >> 2]!, m.HEAPF32[(p >> 2) + 1]!]
      if (type === FPDF_SEGMENT_LINETO && prev) {
        if (Math.abs(pt[0] - prev[0]) > 0.5 && Math.abs(pt[1] - prev[1]) > 0.5) return 'curve'
      }
      prev = pt
    }
  } finally {
    m._free(p)
  }
  return Math.min(box.x1 - box.x0, box.y1 - box.y0) < THIN ? 'rule' : 'bar'
}

const IDENTITY: Matrix = [1, 0, 0, 1, 0, 0]

function formMatrix(m: PdfiumModule, form: number): Matrix {
  const p = m._malloc(24)
  try {
    if (!p) throw new RangeError('PDFium allocation failed')
    if (!m._FPDFPageObj_GetMatrix(form, p)) return IDENTITY
    const f = m.HEAPF32
    const b = p >> 2
    return [f[b]!, f[b + 1]!, f[b + 2]!, f[b + 3]!, f[b + 4]!, f[b + 5]!]
  } finally {
    m._free(p)
  }
}

/** paths and images inside a form (an embedded graphic has several; a text box has none) */
function formGraphics(
  m: PdfiumModule,
  form: number,
  visit: (n: number) => void,
  depth = 0,
): number {
  let count = 0
  const n = m._FPDFFormObj_CountObjects?.(form) ?? 0
  visit(n)
  for (let i = 0; i < n; i++) {
    const child = m._FPDFFormObj_GetObject?.(form, i)
    if (!child) continue
    const type = m._FPDFPageObj_GetType(child)
    if (type === FPDF_PAGEOBJ_PATH || type === FPDF_PAGEOBJ_IMAGE) count++
    else if (type === FPDF_PAGEOBJ_FORM && depth < 4)
      count += formGraphics(m, child, visit, depth + 1)
  }
  return count
}

/** an embedded graphic holds at least this many paths or images */
const MIN_FORM_GRAPHICS = 3

/** the page's shapes in display space (backgrounds left out) */
function readShapes(m: PdfiumModule, page: number, frame: PageFrame): Shape[] {
  const pageArea = frame.widthPt * frame.heightPt
  const out: Shape[] = []
  let remaining = MAX_VISITS
  const charge = (n: number) => {
    remaining -= Math.max(0, n)
    if (remaining < 0) throw new RangeError('PDF drawing object limit')
  }
  const visit = (obj: number, toPage: Matrix | null, depth: number) => {
    const type = m._FPDFPageObj_GetType(obj)
    if (type === FPDF_PAGEOBJ_TEXT) return
    const raw = objectBounds(m, obj)
    if (!raw) return
    const box = frame.rectToDisplay(toPage ? transformRect(toPage, raw) : raw)
    if (type === FPDF_PAGEOBJ_FORM) {
      if (area(box) > WRAPPER_SHARE * pageArea && depth < 4) {
        const inner = compose(toPage ?? IDENTITY, formMatrix(m, obj))
        const n = m._FPDFFormObj_CountObjects?.(obj) ?? 0
        charge(n)
        for (let i = 0; i < n; i++) {
          const child = m._FPDFFormObj_GetObject?.(obj, i)
          if (child) visit(child, inner, depth + 1)
        }
        return
      }
      if (
        area(box) <= BACKGROUND_SHARE * pageArea &&
        formGraphics(m, obj, charge) >= MIN_FORM_GRAPHICS
      ) {
        out.push({ box, kind: 'form' })
      }
      return
    }
    if (area(box) > BACKGROUND_SHARE * pageArea) return
    if (type === FPDF_PAGEOBJ_IMAGE) out.push({ box, kind: 'image' })
    else if (type === FPDF_PAGEOBJ_SHADING) out.push({ box, kind: 'bar' })
    else if (type === FPDF_PAGEOBJ_PATH) out.push({ box, kind: pathKind(m, obj, raw, charge) })
  }
  const count = m._FPDFPage_CountObjects(page)
  charge(count)
  for (let i = 0; i < count; i++) {
    const obj = m._FPDFPage_GetObject(page, i)
    if (obj) visit(obj, null, 0)
  }
  return out
}

/** PDFium's code for a line-end hyphen it recognized (pdf2docx lines.ts) */
const HYPHEN_MARKER = 0x02
/** tolerated turn of an upright char, radians */
const MAX_UPRIGHT_ANGLE = 0.15
const BOLD_WEIGHT = 600

export interface FigurePlan {
  /** the drawing with its labels, display space */
  box: Rect
  /** IR blocks it takes in (labels, a grid table read off its gridlines, pictures inside) */
  blocks: Set<PageBlock>
  /**
   * its labels, one IR-shaped line per label line, read from the page's own
   * chars (the analysis drops the text of drawings it renders as pictures);
   * only upright labels with letters (tick numbers stay as drawn)
   */
  labels: Line[][]
  /** the picture of `box` */
  png: Uint8Array
  pixelWidth: number
  pixelHeight: number
}

interface PageChar {
  text: string
  box: Rect
  baseline: number
  size: number
  bold: boolean
  upright: boolean
  script: UnicodeScript
}

const SPACE: PageChar = {
  text: ' ',
  box: { x0: 0, y0: 0, x1: 0, y1: 0 },
  baseline: 0,
  size: 0,
  bold: false,
  upright: true,
  script: scriptOf(0x20),
}

const normalizeAngle = (a: number): number => a - 2 * Math.PI * Math.round(a / (2 * Math.PI))

/** the page's chars in content order, display space; spaces carry no box */
function readChars(m: PdfiumModule, page: number, frame: PageFrame): PageChar[] {
  const tp = m._FPDFText_LoadPage(page)
  if (!tp) return []
  const out: PageChar[] = []
  // four doubles (char box), two doubles (origin), six floats (char matrix)
  const p = m._malloc(72)
  try {
    if (!p) throw new RangeError('PDFium allocation failed')
    const n = m._FPDFText_CountChars(tp)
    if (n > MAX_CHARS) throw new RangeError('PDF drawing label limit')
    for (let i = 0; i < n; i++) {
      const cp = m._FPDFText_GetUnicode(tp, i)
      if (cp === 0x20 || cp === 0xa0) {
        out.push(SPACE)
        continue
      }
      if (cp < 0x20 && cp !== HYPHEN_MARKER) continue
      if (!m._FPDFText_GetCharBox(tp, i, p, p + 8, p + 16, p + 24)) continue
      const d = m.HEAPF64
      const b = p >> 3
      const box = frame.rectToDisplay({ x0: d[b]!, x1: d[b + 1]!, y0: d[b + 2]!, y1: d[b + 3]! })
      m._FPDFText_GetCharOrigin(tp, i, p + 32, p + 40)
      const [, baseline] = frame.toDisplay(d[b + 4]!, d[b + 5]!)
      let scale = 1
      if (m._FPDFText_GetMatrix(tp, i, p + 48)) {
        const f = (p + 48) >> 2
        scale = Math.hypot(m.HEAPF32[f + 2]!, m.HEAPF32[f + 3]!) || 1
      }
      const angle = normalizeAngle(m._FPDFText_GetCharAngle(tp, i) + frame.angleDelta)
      out.push({
        text: cp === HYPHEN_MARKER ? '-' : String.fromCodePoint(cp),
        box,
        baseline,
        size: m._FPDFText_GetFontSize(tp, i) * scale,
        bold: m._FPDFText_GetFontWeight(tp, i) >= BOLD_WEIGHT,
        upright: Math.abs(angle) <= MAX_UPRIGHT_ANGLE,
        script: scriptOf(cp),
      })
    }
  } finally {
    m._free(p)
    m._FPDFText_ClosePage(tp)
  }
  return out
}

interface Plan {
  box: Rect
  blocks: number[]
}

export function planFigures(
  m: PdfiumModule,
  page: number,
  ir: IrPage,
  renderScale: number,
): FigurePlan[] {
  if (ir.scanned || ir.degraded || ir.ocrRecovered) return []
  const frame = new PageFrame(m, page)
  const shapes = readShapes(m, page, frame)
  if (shapes.length === 0) return []
  const plans = structure<Plan[]>('tree.drawings', {
    shapes,
    pageArea: frame.widthPt * frame.heightPt,
    widthPt: ir.widthPt,
    heightPt: ir.heightPt,
    blocks: ir.blocks.map((b) => (b.kind === 'image' ? { kind: b.kind, box: b.box } : b)),
  })
  if (plans.length === 0) return []
  const figures = structure<(Plan & { labels: Line[][] })[]>('tree.labels', {
    plans,
    chars: readChars(m, page, frame),
  })
  const bitmap = renderPageBitmap(m, page, frame, renderScale)
  if (!bitmap) return []
  return figures.map(({ box, labels, blocks }) => ({
    box,
    labels,
    blocks: new Set(blocks.map((i) => ir.blocks[i]!)),
    ...crop(bitmap, box),
  }))
}

function crop(
  b: { rgba: Uint8Array; width: number; height: number; scale: number; heightPt: number },
  r: Rect,
): { png: Uint8Array; pixelWidth: number; pixelHeight: number } {
  const x0 = Math.max(0, Math.floor(r.x0 * b.scale))
  const y0 = Math.max(0, Math.floor((b.heightPt - r.y1) * b.scale))
  const x1 = Math.min(b.width, Math.ceil(r.x1 * b.scale))
  const y1 = Math.min(b.height, Math.ceil((b.heightPt - r.y0) * b.scale))
  const w = Math.max(1, x1 - x0)
  const h = Math.max(1, y1 - y0)
  const out = new Uint8Array(w * h * 4)
  for (let y = 0; y < h; y++) {
    const from = ((y0 + y) * b.width + x0) * 4
    out.set(b.rgba.subarray(from, from + w * 4), y * w * 4)
  }
  return { png: encodeRgbaPng(out, w, h), pixelWidth: w, pixelHeight: h }
}
