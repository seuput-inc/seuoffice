// Viewport pixels to the deck's EMU for the transform handlers. The desktop's main process
// (slides-main.ts) and the web page's bridge (web/deck-edits.ts) build the same setTransform ops.
import { findGroupChild } from '@seuoffice/pptx-engine'
import { resolveGroupChildId } from '@seuoffice/pptx-ops'
import { EMU_PER_PX_96 } from '@seuoffice/pptx-render'
import type { BatchEditTransformOp, EditTransformOp } from '../shared/ipc'
import type { Session } from './session-state'

/** A number a box can hold: not NaN, Infinity or -Infinity */
const finite = (...values: number[]): boolean => values.every((v) => Number.isFinite(v))

/** A scale that maps lengths both ways: finite and above zero */
const usableScale = (scale: number): boolean => Number.isFinite(scale) && scale > 0

/**
 * EMU for a length in viewport pixels, the deck drawn `fitWidthPx` wide. Null when that width
 * or the deck's gives no usable scale.
 */
export function pxToEmu(session: Session, fitWidthPx: number): ((px: number) => number) | null {
  const baseWidthPx = session.opened.deck.size.cx / EMU_PER_PX_96
  const scale = fitWidthPx / baseWidthPx
  if (!usableScale(scale)) return null
  return (px: number) => Math.round((px / scale) * EMU_PER_PX_96)
}

/** Whether a pixel box and its turn are all numbers a box can hold */
export function finiteBox(item: {
  xPx: number
  yPx: number
  wPx: number
  hPx: number
  rotationDeg: number
}): boolean {
  return finite(item.xPx, item.yPx, item.wPx, item.hPx, item.rotationDeg)
}

/**
 * px→EMU (inverting the viewport scale) for one setTransform. In-group editing: the
 * pixel box is in group-local coords (with ext/chExt scaling baked in); divide out
 * the group scale first, then convert back to the child EMU coordinate system.
 * Null when the slide or the group child is gone, or a coordinate, a size, the turn or a scale
 * is not a finite number (NaN or an infinity would reach the file as an invalid box).
 */
export function transformPayload(
  session: Session,
  slideIndex: number,
  fitWidthPx: number,
  item: Omit<EditTransformOp, 'slideIndex' | 'fitWidthPx' | 'preview'>,
) {
  const slide = session.opened.deck.slides[slideIndex]
  if (!slide || !finiteBox(item)) return null
  const toEmu = pxToEmu(session, fitWidthPx)
  if (!toEmu) return null
  const childId = item.groupId
    ? resolveGroupChildId(slide, item.groupId, item.sourceId)
    : item.sourceId
  const grpChild = item.groupId ? findGroupChild(slide, item.groupId, childId) : null
  if (item.groupId && !grpChild) return null
  let box: { x: number; y: number; cx: number; cy: number }
  if (grpChild) {
    const ch = grpChild.grp.childOffset
    const chX = ch?.x ?? grpChild.grp.transform.offset.x
    const chY = ch?.y ?? grpChild.grp.transform.offset.y
    const gExt = grpChild.grp.transform.offset
    const gsx = ch?.cx ? gExt.cx / ch.cx : 1
    const gsy = ch?.cy ? gExt.cy / ch.cy : 1
    if (!usableScale(gsx) || !usableScale(gsy) || !finite(chX, chY)) return null
    box = {
      x: toEmu(item.xPx / gsx) + chX,
      y: toEmu(item.yPx / gsy) + chY,
      cx: toEmu(item.wPx / gsx),
      cy: toEmu(item.hPx / gsy),
    }
  } else {
    box = { x: toEmu(item.xPx), y: toEmu(item.yPx), cx: toEmu(item.wPx), cy: toEmu(item.hPx) }
  }
  if (!finite(box.x, box.y, box.cx, box.cy)) return null
  return {
    op: 'setTransform' as const,
    target: { slide: slideIndex, el: item.sourceId },
    box,
    rotDeg: item.rotationDeg,
    // Tables redistribute gridCol widths / tr heights so the file matches the frame
    ...(item.groupId ? { group: item.groupId } : { resizeTableGrid: true }),
  }
}

export type TransformPayload = NonNullable<ReturnType<typeof transformPayload>>

/**
 * The setTransform ops of a batch position update (align, distribute): positions only, no table
 * grid redistribution (the batch path never did). Null when any box is not finite or the width
 * gives no usable scale.
 */
export function batchTransformOps(session: Session, op: BatchEditTransformOp) {
  const toEmu = pxToEmu(session, op.fitWidthPx)
  if (!toEmu || !op.items.every(finiteBox)) return null
  return op.items.map((item) => ({
    op: 'setTransform' as const,
    target: { slide: op.slideIndex, el: item.sourceId },
    box: { x: toEmu(item.xPx), y: toEmu(item.yPx), cx: toEmu(item.wPx), cy: toEmu(item.hPx) },
    rotDeg: item.rotationDeg,
  }))
}
