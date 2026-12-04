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
    const runs: { item: IndexedItem; str: string; scale: number }[] = []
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
            w: it.width ?? 0,
            h,
            ...(rot ? { rot: true } : {}),
            ...(typeof it.fontName === 'string' ? { font: it.fontName } : {}),
            ...(typeof it.fontName === 'string' && styles[it.fontName]?.fontFamily === 'monospace'
              ? { mono: true }
              : {}),
          }
          items.push(item)
          if (!rot) {
            // the run's horizontal scale: PDF units per em of its font size
            runs.push({
              item,
              str: it.str,
              scale: Math.hypot(it.transform[0] ?? 0, it.transform[1] ?? 0),
            })
          }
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

/** One step of the text a page draws: a glyph, or a move between glyphs */
type GlyphStep = { unicode: string; em: number; usable: boolean } | { gap: number }

interface DrawnGlyph {
  unicode?: string
  width?: number
  isSpace?: boolean
}

/**
 * The glyphs the page draws, in drawing order, with each advance in em of the
 * font size: the glyph's width from the font (the PDF's /Widths or /W, which
 * pdf.js reads) plus the character and word spacing, the same sum pdf.js draws
 * with. Moves inside a text array (kerning, or the gap that becomes a space in
 * the text content) are gap steps. Null when the page offers no operator list.
 */
async function pageGlyphSteps(page: PDFPageProxy): Promise<GlyphStep[] | null> {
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
  type TextState = { em: number; size: number; usable: boolean; tc: number; tw: number }
  let state: TextState = { em: 0.001, size: 1, usable: false, tc: 0, tw: 0 }
  const saved: TextState[] = []
  const steps: GlyphStep[] = []
  for (let i = 0; i < ops.fnArray.length; i++) {
    const fn = ops.fnArray[i]
    const args = ops.argsArray[i] as unknown[]
    if (fn === OPS.save) saved.push({ ...state })
    else if (fn === OPS.restore) state = saved.pop() ?? state
    else if (fn === OPS.setCharSpacing) state.tc = Number(args[0]) || 0
    else if (fn === OPS.setWordSpacing) state.tw = Number(args[0]) || 0
    else if (fn === OPS.setFont) {
      const font = fonts.get(String(args[0]))
      const size = Math.abs(Number(args[1]))
      state.em = font?.fontMatrix?.[0] ?? 0.001
      state.size = size > 0 ? size : 1
      // a vertical font advances down the page; its runs keep the estimate
      state.usable = !!font && !font.vertical && size > 0
    } else if (fn === OPS.showText) {
      for (const glyph of args[0] as (DrawnGlyph | number | null)[]) {
        if (typeof glyph === 'number') steps.push({ gap: -glyph / 1000 })
        else if (glyph) {
          const spacing = state.tc + (glyph.isSpace ? state.tw : 0)
          steps.push({
            unicode: glyph.unicode ?? '',
            em: (glyph.width ?? 0) * state.em + spacing / state.size,
            usable: state.usable && Number.isFinite(glyph.width),
          })
        }
      }
    }
  }
  return steps
}

const isBlank = (s: string): boolean => s === '' || /^\s+$/u.test(s)

/**
 * Give each run the advances of the glyphs that drew it (`IndexedItem.adv`).
 * pdf.js builds the text content from the same glyphs in the same order, so
 * the runs' characters are matched to the glyph stream in turn: each glyph's
 * advance goes to its first code point (split over the letters of a ligature),
 * a move or a space glyph widens the character before it, and a space pdf.js
 * put in for a gap gets that gap. A run that does not match (reordered
 * right-to-left text, a glyph mapped to other characters) keeps the estimate,
 * and the next run picks the stream up again where its own text starts.
 */
async function attachGlyphAdvances(
  page: PDFPageProxy,
  runs: { item: IndexedItem; str: string; scale: number }[],
): Promise<void> {
  let steps: GlyphStep[] | null = null
  try {
    steps = await pageGlyphSteps(page)
  } catch {
    // an unreadable page keeps the estimates
  } finally {
    if (typeof page.cleanup === 'function') page.cleanup()
  }
  if (!steps) return
  const glyphText = (step: GlyphStep | undefined): string | null =>
    step && 'unicode' in step && !isBlank(step.unicode) ? step.unicode : null
  let p = 0
  for (const { item, str, scale } of runs) {
    if (!(scale > 0) || !(item.w > 0)) continue
    // pick the stream up where the run's first letters are drawn: right here
    // unless a run before did not match
    const head = str.replace(/\s+/gu, '').slice(0, 4)
    const drawsHead = (q: number): boolean => {
      let drawn = ''
      for (let r = q; r < steps.length && drawn.length < head.length; r++) {
        drawn += (glyphText(steps[r]) ?? '').normalize('NFKC')
      }
      return drawn.startsWith(head.normalize('NFKC'))
    }
    for (let q = p; head && q < Math.min(steps.length, p + 4096); q++) {
      if (glyphText(steps[q]) === null || !drawsHead(q)) continue
      // back up over the moves just before it, which belong to the run too
      while (q > p && glyphText(steps[q - 1]) === null) q--
      p = q
      break
    }
    const adv = new Float64Array(str.length)
    const gapFed = new Uint8Array(str.length)
    let k = 0
    let ok = true
    let pending = 0
    while (k < str.length) {
      // moves and blank glyphs before the next character
      while (p < steps.length && glyphText(steps[p]) === null) {
        const step = steps[p]!
        pending += 'gap' in step ? step.gap : step.em
        p++
      }
      if (/\s/u.test(str[k]!)) {
        if (pending > 0) {
          adv[k] = pending * scale
          gapFed[k] = 1
        }
        pending = 0
        k++
        continue
      }
      if (k > 0) adv[k - 1]! += pending * scale
      pending = 0
      const step = steps[p]
      if (!step || !('unicode' in step) || !step.usable) {
        ok = false
        break
      }
      let u = step.unicode
      if (!str.startsWith(u, k)) u = u.normalize('NFKC')
      if (!str.startsWith(u, k)) {
        ok = false
        break
      }
      // the glyph's advance over the letters it stands for; marks and low surrogates add none
      const letters: number[] = []
      for (let j = 0; j < u.length; j++) if (!isClusterTail(str, k + j)) letters.push(k + j)
      for (const j of letters) adv[j] = (step.em * scale) / letters.length
      k += u.length
      p++
    }
    if (!ok) continue
    // spaces pdf.js put in for a move between text operators share what is left of the run's width
    let known = 0
    const unfed: number[] = []
    for (let j = 0; j < str.length; j++) {
      known += adv[j]!
      if (/\s/u.test(str[j]!) && !gapFed[j]) unfed.push(j)
    }
    const rest = item.w - known
    if (unfed.length > 0 && rest > 0) for (const j of unfed) adv[j] = rest / unfed.length
    if (!(known > 0)) continue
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
