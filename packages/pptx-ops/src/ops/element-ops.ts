/**
 * Element-family ops: geometry (transform/flip/connectors/reorder/grouping)
 * and element-level appearance (crop/opacity/geometry preset/anchor/link/
 * image fill). All coordinates are document-space EMU — px→EMU conversion is
 * surface translation and stays in the IPC shims.
 */
import {
  isConnectorXml,
  editGroupChildTransform,
  editPictureSrcRect,
  elementSpid,
  findGroupChild,
  groupElements,
  reorderElement,
  resizeTable,
  setElementConnection,
  setElementImageFill,
  setElementLink,
  setElementTextAnchor,
  setElementTextBodyProps,
  type TextBodyPropsPatch,
  setElementEffects,
  setElementHidden,
  setElementName,
  materializeSlide,
  type EffectsPatch,
  setElementRedaction,
  setPictureOpacity,
  setShapePresetGeometry,
  setGroupChildShapePresetGeometry,
  setShapeAdjustValues,
  setShapeCustomGeometry,
  setGroupChildShapeCustomGeometry,
  type CustGeomPath,
  setGroupChildShapeAdjustValues,
  ungroupElement,
  updateConnectorsForMoved,
  type EmuRect,
  type ReorderDirection,
  type Slide,
  type SlideElement,
} from '@seuoffice/pptx-engine'
import {
  coerceBytes,
  dataUrlExt,
  GuidedError,
  matchesElementRef,
  register,
  requireLinkTarget,
  resolveElement,
  resolveGroup,
  resolveGroupChildId,
  resolveSlide,
  type Op,
  type OpRecord,
} from './registry'

import { call } from '../engine'

function plan<T = void>(op: Op, group?: unknown): T {
  const result = call<string | T>('elementPlan', [op, group])
  if (typeof result === 'string') throw new GuidedError(result)
  return result
}

type Placement = { box: EmuRect; rot: number; rotDeg: number }

// ── setTransform ────────────────────────────────────────────────────────
// Top-level: tables optionally redistribute their grid to the new frame
// (legacy parity: the single-element edit path resizes the grid, the batch
// path historically did not — resizeTableGrid keeps both behaviors intact).
// Group children take either a child-space EMU `box` (interactive drags — the
// shim owns that px translation) or a document-space `absBox` converted here
// at apply time (edit scripts — see the comment in apply).
register({
  name: 'setTransform',
  validate(op, ctx) {
    plan(op)
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      resolveGroup(op, index, slide.elements)
      return
    }
    resolveElement(ctx, op, { allowPart: true })
  },
  apply(op, ctx): OpRecord {
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      const groupId = resolveGroup(op, index, slide.elements)
      const id = resolveGroupChildId(slide, groupId, String(op.target?.el ?? ''))
      // absBox = document-space EMU, converted into the child coordinate system HERE,
      // against the group's live state — earlier ops in the same transaction may have
      // moved/resized the group, and a pre-transaction conversion would double-shift
      // the child. (`box` stays for callers that already speak child space, e.g. the
      // interactive drag shim.)
      let group
      if (op.absBox !== undefined) {
        const found = findGroupChild(slide, groupId, id)
        if (!found) {
          throw new GuidedError(`op "setTransform": no child "${id}" in group "${groupId}".`)
        }
        group = { childOffset: found.grp.childOffset, offset: found.grp.transform.offset }
      }
      const { box, rotDeg } = plan<Placement>(op, group)
      if (!editGroupChildTransform(slide, groupId, id, box, rotDeg)) {
        throw new GuidedError(
          `op "setTransform": the child slice for "${id}" could not be located inside group "${groupId}".`,
        )
      }
      return { op, after: { ...box, rotDeg } }
    }
    const { box, rot, rotDeg } = plan<Placement>(op)
    const { slide, el } = resolveElement(ctx, op, { allowPart: true })
    const before = { ...el.transform.offset, rot: el.transform.rot }
    const isTable = el.type === 'table' && op.resizeTableGrid === true
    if (isTable) resizeTable(slide, el.id, box.cx, box.cy)
    el.transform = {
      ...el.transform,
      offset: {
        x: box.x,
        y: box.y,
        // resizeTable synced cx/cy to the redistributed sums
        cx: isTable ? el.transform.offset.cx : box.cx,
        cy: isTable ? el.transform.offset.cy : box.cy,
      },
      rot,
    }
    el.dirtyTransform = true
    updateConnectorsForMoved(slide, [el.id])
    return { op, before, after: { ...box, rotDeg } }
  },
})

// ── setConnectorEndpoints ───────────────────────────────────────────────
// Box+flip re-derived from the two endpoints; attach/detach writes
// a:stCxn/a:endCxn so the connector follows later shape moves.
register({
  name: 'setConnectorEndpoints',
  validate(op, ctx) {
    const { el } = resolveElement(ctx, op)
    // No engine-side type gate: applied to a plain shape this would silently
    // rewrite its box
    if (!isConnectorXml(el.anchor.originalXml)) {
      throw new GuidedError(`op "setConnectorEndpoints": element "${el.id}" is not a connector.`)
    }
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    const p1 = op.p1 as { x: number; y: number }
    const p2 = op.p2 as { x: number; y: number }
    // Resolve anchors before any mutation: per_op isolation does not roll back
    // a failed apply, so a late throw would leave the connector moved
    const start = toRef(
      slide,
      'start',
      op.start as { targetId: string; idx: number } | null | undefined,
    )
    const end = toRef(slide, 'end', op.end as { targetId: string; idx: number } | null | undefined)
    const before = { ...el.transform.offset }
    el.transform = { ...el.transform, ...plan<typeof el.transform>(op) }
    el.dirtyTransform = true
    setElementConnection(slide, el.id, { start, end })
    return { op, before, after: { p1, p2 } }
  },
})

// A bad targetId must not silently detach the end (null detaches explicitly)
function toRef(
  slide: Slide,
  which: 'start' | 'end',
  v: { targetId: string; idx: number } | null | undefined,
): { id: number; idx: number } | null | undefined {
  if (v === undefined) return undefined
  if (v === null) return null
  const target = slide.elements.find((x) => matchesElementRef(x, v.targetId))
  const spid = target ? elementSpid(target) : null
  if (spid == null) {
    throw new GuidedError(
      `op "setConnectorEndpoints": ${which}.targetId "${v.targetId}" does not resolve on this slide (null detaches explicitly).`,
    )
  }
  return { id: spid, idx: v.idx }
}

// ── flipElements ────────────────────────────────────────────────────────
register({
  name: 'flipElements',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index, slide } = resolveSlide(ctx, op)
    const ids = (op.els as unknown[]).map(String)
    const groupId = op.group ? resolveGroup(op, index, slide.elements) : undefined
    // Any element with an a:xfrm can flip (picture/shape/text/group) — a
    // text/shape filter would silently drop pictures
    const targets = ids
      .map((id) =>
        groupId
          ? findGroupChild(slide, groupId, resolveGroupChildId(slide, groupId, id))?.child
          : slide.elements.find((x) => matchesElementRef(x, id)),
      )
      .filter((el): el is SlideElement => !!el && !!el.transform)
    if (targets.length === 0) {
      throw new GuidedError(
        `op "flipElements": none of [${ids.join(', ')}] are flippable on slide ${index}.`,
      )
    }
    for (const el of targets) {
      const t = el.transform
      if (op.axis === 'h') t.flipH = !t.flipH
      else t.flipV = !t.flipV
      el.dirtyTransform = true
    }
    updateConnectorsForMoved(
      slide,
      targets.map((el) => el.id),
    )
    return { op, after: { flipped: targets.length } }
  },
})

// ── setPictureSrcRect ───────────────────────────────────────────────────
// Crop confirm may also shrink the element frame to the crop frame — one op,
// so a single undo restores frame and crop together.
register({
  name: 'setPictureSrcRect',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    const { rect, box } = plan<{
      rect: { l: number; t: number; r: number; b: number } | null
      box: EmuRect | null
    }>(op)
    if (!editPictureSrcRect(slide, el.id, rect)) {
      throw new GuidedError(
        `op "setPictureSrcRect": element "${el.id}" is not a croppable picture.`,
      )
    }
    if (box) {
      el.transform = { ...el.transform, offset: box }
      el.dirtyTransform = true
      updateConnectorsForMoved(slide, [el.id])
    }
    return { op, after: op.srcRect }
  },
})

// ── setRedaction ───────────────────────────────────────────────────────
// Not guarded: this is how a mark is created, so refusing it would leave the
// reader no way to withhold anything. The write guard blocks the ops that
// *damage* a mark, not this one.
register({
  name: 'setRedaction',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    const label = (op.label as string | null) ?? null
    if (!setElementRedaction(slide, el.id, label)) {
      throw new GuidedError(
        `op "setRedaction": element "${el.id}" is not a picture, or it already has that state. ` +
          `Text is withheld through the text-editing surface, which marks runs rather than the element.`,
      )
    }
    return { op, after: label }
  },
})

// ── setPictureOpacity ───────────────────────────────────────────────────
register({
  name: 'setPictureOpacity',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    if (!setPictureOpacity(slide, el.id, op.opacity as number)) {
      throw new GuidedError(`op "setPictureOpacity": element "${el.id}" is not a picture.`)
    }
    return { op, after: op.opacity }
  },
})

// ── reorderElement ──────────────────────────────────────────────────────
register({
  name: 'reorderElement',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    if (!reorderElement(slide, el.id, op.dir as ReorderDirection)) {
      throw new GuidedError(`op "reorderElement": element "${el.id}" is already at that extreme.`)
    }
    return { op, after: op.dir }
  },
})

// ── groupElements / ungroupElement ──────────────────────────────────────
register({
  name: 'groupElements',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    const r = groupElements(ctx.opened, index, (op.els as unknown[]).map(String))
    if (!r) {
      throw new GuidedError(
        `op "groupElements": the elements could not be grouped (check the ids exist and are groupable).`,
      )
    }
    return { op, created: [r.groupId] }
  },
})

register({
  name: 'ungroupElement',
  validate(op, ctx) {
    resolveElement(ctx, op, { types: ['group'] })
  },
  apply(op, ctx): OpRecord {
    const { index, el } = resolveElement(ctx, op, { types: ['group'] })
    if (!ungroupElement(ctx.opened, index, el.id)) {
      throw new GuidedError(`op "ungroupElement": group "${el.id}" could not be dissolved.`)
    }
    return { op, before: { group: el.id } }
  },
})

// ── setShapeGeometry / setTextAnchor / setLink ──────────────────────────
register({
  name: 'setShapeGeometry',
  validate(op, ctx) {
    plan(op)
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      resolveGroup(op, index, slide.elements)
      return
    }
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      const groupId = resolveGroup(op, index, slide.elements)
      const id = resolveGroupChildId(slide, groupId, String(op.target?.el ?? ''))
      if (!setGroupChildShapePresetGeometry(slide, groupId, id, String(op.prst))) {
        throw new GuidedError(
          `op "setShapeGeometry": no child "${id}" in group "${groupId}", or it has no preset geometry.`,
        )
      }
      return { op, after: op.prst }
    }
    const { slide, el } = resolveElement(ctx, op)
    if (!setShapePresetGeometry(slide, el.id, String(op.prst))) {
      throw new GuidedError(`op "setShapeGeometry": element "${el.id}" has no preset geometry.`)
    }
    return { op, after: op.prst }
  },
})

register({
  name: 'setShapeAdjust',
  validate(op, ctx) {
    plan(op)
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      resolveGroup(op, index, slide.elements)
      return
    }
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const adjust = op.adjust as Record<string, number>
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      const groupId = resolveGroup(op, index, slide.elements)
      const id = resolveGroupChildId(slide, groupId, String(op.target?.el ?? ''))
      if (!setGroupChildShapeAdjustValues(slide, groupId, id, adjust)) {
        throw new GuidedError(
          `op "setShapeAdjust": no child "${id}" in group "${groupId}", or it has no preset geometry.`,
        )
      }
      return { op, after: adjust }
    }
    const { slide, el } = resolveElement(ctx, op)
    if (!setShapeAdjustValues(slide, el.id, adjust)) {
      throw new GuidedError(`op "setShapeAdjust": element "${el.id}" has no preset geometry.`)
    }
    return { op, after: adjust }
  },
})

register({
  name: 'setShapeCustomGeometry',
  validate(op, ctx) {
    plan(op)
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      resolveGroup(op, index, slide.elements)
      return
    }
    resolveElement(ctx, op, { types: ['text', 'shape'] })
  },
  apply(op, ctx): OpRecord {
    const path = op.path as CustGeomPath
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      const groupId = resolveGroup(op, index, slide.elements)
      const id = resolveGroupChildId(slide, groupId, String(op.target?.el ?? ''))
      if (!setGroupChildShapeCustomGeometry(slide, groupId, id, path)) {
        throw new GuidedError(
          `op "setShapeCustomGeometry": no shape child "${id}" in group "${groupId}".`,
        )
      }
      return { op, after: path }
    }
    const { slide, el } = resolveElement(ctx, op, { types: ['text', 'shape'] })
    if (!setShapeCustomGeometry(slide, el.id, path)) {
      throw new GuidedError(`op "setShapeCustomGeometry": element "${el.id}" has no geometry.`)
    }
    return { op, after: path }
  },
})

register({
  name: 'setTextAnchor',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    if (!setElementTextAnchor(slide, el.id, op.anchor as 'top' | 'middle' | 'bottom')) {
      throw new GuidedError(`op "setTextAnchor": element "${el.id}" has no text body.`)
    }
    return { op, after: op.anchor }
  },
})

register({
  name: 'setTextBodyProps',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    if (!setElementTextBodyProps(slide, el.id, op.props as TextBodyPropsPatch)) {
      throw new GuidedError(`op "setTextBodyProps": element "${el.id}" has no text body.`)
    }
    return { op, after: op.props }
  },
})

register({
  name: 'setEffects',
  validate(op, ctx) {
    resolveElement(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    if (!setElementEffects(slide, el.id, op.effects as EffectsPatch)) {
      throw new GuidedError(`op "setEffects": element "${el.id}" does not support effects.`)
    }
    return { op, after: op.effects }
  },
})

register({
  name: 'setLink',
  validate(op, ctx) {
    requireLinkTarget('setLink', op.link)
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index, el } = resolveElement(ctx, op)
    if (
      !setElementLink(ctx.opened, index, el.id, op.link as Parameters<typeof setElementLink>[3])
    ) {
      throw new GuidedError(`op "setLink": element "${el.id}" does not accept links.`)
    }
    return { op, after: op.link }
  },
})

// ── setImageFill ────────────────────────────────────────────────────────
// One target per op; the record's after.mediaPath lets the shim reuse the
// landed media part across a multi-target selection (one part, many rels).
register({
  name: 'setImageFill',
  validate(op, ctx) {
    const source = op.source as { bytes?: unknown; ext?: unknown; mediaPath?: unknown } | undefined
    if (!source || (!source.bytes && !source.mediaPath)) {
      throw new GuidedError(
        'op "setImageFill" needs "source": {bytes, ext} or {mediaPath} of an already-landed image.',
      )
    }
    if (source.bytes != null) {
      if (typeof source.ext !== 'string' || !source.ext) {
        const hint = dataUrlExt(source.bytes)
        if (hint) source.ext = hint
      }
      source.bytes = coerceBytes(source.bytes, 'setImageFill', 'source.bytes')
      if (typeof source.ext !== 'string' || !source.ext) {
        throw new GuidedError('op "setImageFill" needs "source.ext": the image extension.')
      }
    }
    if (op.group) {
      const { index, slide } = resolveSlide(ctx, op)
      resolveGroup(op, index, slide.elements)
      return
    }
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index, slide } = resolveSlide(ctx, op)
    const groupId = op.group ? resolveGroup(op, index, slide.elements) : undefined
    const rawId = String(op.target?.el ?? '')
    // Non-group refs may be durable too — the engine matches parse-time ids only
    const id = groupId ? resolveGroupChildId(slide, groupId, rawId) : resolveElement(ctx, op).el.id
    const used = setElementImageFill(
      ctx.opened,
      slide,
      id,
      op.source as Parameters<typeof setElementImageFill>[3],
      { tile: op.tile === true, ...(groupId ? { groupId } : {}) },
    )
    if (!used) {
      throw new GuidedError(`op "setImageFill": element "${id}" does not support a picture fill.`)
    }
    return { op, after: { mediaPath: used } }
  },
})

// ── Selection Pane: show/hide and rename (the element's own <p:cNvPr>) ──
register({
  name: 'setElementHidden',
  validate(op, ctx) {
    plan(op)
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index, slide, el } = resolveElement(ctx, op)
    if (!setElementHidden(slide, el.id, op.hidden === true)) {
      throw new GuidedError(`op "setElementHidden": element "${el.id}" has no shape properties.`)
    }
    // A hidden element parses as a silent passthrough: reparse so the model matches
    materializeSlide(ctx.opened, index)
    return { op, after: { hidden: op.hidden } }
  },
})

register({
  name: 'renameElement',
  validate(op, ctx) {
    plan(op)
    resolveElement(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { slide, el } = resolveElement(ctx, op)
    const before = el.name
    if (!setElementName(slide, el.id, String(op.name))) {
      throw new GuidedError(`op "renameElement": element "${el.id}" has no shape properties.`)
    }
    return { op, before: { name: before }, after: { name: op.name } }
  },
})
