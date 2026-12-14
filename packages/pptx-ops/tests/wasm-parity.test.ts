import { describe, expect, it } from 'vitest'
import {
  addElement,
  createBlankPptx,
  getSlideAnimations,
  openPptx,
  type Paragraph,
} from '@seuoffice/pptx-engine'
import * as reference from '../../../tools/pptx-diff/reference/ops'
import * as ops from '../src'

describe('slides operations compared with the TypeScript engine', () => {
  it('preserves the plan, journal, failure ordering and live state', async () => {
    const test = async (run: typeof ops.runTxn, req: ops.TxnRequest) => {
      const deck = await openPptx(await createBlankPptx())
      const result = run(deck, structuredClone(req))
      return { result, size: deck.deck.size, slides: deck.deck.slides.map((s) => s.path) }
    }
    const requests: ops.TxnRequest[] = [
      { ops: [] },
      { ops: [{ op: 'unknown' }, { op: 'setText', target: { slide: 2 } }] },
      { ops: [{ op: 'setSlideSize', cx: '13in', cy: '7in' }] },
      { ops: [{ op: 'deleteSlide', target: { slide: 0 } }] },
      { ops: [{ op: 'setHidden', target: { slide: 0 }, hidden: true }, { op: 'unknown' }] },
      { ops: [{ op: 'setNotes', target: { slide: 0 }, text: 'bad\u000btext' }] },
    ]
    for (const req of requests) {
      for (const options of [{}, { dryRun: true }, { isolation: 'per_op' as const }]) {
        const request = { ...req, ...options }
        expect(await test(ops.runTxn, request)).toEqual(await test(reference.runTxn, request))
      }
    }
  })

  it('matches identity lookup, withheld edit refusal and safe errors without exposing hidden words', async () => {
    const opened = await openPptx(await createBlankPptx())
    const slide = opened.deck.slides[0]!
    const el = addElement(slide, { kind: 'rect', offset: { x: 1, y: 2, cx: 10000, cy: 10000 } })
    Object.assign(el, {
      text: { paragraphs: [{ runs: [{ text: 'private words', redact: 'keep' }] }] },
    })
    for (const slideRef of [0, 's_1', 1, -1, 's_999']) {
      for (const ref of [el.id, 'missing']) {
        const request = {
          withhold: true,
          ops: [{ op: 'deleteElement', target: { slide: slideRef, el: ref } }],
        }
        const expected = reference.runTxn(opened, structuredClone(request))
        const result = ops.runTxn(opened, structuredClone(request))
        expect(result).toEqual(expected)
        expect(result.applied).toBe(false)
        expect(JSON.stringify(result)).not.toContain('private words')
        if (slideRef === 0 && ref === el.id)
          expect(result.failures?.[0]?.error).toContain('{{keep}}')
      }
    }
    expect(ops.slideWithheldLabel(opened, opened.deck.slides[0]!)).toBe('keep')
  })

  it('returns the same validation guidance for content, formatting and timeline payloads', async () => {
    const deck = await openPptx(await createBlankPptx())
    const offset = { x: 0, y: 0, cx: 1000000, cy: 500000 }
    const el = addElement(deck.deck.slides[0]!, { kind: 'rect', offset })
    const target = { slide: 0, el: el.id }
    const requests: ops.Op[] = [
      { op: 'addElement', offset, kind: 'rect', adjustments: { adj: Infinity } },
      { op: 'addElement', offset, kind: 'rect', bodyPr: { autoFit: 'wide' } },
      { op: 'addTable', offset, rows: 1, cols: 2, colWidthsEmu: ['1in', '2in'] },
      { op: 'addTable', offset, rows: 1, cols: 2, colWidthsEmu: [200] },
      { op: 'addTable', offset, rows: 1, cols: 76 },
      { op: 'addChart', offset, kind: 'bar', series: [{}], categories: ['A'] },
      { op: 'addAnimation', effect: 'fly-in', direction: 'top', trigger: 'after previous' },
      { op: 'addAnimation', effect: 'unknown' },
      { op: 'addAnimation', effect: 'spin', direction: 'right' },
      { op: 'setFill', fill: { stops: [{ pos: 0 }, { pos: 1 }] } },
      { op: 'setFill', fill: '#aabbcc' },
      { op: 'setStroke', stroke: null },
      { op: 'setStroke', stroke: { color: '000000', widthEmu: '1pt' } },
      { op: 'setStroke', stroke: { color: '000000', widthEmu: 0 } },
      { op: 'setFont', font: { fontSizePt: 0 } },
      { op: 'setFont', font: { fontSizeStep: { dir: 0, mode: 'ladder' } } },
      { op: 'setFont', font: { letterSpacingPt: 4001 } },
      { op: 'setParagraphFormat', format: { lineSpacingPct: 13201 } },
      { op: 'setParagraphFormat', format: { bullet: 'blip' } },
      { op: 'setParagraphFormat', format: { rtl: false, startAt: 2 } },
      { op: 'setLink', link: { kind: 'action', action: 'other' } },
      { op: 'setLink', link: { kind: 'slide', slideIndex: -1 } },
      { op: 'setLink', link: null },
      { op: 'setText', paragraphs: [{ runs: [{ text: 'test', link: { kind: 'url', url: '' } }] }] },
    ]
    const req = { dryRun: true, ops: requests.map((op) => ({ ...op, target })) }
    expect(ops.runTxn(deck, structuredClone(req))).toEqual(
      reference.runTxn(deck, structuredClone(req)),
    )
  })

  it('replays timeline edits against the live sequence and rolls back a late invalid position', async () => {
    const test = async (run: typeof ops.runTxn, isolation: 'atomic' | 'per_op') => {
      const deck = await openPptx(await createBlankPptx())
      const slide = deck.deck.slides[0]!
      const el = addElement(slide, { kind: 'rect', offset: { x: 0, y: 0, cx: 100000, cy: 150000 } })
      const target = { slide: 0, el: el.id }
      const result = run(deck, {
        isolation,
        ops: [
          { op: 'addAnimation', target, effect: 'fade' },
          { op: 'addAnimation', target, effect: 'flyIn', direction: 'left', after: 0 },
          { op: 'reorderAnimation', target, seq: 0, to: 1 },
          { op: 'removeAnimation', target, seq: 1 },
          { op: 'removeAnimation', target, seq: 7 },
        ],
      })
      return {
        timeline: getSlideAnimations(deck.deck.slides[0]!),
        applied: result.applied,
        logs: result.records?.map(({ before, after }) => ({ before, after })),
        errors: result.failures?.map(({ index, error }) => ({ index, error })),
      }
    }
    for (const mode of ['atomic', 'per_op'] as const) {
      expect(await test(ops.runTxn, mode)).toEqual(await test(reference.runTxn, mode))
    }
  })

  it('keeps the same formatting when splitting, replacing or unlinking runs', () => {
    const old: Paragraph[] = [
      {
        level: 2,
        indent: -100,
        pPrExplicit: { marL: true },
        runs: [
          {
            text: 'link',
            hyperlink: 'https://example.org',
            underline: true,
            underlineImplicit: true,
          },
          { text: 'body text', fontSize: 14, baseline: 40, bold: true, redact: 'masked' },
        ],
      },
    ]
    for (const srcRun of [undefined, 0, 1]) {
      for (const level of [undefined, 0, 3]) {
        for (const link of [undefined, null, { kind: 'slide' as const, slideIndex: 0 }]) {
          const edit = [
            {
              level,
              runs: [
                {
                  text: '한글',
                  srcRun,
                  link,
                  baseline: 30,
                  bold: false,
                  fontSize: 15,
                  underline: false,
                  redact: null,
                },
              ],
            },
          ]
          const result = ops.applyEditParagraphs(old, edit)
          const expected = reference.applyEditParagraphs(old, edit)
          expect(result).toEqual(expected)
          expect(ops.levelsChanged(old, edit)).toEqual(reference.levelsChanged(old, edit))
          expect(ops.fontSizeDriftNote(old, edit, result)).toEqual(
            reference.fontSizeDriftNote(old, edit, expected),
          )
        }
      }
    }
  })

  it('maps styles and geometry in the same order and units', async () => {
    const deck = await openPptx(await createBlankPptx())
    const req: ops.ApplyEditScriptOp = {
      slideIndex: 0,
      fitWidthPx: 480,
      boxes: [
        { id: 'child', groupId: 'group', x: 15, y: 12, w: 80, h: 30, rotation: 90 },
        { id: 'group', x: -1, y: 0, w: 150, h: 100, rotation: 0 },
      ],
      edits: [
        {
          id: 'child',
          groupId: 'group',
          kind: 'style',
          style: { align: 'center', bold: true, fontSize: 12 },
        },
        { id: 'shape', kind: 'stroke', stroke: { color: '#abcdef', widthPt: 1.5 } },
      ],
    }
    expect(ops.mapScriptOps(deck, req)).toEqual(reference.mapScriptOps(deck, req))
  })

  it('keeps OMML and fallback text identical', () => {
    for (const formula of ['x_i^2', '\\frac{a+b}{c}', '\\sqrt{x}', '\\sum_{i=1}^n i']) {
      expect(ops.equationRun(formula)).toEqual(reference.equationRun(formula))
    }
  })

  it('matches unit parsing and both font-size step modes at the boundaries', () => {
    for (const unit of ['px', 'pt', 'pc', 'in', 'mm', 'cm', 'emu', 'em', '']) {
      for (const value of ['-1.5', '1.', '.03', '0', '42', '1e5', '9'.repeat(400)]) {
        expect(ops.parseLength(value + unit)).toBe(reference.parseLength(value + unit))
      }
    }
    for (const size of [1, 7.9, 8, 10.2, 96, 4000, Number.NaN]) {
      for (const dir of [-1, 1] as const) {
        expect(ops.nudgeFontSizePt(size, dir)).toBe(reference.nudgeFontSizePt(size, dir))
        expect(ops.stepFontSizePt(size, dir)).toBe(reference.stepFontSizePt(size, dir))
      }
    }
  })
})
