import { describe, expect, it } from 'vitest'
import type { PDFDocumentProxy } from 'pdfjs-dist'
import { foldCase } from '@seuoffice/ui'
import {
  buildSearchIndex,
  runCharsInX,
  runSpanX,
  searchInIndex,
  type SearchIndex,
} from '../src/renderer/search'

interface FakeItem {
  str?: string
  transform?: number[]
  width?: number
  height?: number
  hasEOL?: boolean
}

function fakeDoc(pages: FakeItem[][]): PDFDocumentProxy {
  return {
    numPages: pages.length,
    getPage: async (n: number) => ({
      getTextContent: async () => ({ items: pages[n - 1] }),
    }),
  } as unknown as PDFDocumentProxy
}

const item = (str: string, x: number, y: number, w: number, h: number): FakeItem => ({
  str,
  transform: [1, 0, 0, 1, x, y],
  width: w,
  height: h,
})

describe('buildSearchIndex', () => {
  it('concatenates item text per page and records char ranges', async () => {
    const doc = fakeDoc([[item('Hello ', 10, 700, 60, 12), item('World', 70, 700, 50, 12)]])
    const index = await buildSearchIndex(doc)
    expect(index).toHaveLength(1)
    expect(index[0]!.text).toBe('Hello World')
    expect(index[0]!.lower).toBe('hello world')
    expect(index[0]!.items).toEqual([
      { start: 0, end: 6, x: 10, y: 700, w: 60, h: 12 },
      { start: 6, end: 11, x: 70, y: 700, w: 50, h: 12 },
    ])
  })

  it('inserts newlines for hasEOL and skips empty/invalid items', async () => {
    const doc = fakeDoc([
      [
        { ...item('line1', 0, 0, 10, 10), hasEOL: true },
        { str: '', hasEOL: true }, // empty text still contributes the EOL
        { transform: [1, 0, 0, 1, 0, 0] }, // no str -> skipped entirely
        item('line2', 0, 0, 10, 10),
      ],
    ])
    const index = await buildSearchIndex(doc)
    expect(index[0]!.text).toBe('line1\n\nline2')
  })

  it('keeps text from an item that carries no transform', async () => {
    // Geometry is missing but the glyphs are real: dropping the text made the
    // item unsearchable while its hasEOL newline still shifted the line breaks.
    const doc = fakeDoc([
      [{ str: 'invisible', width: 40, height: 12, hasEOL: true }, item('Visible', 10, 700, 60, 12)],
    ])
    const index = await buildSearchIndex(doc)

    expect(index[0]!.text).toBe('invisible\nVisible')
    expect(index[0]!.lower).toBe('invisible\nvisible')
    // No box to highlight for the geometry-less item, but the following item's
    // char range still accounts for the text that was kept.
    expect(index[0]!.items).toEqual([{ start: 10, end: 17, x: 10, y: 700, w: 60, h: 12 }])
    expect(searchInIndex(index, 'Visible')).toHaveLength(1)
  })

  it('derives height from the transform when height is missing', async () => {
    const doc = fakeDoc([[{ str: 'x', transform: [1, 0, 3, 4, 0, 0], width: 5 }]])
    const index = await buildSearchIndex(doc)
    expect(index[0]!.items[0]!.h).toBe(5) // hypot(3, 4)
  })

  it('flags rotated runs and leaves upright ones unflagged', async () => {
    const doc = fakeDoc([
      [
        item('upright', 10, 700, 60, 12),
        { str: 'rotated', transform: [0, 12, -12, 0, 200, 400], width: 60, height: 12 },
      ],
    ])
    const index = await buildSearchIndex(doc)
    expect(index[0]!.items[0]!.rot).toBeUndefined()
    expect(index[0]!.items[1]!.rot).toBe(true)
  })

  it('synthetic italic shear (c \u2260 0, horizontal baseline) is not flagged as rotated', async () => {
    // ~12\u00b0 shear as writers emit for fake italics: b = 0, c = tan(12\u00b0) \u00d7 size
    const doc = fakeDoc([
      [{ str: 'emphasis', transform: [12, 0, 2.55, 12, 100, 700], width: 48, height: 12 }],
    ])
    const index = await buildSearchIndex(doc)
    expect(index[0]!.items[0]!.rot).toBeUndefined()
  })
})

describe('searchInIndex', () => {
  const entry = (text: string, items: SearchIndex[number]['items']): SearchIndex[number] => ({
    text,
    lower: foldCase(text),
    items,
  })

  it('returns empty for an empty query', () => {
    const index = [entry('abc', [{ start: 0, end: 3, x: 0, y: 0, w: 30, h: 10 }])]
    expect(searchInIndex(index, '')).toEqual([])
  })

  it('finds case-insensitive matches with rects placed by glyph advance', () => {
    const index = [entry('Hello World', [{ start: 0, end: 11, x: 0, y: 700, w: 110, h: 12 }])]
    const matches = searchInIndex(index, 'WORLD')
    expect(matches).toHaveLength(1)
    expect(matches[0]!.pageIndex).toBe(0)
    // Set in Helvetica, 'Hello ' takes 2556 of the run's 5167 units: 'World'
    // starts at 54.4 of 110, not at 6/11 of the width
    expect(matches[0]!.rects).toHaveLength(1)
    const [x1, y1, x2, y2] = matches[0]!.rects[0]!
    expect(Math.abs(x1 - 54.4)).toBeLessThan(1)
    expect(y1).toBe(700)
    expect(x2).toBeCloseTo(110)
    expect(y2).toBe(712)
  })

  it('spans multiple items with one rect per item', () => {
    const index = [
      entry('abcdeg', [
        { start: 0, end: 3, x: 0, y: 0, w: 30, h: 10 },
        { start: 3, end: 6, x: 30, y: 0, w: 30, h: 10 },
      ]),
    ]
    const matches = searchInIndex(index, 'cd')
    expect(matches).toHaveLength(1)
    expect(matches[0]!.rects).toHaveLength(2)
    expect(matches[0]!.rects[0]).toEqual([20, 0, 30, 10])
    expect(matches[0]!.rects[1]).toEqual([30, 0, 40, 10])
  })

  it('reports every occurrence and the correct page index', () => {
    const index = [
      entry('nothing here', [{ start: 0, end: 12, x: 0, y: 0, w: 120, h: 10 }]),
      entry('foo bar foo', [{ start: 0, end: 11, x: 0, y: 0, w: 110, h: 10 }]),
    ]
    const matches = searchInIndex(index, 'foo')
    expect(matches).toHaveLength(2)
    expect(matches.every((m) => m.pageIndex === 1)).toBe(true)
  })

  it('skips matches falling in EOL-only gaps with no item coverage', () => {
    // '\n' at chars 5..6 belongs to no item -> no rects -> match dropped
    const index = [
      entry('hello\nworld', [
        { start: 0, end: 5, x: 0, y: 0, w: 50, h: 10 },
        { start: 6, end: 11, x: 0, y: -20, w: 50, h: 10 },
      ]),
    ]
    expect(searchInIndex(index, 'hello')).toHaveLength(1)
    expect(searchInIndex(index, 'world')).toHaveLength(1)
    // The match itself spans the newline; rects come from both surrounding items
    expect(searchInIndex(index, 'hello\nworld')[0]!.rects).toHaveLength(2)
  })

  it('caps results at 1000 matches', () => {
    const text = 'a'.repeat(2000)
    const index = [entry(text, [{ start: 0, end: 2000, x: 0, y: 0, w: 2000, h: 10 }])]
    expect(searchInIndex(index, 'a')).toHaveLength(1000)
  })

  it('keeps folded text the same length so rects stay aligned (dotted capital)', async () => {
    const doc = fakeDoc([[item('\u0130', 10, 700, 10, 12)]])
    const index = await buildSearchIndex(doc)
    expect(index[0]!.lower.length).toBe(index[0]!.text.length)
    const matches = searchInIndex(index, 'i')
    expect(matches).toHaveLength(0)
    expect(searchInIndex(index, '\u0130')).toHaveLength(1)
  })
})

describe('searchInIndex \u2014 matchCase', () => {
  const entry = (text: string): SearchIndex[number] => ({
    text,
    lower: foldCase(text),
    items: [{ start: 0, end: text.length, x: 0, y: 0, w: text.length * 10, h: 10 }],
  })

  it('off by default: matches ignore case', () => {
    const index = [entry('Hello World')]
    expect(searchInIndex(index, 'hElLo WoRlD')).toHaveLength(1)
  })

  it('on: only exact-case hits are returned', () => {
    const index = [entry('Hello hello HELLO')]
    expect(searchInIndex(index, 'Hello', { matchCase: true })).toHaveLength(1)
    expect(searchInIndex(index, 'hello', { matchCase: true })).toHaveLength(1)
    expect(searchInIndex(index, 'HELLO', { matchCase: true })).toHaveLength(1)
  })

  it('on: the precomputed fold is bypassed (original text is searched)', () => {
    const index = [entry('\u0130stanbul istanbul')]
    // '\u0130'.toLowerCase() grows a dot; the fold keeps it length-stable, so the
    // case-sensitive scan over the original text finds plain 'istanbul' only
    expect(searchInIndex(index, 'istanbul', { matchCase: true })).toHaveLength(1)
    expect(searchInIndex(index, '\u0130stanbul', { matchCase: true })).toHaveLength(1)
  })

  it('combines with wholeWord', () => {
    const index = [entry('Word word Word')]
    expect(searchInIndex(index, 'word', { matchCase: true, wholeWord: true })).toHaveLength(1)
    expect(searchInIndex(index, 'Word', { matchCase: true, wholeWord: true })).toHaveLength(2)
  })
})

describe('searchInIndex \u2014 wholeWord', () => {
  const entry = (text: string): SearchIndex[number] => ({
    text,
    lower: foldCase(text),
    items: [{ start: 0, end: text.length, x: 0, y: 0, w: text.length * 10, h: 10 }],
  })

  it('off by default: substrings inside longer words match', () => {
    const index = [entry('word words wordy')]
    expect(searchInIndex(index, 'word')).toHaveLength(3)
  })

  it('on: hits glued into a longer word are rejected', () => {
    const index = [entry('word words wordy a word')]
    expect(searchInIndex(index, 'word', { wholeWord: true })).toHaveLength(2)
  })

  it('on: punctuation and digits delimit words', () => {
    const index = [entry('foo.bar foo-bar (foo) foo1')]
    expect(searchInIndex(index, 'foo', { wholeWord: true })).toHaveLength(3)
  })

  it('on: an underscore still counts as a word character', () => {
    const index = [entry('foo_bar foo')]
    expect(searchInIndex(index, 'foo', { wholeWord: true })).toHaveLength(1)
  })

  it('degrades to plain matching for CJK sequences (CJK has no word boundaries)', () => {
    const index = [entry('\u4e2d\u6587\u6d4b\u8bd5\u4e2d\u6587\u6d4b\u8bd5\u4e2d\u6587')]
    expect(searchInIndex(index, '\u4e2d\u6587', { wholeWord: true })).toHaveLength(3)
  })

  it('treats a CJK neighbour as a delimiter on the Latin side', () => {
    const index = [entry('\u4e2d\u6587word\u4e2d\u6587 word-word')]
    // 'word' glued between CJK counts as whole, and both halves of the
    // hyphen-delimited 'word-word' are whole words of their own
    expect(searchInIndex(index, 'word', { wholeWord: true })).toHaveLength(3)
  })

  it('still rejects Latin runs glued into longer Latin words next to CJK', () => {
    const index = [entry('\u4e2d\u6587wordy\u4e2d\u6587')]
    expect(searchInIndex(index, 'word', { wholeWord: true })).toHaveLength(0)
  })

  it('works across item boundaries where the hit spans two items', () => {
    const index = [
      {
        text: 'abc def',
        lower: 'abc def',
        items: [
          { start: 0, end: 4, x: 0, y: 0, w: 40, h: 10 },
          { start: 4, end: 7, x: 40, y: 0, w: 30, h: 10 },
        ],
      },
    ]
    expect(searchInIndex(index, 'def', { wholeWord: true })).toHaveLength(1)
    expect(searchInIndex(index, 'c d', { wholeWord: true })).toHaveLength(0)
  })
})

describe('placing a hit inside a run', () => {
  const entry = (text: string, items: SearchIndex[number]['items']): SearchIndex[number] => ({
    text,
    lower: foldCase(text),
    items,
  })

  it('gives every glyph of a fixed-pitch run the same cell', () => {
    // Courier 20pt from x 20: 12pt a glyph, so 'WW' after eight 'i's runs 116..140
    const index = [
      entry('iiiiiiiiWW', [{ start: 0, end: 10, x: 20, y: 0, w: 120, h: 20, mono: true }]),
    ]
    const [x1, , x2] = searchInIndex(index, 'WW')[0]!.rects[0]!
    expect(x1).toBeCloseTo(116, 6)
    expect(x2).toBeCloseTo(140, 6)
  })

  it('gives a wide CJK glyph two cells of a fixed-pitch run', () => {
    const index = [
      entry('\uac00a\uac00', [{ start: 0, end: 3, x: 0, y: 0, w: 50, h: 10, mono: true }]),
    ]
    expect(searchInIndex(index, 'a')[0]!.rects[0]).toEqual([20, 0, 30, 10])
  })

  it('covers the glyph a lone combining mark sits on', () => {
    // 'e' + COMBINING ACUTE ACCENT, then 'x': the mark has no advance of its own
    const text = 'e\u0301x'
    const index = [entry(text, [{ start: 0, end: 3, x: 0, y: 0, w: 20, h: 10 }])]
    const hits = searchInIndex(index, '\u0301')
    expect(hits).toHaveLength(1)
    const [x1, , x2] = hits[0]!.rects[0]!
    expect(x1).toBe(0)
    // the box takes in the 'e' the accent is drawn on, not the 'x'
    expect(x2).toBeGreaterThan(5)
    expect(x2).toBeLessThan(15)
    expect(runSpanX(text, index[0]!.items[0]!, 0, 1)).toEqual([x1, x2])
  })

  it('maps an x range back to the characters under it, marks with their glyph', () => {
    const mono = { start: 0, end: 10, x: 20, w: 120, mono: true }
    expect(runCharsInX('iiiiiiiiWW', mono, 116, 140)).toEqual([8, 10])
    expect(runCharsInX('iiiiiiiiWW', mono, 20, 44)).toEqual([0, 2])
    expect(runCharsInX('iiiiiiiiWW', mono, 141, 150)).toBeNull()
    const accented = { start: 0, end: 3, x: 0, w: 20 }
    const [, x2] = runSpanX('e\u0301x', accented, 0, 2)
    expect(runCharsInX('e\u0301x', accented, 0, x2)).toEqual([0, 2])
  })

  it('quotes only the glyph under the range, not the one whose mark or second half precedes it', () => {
    // 'e' + COMBINING ACUTE ACCENT + 'x': the box of 'x' alone quotes 'x'
    const accented = { start: 0, end: 3, x: 0, w: 20 }
    const [ax1, ax2] = runSpanX('e\u0301x', accented, 2, 3)
    expect(runCharsInX('e\u0301x', accented, ax1, ax2)).toEqual([2, 3])
    // an emoji is two UTF-16 units; the box of the 'x' after it quotes 'x'
    const emoji = { start: 0, end: 3, x: 0, w: 20 }
    const [ex1, ex2] = runSpanX('\u{1F600}x', emoji, 2, 3)
    expect(runCharsInX('\u{1F600}x', emoji, ex1, ex2)).toEqual([2, 3])
    // and the box of the emoji alone quotes both of its units, never half of it
    const [gx1, gx2] = runSpanX('\u{1F600}x', emoji, 0, 2)
    expect(runCharsInX('\u{1F600}x', emoji, gx1, gx2)).toEqual([0, 2])
  })

  it('reads marks outside the BMP by code point', () => {
    // 'a' + VARIATION SELECTOR-17 (U+E0100, a surrogate pair) + 'b': the selector
    // draws nothing, so 'a' and 'b' share the width evenly
    const selector = { start: 0, end: 4, x: 0, w: 20 }
    expect(runSpanX('a\u{E0100}b', selector, 3, 4)).toEqual([10, 20])
    // an accent on an emoji: a hit on the accent covers the whole emoji, from its first unit
    const text = '\u{1F600}\u0301x'
    const run = { start: 0, end: 4, x: 0, w: 23 }
    const [x1, x2] = runSpanX(text, run, 2, 3)
    expect(x1).toBe(0)
    expect(x2).toBeCloseTo(12, 6)
  })

  it('places a thousand hits in one ten-thousand-character run in linear time', () => {
    // each hit used to sum the whole run again: about 1.3 s of a blocked renderer here
    const text = 'abcdefghi '.repeat(1000)
    const index = [entry(text, [{ start: 0, end: text.length, x: 0, y: 0, w: 50_000, h: 10 }])]
    const t0 = performance.now()
    const hits = searchInIndex(index, 'abc')
    const elapsed = performance.now() - t0
    expect(hits).toHaveLength(1000)
    expect(elapsed).toBeLessThan(250)
  })
})
