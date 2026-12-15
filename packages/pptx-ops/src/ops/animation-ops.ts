/**
 * Per-item animation ops. The engine models a slide's timeline as an ordered
 * SlideAnimation[] (spid-addressed); these ops address elements by id and edit
 * one item at a time, so an agent can add, drop or reorder a single effect
 * without re-sending the whole list.
 */
import {
  animClassOf,
  elementDurableId,
  elementSpid,
  getSlideAnimations,
  setSlideAnimations,
  type AnimClass,
  type AnimDirection,
  type AnimEffectKind,
  type AnimTrigger,
  type Slide,
  type SlideAnimation,
  type SlideElement,
} from '@seuoffice/pptx-engine'
import { call } from '../engine'
import {
  GuidedError,
  register,
  resolveElement,
  resolveSlide,
  type Op,
  type OpRecord,
  type OpContext,
} from './registry'

export interface AnimationEntry {
  /** 0-based position in the slide's timeline */
  seq: number
  /** element id (durable when the shape has one), null when the target shape is gone */
  el: string | null
  spid: number
  effect: AnimEffectKind
  kind: AnimClass
  trigger: AnimTrigger
  durationMs: number
  delayMs: number
  direction?: AnimDirection
  paragraph?: number
  motionPath?: string
  /** the file's effect has no modeled writer: `effect` is the closest approximation, the bytes are kept verbatim */
  custom?: true
  /** presetID/presetClass/presetSubtype of such a kept-verbatim effect */
  preset?: { id: number; cls: string; sub: number }
}

function elementBySpid(elements: SlideElement[], spid: number): SlideElement | undefined {
  for (const el of elements) {
    if (elementSpid(el) === spid) return el
    if (el.type === 'group') {
      const hit = elementBySpid(el.children, spid)
      if (hit) return hit
    }
  }
  return undefined
}

/** The slide's timeline flattened for read surfaces (CLI `slides read`, AI context). */
export function listSlideAnimations(slide: Slide): AnimationEntry[] {
  return getSlideAnimations(slide).map((a, seq) => {
    const el = elementBySpid(slide.elements, a.spid)
    return {
      seq,
      el: el ? (elementDurableId(el) ?? el.id) : null,
      spid: a.spid,
      effect: a.effect,
      kind: animClassOf(a.effect),
      trigger: a.trigger,
      durationMs: a.durationMs,
      delayMs: a.delayMs,
      ...(a.direction ? { direction: a.direction } : {}),
      ...(a.paragraph != null ? { paragraph: a.paragraph } : {}),
      ...(a.motionPath ? { motionPath: a.motionPath } : {}),
      ...(a.preset ? { preset: a.preset } : {}),
      ...(a.presetXml ? { custom: true as const } : {}),
    }
  })
}

interface TimelineChange {
  items?: SlideAnimation[]
  before?: SlideAnimation
  after?: { seq?: number; count: number; removed?: number }
}

function timeline(op: Op, el?: SlideElement, current?: SlideAnimation[]): TimelineChange {
  const element = el && {
    id: el.id,
    type: el.type,
    spid: elementSpid(el),
    mediaKind: el.type === 'picture' ? el.media?.kind : undefined,
  }
  const result = call<string | TimelineChange>('timeline', [op, element, current])
  if (typeof result === 'string') throw new GuidedError(result)
  return result
}

function resolveTimeline(op: Op, ctx: OpContext): { slide: Slide; el?: SlideElement } {
  return op.op === 'addAnimation' || (op.op === 'removeAnimation' && op.seq === undefined)
    ? resolveElement(ctx, op)
    : resolveSlide(ctx, op)
}

for (const name of ['addAnimation', 'removeAnimation', 'reorderAnimation']) {
  register({
    name,
    validate(op, ctx) {
      // Invalid remove positions are reported before resolving the slide.
      if (name === 'removeAnimation') timeline(op)
      const { el } = resolveTimeline(op, ctx)
      if (name !== 'removeAnimation') timeline(op, el)
    },
    apply(op, ctx): OpRecord {
      const { slide, el } = resolveTimeline(op, ctx)
      const { items, ...record } = timeline(op, el, getSlideAnimations(slide))
      if (items) setSlideAnimations(slide, items)
      return { op, ...record }
    },
  })
}
