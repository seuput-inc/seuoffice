// @vitest-environment node
/**
 * The transform handlers' shared px-to-EMU conversion (src/main/transform-payload.ts), the one
 * the desktop's main process and the web page both build setTransform ops with: a box that is
 * not made of finite numbers, or a width that gives no usable scale, makes no op.
 */
import { describe, expect, it } from 'vitest'
import { EMU_PER_PX_96 } from '@seuoffice/pptx-render'
import type { Session } from '../src/main/session-state'
import { batchTransformOps, pxToEmu, transformPayload } from '../src/main/transform-payload'

/** A deck 960 px wide at 96 dpi with one empty slide: enough for the conversion */
function sessionOf(cx = 960 * EMU_PER_PX_96): Session {
  return {
    opened: { deck: { size: { cx, cy: cx / 2 }, slides: [{ elements: [] }] } },
  } as unknown as Session
}

const item = { sourceId: 'e1', xPx: 10, yPx: 20, wPx: 30, hPx: 40, rotationDeg: 15 }

describe('transformPayload', () => {
  it('converts a box drawn at half size to the deck EMU', () => {
    expect(transformPayload(sessionOf(), 0, 480, item)).toEqual({
      op: 'setTransform',
      target: { slide: 0, el: 'e1' },
      box: {
        x: 20 * EMU_PER_PX_96,
        y: 40 * EMU_PER_PX_96,
        cx: 60 * EMU_PER_PX_96,
        cy: 80 * EMU_PER_PX_96,
      },
      rotDeg: 15,
      resizeTableGrid: true,
    })
  })

  it.each([NaN, Infinity, -Infinity])('refuses %s in a coordinate, a size or the turn', (bad) => {
    for (const key of ['xPx', 'yPx', 'wPx', 'hPx', 'rotationDeg'] as const)
      expect(transformPayload(sessionOf(), 0, 480, { ...item, [key]: bad })).toBeNull()
  })

  it.each([NaN, Infinity, -Infinity, 0, -480])('refuses a viewport %s px wide', (width) => {
    expect(transformPayload(sessionOf(), 0, width, item)).toBeNull()
    expect(pxToEmu(sessionOf(), width)).toBeNull()
  })

  it('refuses a deck whose width gives no scale', () => {
    expect(transformPayload(sessionOf(0), 0, 480, item)).toBeNull()
    expect(transformPayload(sessionOf(NaN), 0, 480, item)).toBeNull()
  })

  it('refuses a slide that is not there', () => {
    expect(transformPayload(sessionOf(), 3, 480, item)).toBeNull()
  })
})

describe('batchTransformOps', () => {
  it('converts every item, without redistributing table grids', () => {
    const ops = batchTransformOps(sessionOf(), { slideIndex: 0, fitWidthPx: 960, items: [item] })
    expect(ops).toEqual([
      {
        op: 'setTransform',
        target: { slide: 0, el: 'e1' },
        box: {
          x: 10 * EMU_PER_PX_96,
          y: 20 * EMU_PER_PX_96,
          cx: 30 * EMU_PER_PX_96,
          cy: 40 * EMU_PER_PX_96,
        },
        rotDeg: 15,
      },
    ])
  })

  it('refuses the whole batch when one item or the width is not finite', () => {
    const items = [item, { ...item, sourceId: 'e2', yPx: NaN }]
    expect(batchTransformOps(sessionOf(), { slideIndex: 0, fitWidthPx: 960, items })).toBeNull()
    expect(
      batchTransformOps(sessionOf(), { slideIndex: 0, fitWidthPx: Infinity, items: [item] }),
    ).toBeNull()
  })
})
