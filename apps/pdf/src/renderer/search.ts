import type { PDFDocumentProxy } from 'pdfjs-dist'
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
          items.push({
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
          })
        }
        text += it.str
      }
      if (it.hasEOL) text += '\n'
    }
    entries.push({ text, lower: foldCase(text), items })
  }
  return entries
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
 * Estimated advance of the UTF-16 unit at `i` of `s`, in em. A text item only
 * carries its total width, so a hit inside it is placed by these estimates.
 * Counting characters instead put a hit in a run that mixes Hangul or other
 * wide CJK glyphs with Latin, digits and spaces about one glyph to the left,
 * since a wide glyph is about one and a half digits across. The values are the
 * median advances of common Korean text faces (Gothic and Myeongjo): what
 * matters is the ratio between the classes, as the item's real width is shared
 * out in proportion. Faces differ on that ratio, so an edge can still be off
 * by up to about a fifth of an em (more in display faces); the glyph advances
 * themselves are not in the text content pdf.js hands out.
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
  for (let k = 0; k < len; k++) prefix[k + 1] = prefix[k]! + charAdvance(text, it.start + k, mono)
  runPrefixes.set(it, { text, prefix })
  return prefix
}

/**
 * PDF-space x range of the text [from, to) within one item, clipped to the
 * item. `text` is the page text the item's start/end index into. The item's
 * width is shared out by estimated glyph advances (`charAdvance`). A combining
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

/** Full-text search with optional case/word modifiers; rects placed within items by estimated glyph advances (see `runSpanX`; bounding box for rotated glyphs) */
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
