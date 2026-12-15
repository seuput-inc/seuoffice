import { call } from '../engine'
import {
  notesPathForSlide,
  type OpenedPptx,
  type Slide,
  type SlideElement,
} from '@seuoffice/pptx-engine'
import {
  GuidedError,
  matchesElementRef,
  resolveGroupChildId,
  resolveSlide,
  type Op,
  type OpContext,
} from './registry'

/**
 * Keep an agent's ops off text a person hid from AI.
 *
 * An agent reads a hidden run as its `{{label}}` and never sees the words, so an op that
 * writes into the element holding it (or drops the element, or the page) can only destroy
 * words it was never shown. The slide editor's own AI guard refuses the same ops
 * (apps/slides `redact-guard.ts`); this is that guard for the command line and the MCP
 * tools, run by the executor before each op when the transaction asks for it.
 *
 * `findReplace` is not refused but made blind to the hidden words (see
 * `ReplaceOptions.skipWithheld`): a refusal, or a count, for a search that hits only hidden
 * words would tell the agent that they are there.
 */

export function withheldLabel(el: SlideElement): string | undefined {
  return call('withheldLabel', [el])
}

/** The element an op addresses (a group's child when the op says `group`), or undefined. */
function targetOf(op: Op, slide: Slide): SlideElement | undefined {
  const ref = op.target?.el
  if (typeof ref !== 'string' || !ref) return undefined
  if (typeof op.group === 'string' && op.group) {
    const group = slide.elements.find(
      (x) => x.type === 'group' && matchesElementRef(x, op.group as string),
    )
    if (group?.type !== 'group') return undefined
    const id = resolveGroupChildId(slide, group.id, ref)
    return group.children.find((c) => c.id === id)
  }
  return slide.elements.find((x) => matchesElementRef(x, ref))
}

function check(
  name: string,
  opened: OpenedPptx,
  slide: Slide,
  subject?: SlideElement | SlideElement[],
) {
  const notes = () => {
    const path = notesPathForSlide(opened.archive, slide.path)
    return path ? opened.archive.readText(path) : null
  }
  return call<{ label: string; message: string } | undefined>(
    'guardWithheld',
    [name, subject, notes],
    ['', '', 'notes'],
  )
}

export function guardWithheld(op: Op, ctx: OpContext): void {
  let slide: Slide
  try {
    slide = resolveSlide(ctx, op, { allowPart: true }).slide
  } catch {
    // An op that names no slide fails on its own terms.
    return
  }
  const scope = call<'none' | 'element' | 'slide' | 'notes'>('withholdScope', [op.op])
  if (scope === 'none') return
  const subject =
    scope === 'element' ? targetOf(op, slide) : scope === 'slide' ? slide.elements : undefined
  const refusal = check(op.op, ctx.opened, slide, subject)
  if (refusal) throw new GuidedError(refusal.message)
}

export function slideWithheldLabel(opened: OpenedPptx, slide: Slide): string | undefined {
  return check('deleteSlide', opened, slide, slide.elements)?.label
}
