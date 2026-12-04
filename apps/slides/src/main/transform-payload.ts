// Viewport pixels to the deck's EMU for the transform handlers. The desktop's main process
// (slides-main.ts) and the web page's bridge (web/deck-edits.ts) build the same setTransform ops.
import { findGroupChild } from '@seuoffice/pptx-engine'
import { resolveGroupChildId } from '@seuoffice/pptx-ops'
import { EMU_PER_PX_96 } from '@seuoffice/pptx-render'
import type { EditTransformOp } from '../shared/ipc'
import type { Session } from './session-state'

/** EMU for a length in viewport pixels, the deck drawn `fitWidthPx` wide */
export function pxToEmu(session: Session, fitWidthPx: number): (px: number) => number {
  const baseWidthPx = session.opened.deck.size.cx / EMU_PER_PX_96
  const scale = fitWidthPx / baseWidthPx
  return (px: number) => Math.round((px / scale) * EMU_PER_PX_96)
}

/**
 * px→EMU (inverting the viewport scale) for one setTransform. In-group editing: the
 * pixel box is in group-local coords (with ext/chExt scaling baked in); divide out
 * the group scale first, then convert back to the child EMU coordinate system.
 * Null when the slide or the group child is gone.
 */
export function transformPayload(
  session: Session,
  slideIndex: number,
  fitWidthPx: number,
  item: Omit<EditTransformOp, 'slideIndex' | 'fitWidthPx' | 'preview'>,
) {
  const slide = session.opened.deck.slides[slideIndex]
  if (!slide) return null
  const childId = item.groupId
    ? resolveGroupChildId(slide, item.groupId, item.sourceId)
    : item.sourceId
  const grpChild = item.groupId ? findGroupChild(slide, item.groupId, childId) : null
  if (item.groupId && !grpChild) return null
  const toEmu = pxToEmu(session, fitWidthPx)
  let box: { x: number; y: number; cx: number; cy: number }
  if (grpChild) {
    const ch = grpChild.grp.childOffset
    const chX = ch?.x ?? grpChild.grp.transform.offset.x
    const chY = ch?.y ?? grpChild.grp.transform.offset.y
    const gExt = grpChild.grp.transform.offset
    const gsx = ch?.cx ? gExt.cx / ch.cx : 1
    const gsy = ch?.cy ? gExt.cy / ch.cy : 1
    box = {
      x: toEmu(item.xPx / gsx) + chX,
      y: toEmu(item.yPx / gsy) + chY,
      cx: toEmu(item.wPx / gsx),
      cy: toEmu(item.hPx / gsy),
    }
  } else {
    box = { x: toEmu(item.xPx), y: toEmu(item.yPx), cx: toEmu(item.wPx), cy: toEmu(item.hPx) }
  }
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
