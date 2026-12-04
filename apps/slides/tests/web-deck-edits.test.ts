// @vitest-environment node
/**
 * The web page's editing bridge (src/web/deck-edits.ts) for the edits people make most after
 * typing: duplicating slides, reordering them, and moving or resizing a shape. Each runs against
 * the page's real session state, steps through undo and redo, and survives a save and a reopen.
 */
import { readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { resolve } from 'node:path'
import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('electron', () => ({
  app: {
    getPath: () => tmpdir(),
    getName: () => 'slides-test',
    getVersion: () => '0',
    whenReady: () => Promise.resolve(),
  },
  dialog: {},
  clipboard: { writeBuffer: () => {} },
  ipcMain: { handle: () => {}, on: () => {}, removeHandler: () => {} },
  BrowserWindow: class {},
  webContents: { getAllWebContents: () => [], fromId: () => null },
  nativeImage: {},
  shell: {},
}))
// The shaping chain loads a harfbuzz wasm that cannot resolve in the unit-test env
vi.mock('../src/main/shaped-metrics', () => ({
  shapedMetricsReady: async () => {},
  refineComplexWidths: async () => {},
  complexScriptOf: () => null,
  initShapedMetrics: () => {},
  gtMeasure: (t: string) => ({ width: t.length * 8 }),
  shapedFamily: () => null,
  shapedMeasure: () => ({ width: 0 }),
}))
// The host side of the page: no document store or embed channel in a unit test
const dirtyReports: boolean[] = []
vi.mock('@seuoffice/web-platform', () => ({
  documentByPath: () => undefined,
  onHostSaveRequest: () => {},
  reportDirty: (dirty: boolean) => dirtyReports.push(dirty),
  saveReason: () => 'user',
  saveToHost: async () => {},
}))
// The page's open deck, without the fonts and blob URLs a browser page loads
const page = vi.hoisted(() => ({ session: undefined as unknown }))
vi.mock('../src/web/session', async () => {
  const { buildAllRenderSlides } = await import('../src/main/session-state')
  const current = () => page.session as Session | undefined
  return {
    currentSession: current,
    forPage: <T>(rendered: T): T => rendered,
    renderDeck: () => {
      const session = current()
      return session ? buildAllRenderSlides(session.opened, session.fitWidthPx) : null
    },
  }
})

import { openPptx, savePptx, type OpenedPptx, type SlideElement } from '@seuoffice/pptx-engine'
import { EMU_PER_PX_96 } from '@seuoffice/pptx-render'
import type { Session } from '../src/main/session-state'
import type { SlidesApi } from '../src/shared/ipc'
import { deckEdits } from '../src/web/deck-edits'

const FIXTURE = resolve(
  __dirname,
  '../../../packages/pptx-engine/tests/fixtures/01_standard_business.pptx',
)

const api = deckEdits as SlidesApi

let fitWidthPx = 0

beforeEach(async () => {
  const opened = await openPptx(new Uint8Array(readFileSync(FIXTURE)))
  // one viewport pixel per 96-dpi pixel of the deck, so boxes read back in whole EMU steps
  fitWidthPx = opened.deck.size.cx / EMU_PER_PX_96
  page.session = { path: '/doc.pptx', opened, fitWidthPx, undoStack: [], redoStack: [] }
  dirtyReports.length = 0
})

const session = (): Session => page.session as Session

const textsOf = (elements: SlideElement[]): string[] =>
  elements.flatMap((el) =>
    el.type === 'group'
      ? textsOf(el.children)
      : 'text' in el && el.text
        ? [el.text.paragraphs.map((p) => p.runs.map((r) => r.text).join('')).join('\n')]
        : [],
  )

/** Every slide's text, the way a person tells the slides apart */
const deckTexts = (opened: OpenedPptx): string[][] =>
  opened.deck.slides.map((slide) => textsOf(slide.elements))

/** The deck the host would store, opened again */
async function reopened(): Promise<OpenedPptx> {
  return openPptx(await savePptx(session().opened))
}

/** A slide part's XML without the part-level ids a copy necessarily gets anew */
const slideBody = (opened: OpenedPptx, index: number): string =>
  opened.archive
    .readText(opened.deck.slides[index]!.path)!
    .replace(/<p:cNvPr id="\d+"/g, '<p:cNvPr id=""')
    .replace(/<a16:creationId [^>]*\/>/g, '')

describe('web slide edits: duplicate slides', () => {
  it('lands the copies after the last selected slide, undoes, redoes and saves them', async () => {
    const original = deckTexts(session().opened)
    expect(original).toHaveLength(5)

    const update = await api.duplicateSlides({ slideIndexes: [1, 2], fitWidthPx })
    expect(update).not.toBeNull()
    expect(update!.index).toBe(3)
    expect(update!.order).toHaveLength(7)
    const twice = [...original.slice(0, 3), original[1]!, original[2]!, ...original.slice(3)]
    expect(deckTexts(session().opened)).toEqual(twice)
    expect(await api.isDirty()).toBe(true)
    expect(dirtyReports.at(-1)).toBe(true)

    expect(await api.undo()).toHaveLength(5)
    expect(deckTexts(session().opened)).toEqual(original)
    expect(await api.redo()).toHaveLength(7)

    const saved = await reopened()
    expect(deckTexts(saved)).toEqual(twice)
    // a copy carries its slide's XML, not just its text
    expect(slideBody(saved, 3)).toBe(slideBody(saved, 1))
    expect(slideBody(saved, 4)).toBe(slideBody(saved, 2))
  })

  it('leaves the deck and its history alone for an empty selection', async () => {
    expect(await api.duplicateSlides({ slideIndexes: [], fitWidthPx })).toBeNull()
    expect(session().undoStack).toHaveLength(0)
    expect(await api.isDirty()).toBe(false)
  })
})

describe('web slide edits: reorder slides', () => {
  it('moves a dragged block to the gap, as one undo step that survives a save', async () => {
    const original = deckTexts(session().opened)
    const update = await api.moveSlides({ slideIndexes: [3, 4], insertAt: 0 })
    expect(update).not.toBeNull()
    expect(update!.sections).toEqual([])
    const moved = [original[3]!, original[4]!, ...original.slice(0, 3)]
    expect(deckTexts(session().opened)).toEqual(moved)
    expect(session().undoStack).toHaveLength(1)

    expect(await api.undo()).toHaveLength(5)
    expect(deckTexts(session().opened)).toEqual(original)
    await api.redo()
    expect(deckTexts(await reopened())).toEqual(moved)
  })

  it('moves one slide by index (zoom insertion)', async () => {
    const original = deckTexts(session().opened)
    expect(await api.moveSlide({ fromIndex: 4, toIndex: 1 })).not.toBeNull()
    expect(deckTexts(await reopened())).toEqual([
      original[0]!,
      original[4]!,
      ...original.slice(1, 4),
    ])
  })

  it('refuses a move that lands every slide where it was', async () => {
    expect(await api.moveSlides({ slideIndexes: [2], insertAt: 2 })).toBeNull()
    expect(session().undoStack).toHaveLength(0)
  })
})

describe('web slide edits: move and resize a shape', () => {
  /** The first top-level element of slide 1 that has a text body, and its box in EMU */
  const target = () => {
    const el = session().opened.deck.slides[0]!.elements.find(
      (candidate) => 'text' in candidate && candidate.text,
    )!
    return { id: el.id, box: { ...el.transform.offset } }
  }
  const boxOf = (opened: OpenedPptx, id: string) =>
    opened.deck.slides[0]!.elements.find((el) => el.id === id)?.transform.offset

  const px = (emu: number) => emu / EMU_PER_PX_96

  it('commits a moved and resized box, undoes it and keeps it through a save', async () => {
    const { id, box } = target()
    const moved = { x: box.x + 96 * EMU_PER_PX_96, y: box.y + 48 * EMU_PER_PX_96 }
    const size = { cx: box.cx - 10 * EMU_PER_PX_96, cy: box.cy + 20 * EMU_PER_PX_96 }
    const slide = await api.editTransform({
      slideIndex: 0,
      sourceId: id,
      xPx: px(moved.x),
      yPx: px(moved.y),
      wPx: px(size.cx),
      hPx: px(size.cy),
      rotationDeg: 0,
      fitWidthPx,
    })
    expect(slide).not.toBeNull()
    expect(boxOf(session().opened, id)).toMatchObject({ ...moved, ...size })
    expect(await api.isDirty()).toBe(true)

    await api.undo()
    expect(boxOf(session().opened, id)).toMatchObject(box)
    expect(await api.isDirty()).toBe(false)
    await api.redo()

    const saved = await reopened()
    const shape = saved.deck.slides[0]!.elements.find(
      (el) => el.transform.offset.x === moved.x && el.transform.offset.y === moved.y,
    )
    expect(shape?.transform.offset).toMatchObject(size)
  })

  it('takes a previewed drag as one undo step, and Escape leaves no trace of it', async () => {
    const { id, box } = target()
    const frame = (dx: number, preview: boolean) =>
      api.editTransform({
        slideIndex: 0,
        sourceId: id,
        xPx: px(box.x) + dx,
        yPx: px(box.y),
        wPx: px(box.cx),
        hPx: px(box.cy),
        rotationDeg: 0,
        fitWidthPx,
        ...(preview ? { preview: true } : {}),
      })
    await frame(10, true)
    await frame(20, true)
    await frame(30, false)
    expect(session().undoStack).toHaveLength(1)
    expect(boxOf(session().opened, id)!.x).toBe(box.x + 30 * EMU_PER_PX_96)
    await api.undo()
    expect(boxOf(session().opened, id)).toMatchObject(box)

    await frame(40, true)
    await frame(50, true)
    expect(await api.cancelTransformPreview({ slideIndex: 0 })).not.toBeNull()
    expect(boxOf(session().opened, id)).toMatchObject(box)
    expect(session().undoStack).toHaveLength(0)
    // the redo step of the first drag is back, as before the cancelled gesture
    expect(session().redoStack).toHaveLength(1)
  })

  it('moves a multi-selection as one undo step', async () => {
    const els = session()
      .opened.deck.slides[0]!.elements.filter((el) => el.type !== 'group')
      .slice(0, 2)
    expect(els).toHaveLength(2)
    const before = els.map((el) => ({ ...el.transform.offset }))
    const items = els.map((el) => ({
      sourceId: el.id,
      xPx: px(el.transform.offset.x) + 5,
      yPx: px(el.transform.offset.y) + 5,
      wPx: px(el.transform.offset.cx),
      hPx: px(el.transform.offset.cy),
      rotationDeg: 0,
    }))
    expect(await api.editTransformMulti({ slideIndex: 0, fitWidthPx, items })).not.toBeNull()
    expect(await api.batchEditTransform({ slideIndex: 0, fitWidthPx, items })).not.toBeNull()
    expect(session().undoStack).toHaveLength(2)
    await api.undo()
    await api.undo()
    expect(els.map((el) => boxOf(session().opened, el.id))).toEqual(
      before.map((box) => expect.objectContaining(box)),
    )
  })

  it('refuses a box for an element that is not on the slide', async () => {
    expect(
      await api.editTransform({
        slideIndex: 0,
        sourceId: 'missing',
        xPx: 0,
        yPx: 0,
        wPx: 10,
        hPx: 10,
        rotationDeg: 0,
        fitWidthPx,
        preview: true,
      }),
    ).toBeNull()
    expect(session().undoStack).toHaveLength(0)
    expect(session().transformPreview).toBeFalsy()
  })
})
