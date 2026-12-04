import type { PDFDocumentProxy, PDFPageProxy } from 'pdfjs-dist'
import { AnnotationMode, OPS } from 'pdfjs-dist/legacy/build/pdf.mjs'
import { foldCase, isWordChar } from '@seuoffice/ui'

/** One hit: original page + PDF user-space rects (multiple when spanning several text items) */
export interface SearchMatch {
  pageIndex: number
  rects: [number, number, number, number][]
}

interface IndexedItem {
  start: number
  end: number
  x: number
  y: number
  w: number
  h: number
  /** Rotated run (tilted baseline) — excluded from block grouping */
  rot?: boolean
  /** pdf.js font id (e.g. 'g_d0_f7'); resolves to the run's font for edit previews */
  font?: string
  /** Set in a fixed-pitch font (pdf.js gives its style the 'monospace' family, from the
      font's FixedPitch flag or equal widths): every glyph has the same advance */
  mono?: boolean
  /** The advance of each UTF-16 unit of the run in PDF units, read off the glyphs the
      page draws (`pageGlyphAdvances`); absent when they could not be matched to the text */
  adv?: Float64Array
}

export interface PageEntry {
  /** Original text (same length as lower; used for context excerpts) */
  text: string
  lower: string
  items: IndexedItem[]
}

export type SearchIndex = PageEntry[]

const MAX_MATCHES = 1000

/** Match modifiers for `searchInIndex`; both default off (plain case-insensitive scan) */
export interface SearchOptions {
  /** Case-sensitive matching — compare characters without folding case */
  matchCase?: boolean
  /** Whole-word matching — the hit must not continue a longer word on either side */
  wholeWord?: boolean
}

/** CJK scripts (kana, hangul, ideographs, and the punctuation/fullwidth blocks
    that travel with them): text written with these has no inter-word spaces */
const CJK_RE =
  /[\u1100-\u11FF\u2E80-\u318F\u31A0-\u31BF\u3400-\u4DBF\u4E00-\u9FFF\uA960-\uA97F\uAC00-\uD7AF\uF900-\uFAFF\uFE30-\uFE4F\uFF00-\uFFEF\u{20000}-\u{2FA1F}]/u

/** Whole-word boundary check for the hit at [start, start + len) of `text`.
    CJK characters never count as word characters here: CJK scripts do not
    separate words with spaces, so there is no word boundary to assert inside
    CJK runs — a CJK neighbour acts like a delimiter and a CJK match edge
    imposes no boundary at all. That degrades whole-word matching to a plain
    search for CJK sequences (and for the CJK side of mixed text) while Latin
    runs glued into a longer word are still rejected. */
function wordBoundaryOk(text: string, start: number, len: number): boolean {
  const wordChar = (ch: string | undefined): boolean => !!ch && !CJK_RE.test(ch) && isWordChar(ch)
  const left = !wordChar(text[start - 1]) || !wordChar(text[start])
  const right = !wordChar(text[start + len]) || !wordChar(text[start + len - 1])
  return left && right
}

interface RawTextItem {
  str?: string
  transform?: number[]
  width?: number
  height?: number
  hasEOL?: boolean
  fontName?: string
}

/** Concatenate text per page + record each item's char range and PDF-space box (built once, cached per doc by caller) */
export async function buildSearchIndex(doc: PDFDocumentProxy): Promise<SearchIndex> {
  const entries: PageEntry[] = []
  for (let n = 1; n <= doc.numPages; n++) {
    const page = await doc.getPage(n)
    const content = await page.getTextContent()
    const styles = (content as { styles?: Record<string, { fontFamily?: string }> }).styles ?? {}
    let text = ''
    const items: IndexedItem[] = []
    const runs: TextRun[] = []
    for (const it of content.items as RawTextItem[]) {
      if (typeof it.str !== 'string') continue
      if (it.str.length > 0) {
        // Geometry is optional; without a transform the item still contributes its
        // characters, or it is unfindable while its hasEOL newline still lands.
        if (it.transform) {
          const h = it.height || Math.hypot(it.transform[2] ?? 0, it.transform[3] ?? 0)
          // Rotation tilts the baseline (b ≠ 0). A non-zero c alone is horizontal
          // shear — synthetic italics — which stays horizontally set and must keep
          // participating in block grouping.
          const rot = Math.abs(it.transform[1] ?? 0) > h * 1e-3
          const item: IndexedItem = {
            start: text.length,
            end: text.length + it.str.length,
            x: it.transform[4] ?? 0,
            y: it.transform[5] ?? 0,
            // a width pdf.js could not compute (NaN) places nothing in the run
            w: Number.isFinite(it.width) ? it.width! : 0,
            h,
            ...(rot ? { rot: true } : {}),
            ...(typeof it.fontName === 'string' ? { font: it.fontName } : {}),
            ...(typeof it.fontName === 'string' && styles[it.fontName]?.fontFamily === 'monospace'
              ? { mono: true }
              : {}),
          }
          items.push(item)
          // every run, rotated ones too: matching them to the glyphs drawn takes their
          // glyphs out of the stream, so a later run cannot take them for its own
          runs.push({ item, str: it.str, transform: it.transform })
        }
        text += it.str
      }
      if (it.hasEOL) text += '\n'
    }
    if (runs.length > 0) await attachGlyphAdvances(page, runs)
    entries.push({ text, lower: foldCase(text), items })
  }
  return entries
}

/** A text content run of the page, with the transform pdf.js placed it by */
interface TextRun {
  item: IndexedItem
  str: string
  transform: number[]
}

/** A glyph the page draws, in PDF units of the page */
interface GlyphStep {
  unicode: string
  /** Advance along the baseline, character and word spacing included */
  adv: number
  /** The part of `adv` that is character and word spacing */
  spacing: number
  /** pdf.js font id, the same id a text content item names */
  font: string
  /** Origin of the glyph */
  x: number
  y: number
  /** Baseline direction (unit vector) and the length of one em of the font size along it */
  dx: number
  dy: number
  em: number
  /** Horizontal writing with a resolved font and finite widths */
  usable: boolean
}

/** A move between glyphs inside a text array (kerning, or the gap the text content makes a space of) */
interface GapStep {
  gap: number
}

type Step = GlyphStep | GapStep

interface DrawnGlyph {
  unicode?: string
  width?: number
  isSpace?: boolean
}

type Matrix = [number, number, number, number, number, number]
const IDENTITY: Matrix = [1, 0, 0, 1, 0, 0]

/** The matrix that applies `inner` and then `outer` */
function compose(outer: Matrix, inner: Matrix): Matrix {
  return [
    outer[0] * inner[0] + outer[2] * inner[1],
    outer[1] * inner[0] + outer[3] * inner[1],
    outer[0] * inner[2] + outer[2] * inner[3],
    outer[1] * inner[2] + outer[3] * inner[3],
    outer[0] * inner[4] + outer[2] * inner[5] + outer[4],
    outer[1] * inner[4] + outer[3] * inner[5] + outer[5],
  ]
}

/** A matrix operand: pdf.js hands text and form matrices over as typed arrays */
const asMatrix = (m: unknown): Matrix | null => {
  if (!Array.isArray(m) && !ArrayBuffer.isView(m)) return null
  const values = Array.from(m as ArrayLike<number>).slice(0, 6)
  return values.length === 6 && values.every((v) => Number.isFinite(v)) ? (values as Matrix) : null
}

/** The text and graphics state pdf.js's canvas draws a glyph with; `save` copies all of it */
interface DrawState {
  ctm: Matrix
  tm: Matrix
  x: number
  y: number
  lineX: number
  lineY: number
  leading: number
  charSpacing: number
  wordSpacing: number
  hScale: number
  rise: number
  font: string
  size: number
  fontMatrix0: number
  usable: boolean
}

/**
 * The glyphs the page draws, in drawing order, placed the way pdf.js's canvas
 * places them: each glyph's width from the font (the PDF's /Widths or /W, which
 * pdf.js reads) plus the character and word spacing, at the origin the text and
 * current transformation matrices give it. A form XObject saves and restores
 * the state around its content, as `q` and `Q` do. Null when the page offers no
 * operator list.
 */
async function pageGlyphSteps(page: PDFPageProxy): Promise<Step[] | null> {
  if (typeof page.getOperatorList !== 'function') return null
  const ops = await page.getOperatorList({ annotationMode: AnnotationMode.DISABLE })
  // the font objects (for fontMatrix and writing mode) of every font the page sets
  const fontIds = new Set<string>()
  for (let i = 0; i < ops.fnArray.length; i++) {
    if (ops.fnArray[i] === OPS.setFont) fontIds.add(String((ops.argsArray[i] as unknown[])[0]))
  }
  const fonts = new Map<string, { fontMatrix?: number[]; vertical?: boolean } | null>()
  await Promise.all(
    [...fontIds].map(
      (id) =>
        new Promise<void>((resolve) => {
          // a font pdf.js never resolves leaves its runs on the estimate
          const timer = setTimeout(resolve, 5000)
          page.commonObjs.get(id, (font: unknown) => {
            clearTimeout(timer)
            fonts.set(id, (font as { fontMatrix?: number[]; vertical?: boolean } | null) ?? null)
            resolve()
          })
        }),
    ),
  )
  let s: DrawState = {
    ctm: IDENTITY,
    tm: IDENTITY,
    x: 0,
    y: 0,
    lineX: 0,
    lineY: 0,
    leading: 0,
    charSpacing: 0,
    wordSpacing: 0,
    hScale: 1,
    rise: 0,
    font: '',
    size: 1,
    fontMatrix0: 0.001,
    usable: false,
  }
  const saved: DrawState[] = []
  const num = (v: unknown): number => (Number.isFinite(v) ? (v as number) : 0)
  const moveText = (x: number, y: number): void => {
    s.x = s.lineX += x
    s.y = s.lineY += y
  }
  const steps: Step[] = []
  for (let i = 0; i < ops.fnArray.length; i++) {
    const fn = ops.fnArray[i]
    const args = ops.argsArray[i] as unknown[]
    switch (fn) {
      case OPS.save:
        saved.push({ ...s })
        break
      case OPS.restore:
        s = saved.pop() ?? s
        break
      case OPS.paintFormXObjectBegin: {
        // a form's content runs inside an implicit q ... Q
        saved.push({ ...s })
        const m = asMatrix(args[0])
        if (m) s.ctm = compose(s.ctm, m)
        break
      }
      case OPS.paintFormXObjectEnd:
        s = saved.pop() ?? s
        break
      case OPS.transform: {
        const m = asMatrix(args)
        if (m) s.ctm = compose(s.ctm, m)
        break
      }
      case OPS.beginText:
        s.tm = IDENTITY
        s.x = s.lineX = s.y = s.lineY = 0
        break
      case OPS.setTextMatrix:
        s.tm = asMatrix(args[0]) ?? asMatrix(args) ?? s.tm
        s.x = s.lineX = s.y = s.lineY = 0
        break
      case OPS.moveText:
        moveText(num(args[0]), num(args[1]))
        break
      case OPS.setLeading:
        s.leading = -num(args[0])
        break
      case OPS.setLeadingMoveText:
        s.leading = num(args[1])
        moveText(num(args[0]), num(args[1]))
        break
      case OPS.nextLine:
        moveText(0, s.leading)
        break
      case OPS.setCharSpacing:
        s.charSpacing = num(args[0])
        break
      case OPS.setWordSpacing:
        s.wordSpacing = num(args[0])
        break
      case OPS.setHScale:
        s.hScale = num(args[0]) / 100
        break
      case OPS.setTextRise:
        s.rise = num(args[0])
        break
      case OPS.setFont: {
        const font = fonts.get(String(args[0]))
        const size = Number(args[1])
        s.font = String(args[0])
        s.size = size
        s.fontMatrix0 = num(font?.fontMatrix?.[0]) || 0.001
        // a vertical font advances down the page and a negative size draws right
        // to left; their runs keep the estimate
        s.usable = !!font && !font.vertical && size > 0
        break
      }
      case OPS.showText: {
        const full = compose(s.ctm, s.tm)
        // PDF units of the page per unit of text space along the baseline
        const unit = Math.hypot(full[0], full[1])
        const dx = unit > 0 ? full[0] / unit : 1
        const dy = unit > 0 ? full[1] / unit : 0
        const em = s.size * s.hScale * unit
        let x = 0
        for (const glyph of args[0] as (DrawnGlyph | number | null)[]) {
          if (typeof glyph === 'number') {
            const move = (-glyph * s.size) / 1000
            if (Number.isFinite(move)) {
              x += move
              steps.push({ gap: move * s.hScale * unit })
            }
            continue
          }
          if (!glyph) continue
          const width = (glyph.width ?? NaN) * s.size * s.fontMatrix0
          const spacing = s.charSpacing + (glyph.isSpace ? s.wordSpacing : 0)
          const tx = s.x + x * s.hScale
          const ty = s.y + s.rise
          steps.push({
            unicode: glyph.unicode ?? '',
            adv: (width + spacing) * s.hScale * unit,
            spacing: spacing * s.hScale * unit,
            font: s.font,
            x: full[0] * tx + full[2] * ty + full[4],
            y: full[1] * tx + full[3] * ty + full[5],
            dx,
            dy,
            em,
            usable: s.usable && Number.isFinite(width) && Number.isFinite(unit) && em > 0,
          })
          if (Number.isFinite(width)) x += width + spacing
        }
        s.x += x * s.hScale
        break
      }
      default:
        break
    }
  }
  return steps
}

const isBlank = (s: string): boolean => s === '' || /^\s+$/u.test(s)

/** The glyph a run starts with is the one pdf.js started the run's text at: same font,
    same origin, same baseline direction and same size */
function startsRun(step: GlyphStep, run: TextRun): boolean {
  const [a = 0, b = 0, , , e = 0, f = 0] = run.transform
  const size = Math.hypot(a, b)
  if (!(size > 0)) return false
  if (run.item.font !== undefined && step.font !== run.item.font) return false
  if (Math.abs(step.em - size) > size * 0.01) return false
  if ((step.dx * a + step.dy * b) / size < 0.999) return false
  // a run that opens with a space pdf.js put in for a move starts before its first glyph
  if (/^\s/u.test(run.str)) return true
  return Math.hypot(step.x - e, step.y - f) <= size * 0.02 + 0.01
}

/** How far a run's first letters may lie past where the stream stands when its origin cannot place it */
const LOOK_AHEAD = 256

/** A coordinate whose rounding is a safe integer to key a cell by: anything
    larger is no real page, and its runs keep the estimate */
const inCellRange = (v: number): boolean => Number.isFinite(v) && Math.abs(v) <= 1e9

/** Index of the first entry of the ascending `list` that is at least `p` */
function firstAtOrAfter(list: number[], p: number): number {
  let lo = 0
  let hi = list.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (list[mid]! < p) lo = mid + 1
    else hi = mid
  }
  return lo
}

/**
 * Give each run the advances of the glyphs that drew it (`IndexedItem.adv`).
 * pdf.js builds the text content from the same glyphs in the same order, so
 * the runs are matched to the glyph stream in turn. A run must start at a
 * glyph in its own font, origin, direction and size, and every glyph of it
 * must be in its font and draw its characters: each glyph's advance goes to
 * its first code point (split over the letters of a ligature), a move or a
 * space glyph widens the character before it, and a space pdf.js put in for a
 * gap gets that gap. The spacing after the run's last glyph is not part of the
 * run's width, as pdf.js leaves it out. Rotated runs are matched too, so their
 * glyphs leave the stream, but keep the estimate. A run that does not match
 * (reordered right-to-left text, a glyph mapped to other characters) keeps the
 * estimate, and the next run picks the stream up where its own text starts.
 * That start is looked up by font, origin and first letter rather than scanned for, so runs
 * that never match cost each other nothing and a page takes time linear in
 * its glyphs and runs; a run whose origin says nothing (it opens with a space,
 * or names no font) looks a fixed number of glyphs ahead.
 */
async function attachGlyphAdvances(page: PDFPageProxy, runs: TextRun[]): Promise<void> {
  let steps: Step[] | null = null
  try {
    steps = await pageGlyphSteps(page)
  } catch {
    // an unreadable page keeps the estimates
  } finally {
    if (typeof page.cleanup === 'function') page.cleanup()
  }
  if (!steps) return
  const glyphAt = (q: number): GlyphStep | null => {
    const step = steps[q]
    return step && 'unicode' in step && !isBlank(step.unicode) ? step : null
  }
  // every glyph by font, origin (rounded to whole PDF units) and first letter, in
  // stream order: glyphs of other letters drawn at the same spot, such as
  // overlapping lines that never match, stay out of a run's way
  const byOrigin = new Map<string, number[]>()
  const cell = (font: string, x: number, y: number, letter: string): string =>
    `${font}|${x}|${y}|${letter}`
  const firstLetter = (u: string): string => {
    const code = u.normalize('NFKC').codePointAt(0)
    return code === undefined ? '' : String.fromCodePoint(code)
  }
  for (let q = 0; q < steps.length; q++) {
    const glyph = glyphAt(q)
    if (!glyph || !inCellRange(glyph.x) || !inCellRange(glyph.y)) continue
    const key = cell(
      glyph.font,
      Math.round(glyph.x),
      Math.round(glyph.y),
      firstLetter(glyph.unicode),
    )
    const list = byOrigin.get(key)
    if (list) list.push(q)
    else byOrigin.set(key, [q])
  }
  let p = 0
  for (const run of runs) {
    const { item, str } = run
    // pick the stream up where the run's first letters are drawn: right here
    // unless a run before did not match
    const head = str.replace(/\s+/gu, '').slice(0, 4).normalize('NFKC')
    if (!head) continue
    const drawsHead = (q: number): boolean => {
      let drawn = ''
      for (let r = q; r < steps.length && r < q + LOOK_AHEAD && drawn.length < head.length; r++) {
        drawn += (glyphAt(r)?.unicode ?? '').normalize('NFKC')
      }
      return drawn.startsWith(head)
    }
    const fits = (q: number): boolean => {
      const glyph = glyphAt(q)
      return !!glyph && startsRun(glyph, run) && drawsHead(q)
    }
    let start = -1
    const [a = 0, b = 0, , , e = 0, f = 0] = run.transform
    // a run placed or sized beyond any real page keeps the estimate
    if (!inCellRange(e) || !inCellRange(f) || !inCellRange(Math.hypot(a, b))) continue
    if (item.font !== undefined && !/^\s/u.test(str)) {
      // the glyphs of the run's first letter drawn at its origin and the eight
      // cells around it (pdf.js places both from the same numbers), not yet taken
      const letter = firstLetter(head)
      const ex = Math.round(e)
      const fy = Math.round(f)
      for (let dx = -1; dx <= 1; dx++) {
        for (let dy = -1; dy <= 1; dy++) {
          const list = byOrigin.get(cell(item.font, ex + dx, fy + dy, letter))
          if (!list) continue
          for (
            let n = firstAtOrAfter(list, p), tries = 0;
            n < list.length && tries < 8;
            n++, tries++
          ) {
            const q = list[n]!
            if (start >= 0 && q >= start) break
            if (fits(q)) start = q
          }
        }
      }
    } else {
      for (let q = p; q < steps.length && q < p + LOOK_AHEAD; q++) {
        if (fits(q)) {
          start = q
          break
        }
      }
    }
    if (start < 0) continue
    // the moves just before the first glyph belong to the run too
    while (start > p && !glyphAt(start - 1)) start--
    let q = start
    const adv = new Float64Array(str.length)
    const gapFed = new Uint8Array(str.length)
    let k = 0
    let ok = true
    let pending = 0
    let last: { at: number; spacing: number } | null = null
    while (k < str.length) {
      // moves and blank glyphs before the next character
      while (q < steps.length && !glyphAt(q)) {
        const step = steps[q]!
        pending += 'gap' in step ? step.gap : step.adv
        q++
      }
      if (/\s/u.test(str[k]!)) {
        if (pending > 0) {
          adv[k] = pending
          gapFed[k] = 1
        }
        pending = 0
        k++
        continue
      }
      if (k > 0) adv[k - 1]! += pending
      pending = 0
      const glyph = glyphAt(q)
      if (!glyph || !glyph.usable || (item.font !== undefined && glyph.font !== item.font)) {
        ok = false
        break
      }
      let u = glyph.unicode
      if (!str.startsWith(u, k)) u = u.normalize('NFKC')
      if (!str.startsWith(u, k)) {
        ok = false
        break
      }
      // the glyph's advance over the letters it stands for; marks and low surrogates add none
      const letters: number[] = []
      for (let j = 0; j < u.length; j++) if (!isClusterTail(str, k + j)) letters.push(k + j)
      for (const j of letters) adv[j] = glyph.adv / letters.length
      if (letters.length > 0) last = { at: letters[letters.length - 1]!, spacing: glyph.spacing }
      k += u.length
      q++
    }
    if (!ok) continue
    // the run's glyphs are taken, whether or not its advances are used
    p = q
    if (item.rot || !(item.w > 0) || !last) continue
    adv[last.at]! -= last.spacing
    // spaces pdf.js put in for a move between text operators share what is left of the run's width
    let known = 0
    const unfed: number[] = []
    for (let j = 0; j < str.length; j++) {
      known += adv[j]!
      if (/\s/u.test(str[j]!) && !gapFed[j]) unfed.push(j)
    }
    const rest = item.w - known
    if (unfed.length > 0 && rest > 0) for (const j of unfed) adv[j] = rest / unfed.length
    if (!(known > 0) || !adv.every((v) => Number.isFinite(v) && v >= 0)) continue
    item.adv = adv
  }
}

/** One text extraction per loaded document, shared by every consumer */
export interface SearchIndexCache {
  /** Base index of `doc`; the same promise for the same document until cleared */
  get(doc: PDFDocumentProxy): Promise<SearchIndex>
  /** Drop the cached extraction (a save-reload replaces the document content) */
  clear(): void
}

/** Building the index walks every page of the document, so it must happen once per
    loaded document: search, paragraph boxes, the AI tools and the auto-OCR pass all
    read this cache instead of extracting the text a second time. */
export function createSearchIndexCache(): SearchIndexCache {
  let entry: { doc: PDFDocumentProxy; promise: Promise<SearchIndex> } | null = null
  return {
    get(doc) {
      if (entry?.doc !== doc) entry = { doc, promise: buildSearchIndex(doc) }
      return entry.promise
    },
    clear() {
      entry = null
    },
  }
}

/** The low half of a surrogate pair: the high half starts the code point */
const isLowSurrogate = (s: string, i: number): boolean => {
  const code = s.charCodeAt(i)
  if (code < 0xdc00 || code > 0xdfff || i === 0) return false
  const prev = s.charCodeAt(i - 1)
  return prev >= 0xd800 && prev <= 0xdbff
}

/** The code point starting at UTF-16 index `i` is a combining mark (variation
    selectors outside the BMP included): it draws on the glyph before it and adds no advance */
const isMark = (s: string, i: number): boolean => {
  const code = s.codePointAt(i)
  return code !== undefined && code >= 0x300 && /\p{M}/u.test(String.fromCodePoint(code))
}

/** UTF-16 unit `i` belongs to the glyph before it: the low half of a surrogate
    pair, or a combining mark (either half of one outside the BMP) */
const isClusterTail = (s: string, i: number): boolean => isLowSurrogate(s, i) || isMark(s, i)

/**
 * Estimated advance of the UTF-16 unit at `i` of `s`, in em: the fallback for a
 * run whose glyphs could not be matched (`attachGlyphAdvances`), since a text
 * item only carries its total width. Counting characters instead put a hit in a run that mixes Hangul or other
 * wide CJK glyphs with Latin, digits and spaces about one glyph to the left,
 * since a wide glyph is about one and a half digits across. The values are the
 * median advances of common Korean text faces (Gothic and Myeongjo): what
 * matters is the ratio between the classes, as the item's real width is shared
 * out in proportion. Faces differ on that ratio, so an edge can still be off
 * by up to about a fifth of an em (more in display faces).
 *
 * In a fixed-pitch run every glyph has the same advance, so the estimate is
 * exact there: one cell, two for a wide CJK glyph (Hangul in D2Coding or a
 * Korean console face takes two Latin cells).
 */
function charAdvance(s: string, i: number, mono: boolean): number {
  if (isClusterTail(s, i)) return 0
  const ch = String.fromCodePoint(s.codePointAt(i) ?? s.charCodeAt(i))
  if (CJK_RE.test(ch)) return mono ? 2 : 0.93
  if (mono) return 1
  if (/\s/u.test(ch)) return 0.28
  if (/[.,:;'`!|iljI]/.test(ch)) return 0.27
  if (/[ftr()[\]{}\-/"]/.test(ch)) return 0.36
  if (/[mwMW]/.test(ch)) return 0.85
  if (/[0-9]/.test(ch)) return 0.59
  if (/\p{Lu}/u.test(ch)) return 0.65
  if (/\p{Ll}/u.test(ch)) return 0.55
  return 0.6
}

/** The part of an index item the placement reads */
export interface RunGeometry {
  start: number
  end: number
  x: number
  w: number
  mono?: boolean
  adv?: Float64Array
}

/**
 * Cumulative advances of a run: entry k is the advance of its first k
 * characters, the last entry the whole run's. Built once per item and page
 * text, so a search with a thousand hits in one long run reads it a thousand
 * times instead of summing the run a thousand times.
 */
const runPrefixes = new WeakMap<RunGeometry, { text: string; prefix: Float64Array }>()

function runPrefix(text: string, it: RunGeometry): Float64Array {
  const cached = runPrefixes.get(it)
  if (cached && cached.text === text) return cached.prefix
  const len = Math.max(0, it.end - it.start)
  const prefix = new Float64Array(len + 1)
  const mono = it.mono === true
  const adv = it.adv?.length === len ? it.adv : null
  for (let k = 0; k < len; k++) {
    prefix[k + 1] = prefix[k]! + (adv ? adv[k]! : charAdvance(text, it.start + k, mono))
  }
  runPrefixes.set(it, { text, prefix })
  return prefix
}

/**
 * PDF-space x range of the text [from, to) within one item, clipped to the
 * item. `text` is the page text the item's start/end index into. The item's
 * width is shared out by its glyph advances (`adv`, else the `charAdvance`
 * estimates). A combining
 * mark belongs to the glyph before it, so an edge never splits that glyph from
 * its marks: a hit on a lone mark covers the glyph it sits on.
 */
export function runSpanX(
  text: string,
  it: RunGeometry,
  from: number,
  to: number,
): [number, number] {
  let lo = Math.max(from, it.start)
  let hi = Math.min(to, it.end)
  // nothing of the range in this item: an empty box, which every caller drops
  if (hi <= lo) return [it.x, it.x]
  // whole glyphs: back to the code point that starts the cluster, on past its marks
  while (lo > it.start && isClusterTail(text, lo)) lo--
  while (hi < it.end && isClusterTail(text, hi)) hi++
  const len = it.end - it.start
  const prefix = runPrefix(text, it)
  const total = prefix[len]!
  if (!(total > 0) || prefix[hi - it.start]! - prefix[lo - it.start]! <= 0) {
    // nothing measurable (only marks): fall back to the character count
    return [it.x + (it.w * (lo - it.start)) / len, it.x + (it.w * (hi - it.start)) / len]
  }
  const x1 = lo <= it.start ? it.x : it.x + (it.w * prefix[lo - it.start]!) / total
  const x2 = hi >= it.end ? it.x + it.w : it.x + (it.w * prefix[hi - it.start]!) / total
  return [x1, x2]
}

/**
 * The page-text range [start, end) of one item under the PDF x range [x1, x2],
 * the inverse of `runSpanX`: a glyph is in when the middle of its advance
 * is, and its marks and the rest of its code point go with it. Null when no
 * glyph is in.
 */
export function runCharsInX(
  text: string,
  it: RunGeometry,
  x1: number,
  x2: number,
): [number, number] | null {
  const len = it.end - it.start
  if (len <= 0 || !(it.w > 0)) return null
  const prefix = runPrefix(text, it)
  const total = prefix[len]!
  if (!(total > 0)) return null
  // the run's advances in PDF units of x, from the item's left edge
  const at = (k: number): number => (it.w * prefix[k]!) / total
  const mid = (k: number): number => (at(k) + at(k + 1)) / 2
  const left = x1 - it.x
  const right = x2 - it.x
  // first character whose middle is at or right of `left` (binary search: prefix is monotone)
  let a = 0
  let b = len
  while (a < b) {
    const m = (a + b) >> 1
    if (mid(m) < left) a = m + 1
    else b = m
  }
  // first character whose middle is right of `right`
  let c = a
  let d = len
  while (c < d) {
    const m = (c + d) >> 1
    if (mid(m) <= right) c = m + 1
    else d = m
  }
  // a unit with no advance of its own (a mark, a low surrogate) is never picked by
  // its own middle: it goes with the glyph before it, in or out with that glyph
  const attached = (k: number): boolean =>
    isClusterTail(text, it.start + k) || prefix[k + 1] === prefix[k]
  let start = a
  let end = c
  while (start < len && attached(start)) start++
  while (end < len && attached(end)) end++
  if (end <= start) return null
  return [it.start + start, it.start + end]
}

/** Full-text search with optional case/word modifiers; rects placed within items by glyph advances (see `runSpanX`; bounding box for rotated glyphs) */
export function searchInIndex(
  index: SearchIndex,
  query: string,
  opts: SearchOptions = {},
): SearchMatch[] {
  const matchCase = opts.matchCase ?? false
  const wholeWord = opts.wholeWord ?? false
  const q = matchCase ? query : foldCase(query)
  if (!q) return []
  const matches: SearchMatch[] = []
  for (let pageIndex = 0; pageIndex < index.length; pageIndex++) {
    const { text, lower, items } = index[pageIndex]!
    // The sensitive path reads the original text; the insensitive path reuses
    // the precomputed fold so a search never re-folds the whole page. foldCase
    // is length-preserving, so hit offsets are valid in `text` either way.
    const hay = matchCase ? text : lower
    let from = 0
    while (matches.length < MAX_MATCHES) {
      const s = hay.indexOf(q, from)
      if (s < 0) break
      if (wholeWord && !wordBoundaryOk(text, s, q.length)) {
        from = s + 1
        continue
      }
      const e = s + q.length
      from = e
      const rects: [number, number, number, number][] = []
      for (const it of items) {
        if (it.end <= s || it.start >= e) continue
        const [x1, x2] = runSpanX(text, it, s, e)
        if (x2 - x1 < 0.01) continue
        rects.push([x1, it.y, x2, it.y + it.h])
      }
      if (rects.length > 0) matches.push({ pageIndex, rects })
    }
    if (matches.length >= MAX_MATCHES) break
  }
  return matches
}

/**
 * Pages to list as "found in AI-read text" (spec §7). AI-read text has no
 * positions, so a page is listed only when its AI-read text holds the query
 * and its positioned text (the text layer, with Windows OCR for scanned
 * pages: the `index` the viewer searches) holds none of it. `aiTexts` is keyed
 * by 1-based page; the answer is 0-based page indices, ascending.
 */
export function aiReadOnlyPages(
  index: SearchIndex,
  aiTexts: ReadonlyMap<number, string>,
  query: string,
): number[] {
  const q = foldCase(query)
  if (!q) return []
  const out: number[] = []
  for (const [page, text] of aiTexts) {
    const pageIndex = page - 1
    if (pageIndex < 0) continue
    if (index[pageIndex]?.lower.includes(q)) continue
    if (foldCase(text).includes(q)) out.push(pageIndex)
  }
  return out.sort((a, b) => a - b)
}
