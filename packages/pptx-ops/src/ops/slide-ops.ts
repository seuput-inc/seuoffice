/**
 * Slide- and deck-level ops: slide lifecycle (add/duplicate/paste/delete/
 * move/layout), backgrounds, transitions/animations/hidden, sections,
 * header-footer, notes/comments, find-replace, and the deck page size.
 * File dialogs, OS clipboard state, and RenderSlide rebuilding stay in the
 * IPC shims. applyTheme's document change (entry surgery) is an op; the
 * whole-deck reparse that refreshes resolved colors afterwards is a derived
 * view rebuild, not an edit, and stays in the shim.
 */
import {
  addPicture,
  addSection,
  addSlideComment,
  applyHeaderFooter,
  applyThemeToArchive,
  commitSaved,
  materializeSlide,
  remapDeckColors,
  reparseDeck,
  deleteSlide,
  deleteSlideComment,
  duplicateSlide,
  insertBlankSlide,
  insertSlideWithLayout,
  autofitGeneratedTextBoxes,
  listSlideLayouts,
  mergeSlideFromSource,
  moveSection,
  moveSlide,
  pasteSlide,
  promoteSlideBackground,
  removeSection,
  renameSection,
  replaceAllInDeck,
  resetSlideBackground,
  resetSlideLayout,
  setSections,
  setSlideAdvanceTime,
  setSlideAnimations,
  setSlideBackground,
  setSlideBackgroundImage,
  setSlideBgGraphicsHidden,
  setSlideHidden,
  setSlideLayout,
  setSlideNotes,
  setSlideSize,
  setSlideTransition,
  type SectionInfo,
  type ThemeSpec,
  type SlideAnimation,
  type SlideTransitionKind,
  type TextElement,
} from '@seuoffice/pptx-engine'
import {
  coerceBytes,
  dataUrlExt,
  GuidedError,
  register,
  requireFinite,
  requireHexColor,
  resolveSlide,
  slideDurableId,
  type Op,
  type OpContext,
  type OpRecord,
} from './registry'

import { call } from '../engine'

function plan<T = void>(op: Op, context?: unknown, method = 'slidePlan'): T {
  const result = call<string | T>(method, [op, context])
  if (typeof result === 'string') throw new GuidedError(result)
  return result
}

// ── slide lifecycle ─────────────────────────────────────────────────────

register({
  name: 'deleteSlide',
  validate(op, ctx) {
    resolveSlide(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    if (!deleteSlide(ctx.opened, index)) {
      throw new GuidedError(`op "deleteSlide": slide ${index} could not be removed.`)
    }
    return { op, before: { index } }
  },
})

register({
  name: 'duplicateSlide',
  validate(op, ctx) {
    resolveSlide(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    const slide = duplicateSlide(ctx.opened, index, { clearText: op.clearText === true })
    if (!slide)
      throw new GuidedError(`op "duplicateSlide": slide ${index} could not be duplicated.`)
    return { op, after: { index: index + 1 } }
  },
})

register({
  name: 'addBlankSlide',
  validate(op, ctx) {
    resolveSlide(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    if (!insertBlankSlide(ctx.opened, index)) {
      throw new GuidedError(
        `op "addBlankSlide": a blank slide could not be inserted after ${index}.`,
      )
    }
    return { op, after: { index: index + 1 } }
  },
})

/** `layout` (gallery name, 0-based index or part path) or the legacy `layoutPath` → layout part path. */
function resolveLayoutPath(op: Op, ctx: OpContext): string {
  return plan<{ path: string }>(op, listSlideLayouts(ctx.opened.archive), 'layoutPath').path
}

// The new slide goes after target.slide (default: the last slide).
register({
  name: 'addSlideWithLayout',
  validate(op, ctx) {
    if (op.target?.slide !== undefined) resolveSlide(ctx, op)
    resolveLayoutPath(op, ctx)
  },
  apply(op, ctx): OpRecord {
    const index =
      op.target?.slide !== undefined
        ? resolveSlide(ctx, op).index
        : ctx.opened.deck.slides.length - 1
    const layoutPath = resolveLayoutPath(op, ctx)
    const slide = insertSlideWithLayout(ctx.opened, index, layoutPath)
    if (!slide) {
      throw new GuidedError(`op "addSlideWithLayout": layout "${layoutPath}" could not be applied.`)
    }
    return {
      op,
      created: [slideDurableId(slide)],
      after: { index: index + 1, layout: layoutPath },
    }
  },
})

// Paste a copied slide after afterIndex (raw legacy semantics — the engine
// clamps; picture mode flattens the copied slide's PNG onto the anchor slide).
// bundle/png come from the app clipboard, owned by the shim.
register({
  name: 'pasteSlide',
  validate(op) {
    // The clipboard owns the bytes. Only the payload type and presence
    // are needed before the actual paste.
    const { bundle, png, mode, afterIndex } = op
    plan({
      op: op.op,
      mode,
      afterIndex,
      bundle: bundle !== null && typeof bundle === 'object' ? {} : null,
      png: typeof png === 'string' ? png.slice(0, 1) : undefined,
    })
  },
  apply(op, ctx): OpRecord {
    const afterIndex = op.afterIndex as number
    if (op.mode === 'picture') {
      const { deck } = ctx.opened
      const anchorIndex = Math.min(Math.max(afterIndex, 0), deck.slides.length - 1)
      const slide = deck.slides[anchorIndex]
      if (!slide) throw new GuidedError('op "pasteSlide": no anchor slide for the bitmap.')
      const el = addPicture(ctx.opened, slide, {
        bytes: new Uint8Array(Buffer.from(String(op.png), 'base64')),
        ext: 'png',
        offset: { x: 0, y: 0, cx: deck.size.cx, cy: deck.size.cy },
      })
      if (!el) throw new GuidedError('op "pasteSlide": the slide bitmap could not be placed.')
      return { op, created: [el.id], after: { index: anchorIndex } }
    }
    const slide = pasteSlide(
      ctx.opened,
      afterIndex,
      op.bundle as Parameters<typeof pasteSlide>[2],
      {
        keepSourceFormatting: op.mode === 'source',
      },
    )
    if (!slide) throw new GuidedError('op "pasteSlide": the copied slide could not be pasted.')
    return { op, after: { index: ctx.opened.deck.slides.indexOf(slide) } }
  },
})

// ── insertSlidePptx ─────────────────────────────────────────────────────
// Lands one generated page: merge an extracted single-slide pptx source into the
// deck, position it, and (for regenerate) drop the page it replaces — one atomic
// action, so the landing pipeline produces OpRecords like every other edit.
// The source payload is main-process data (extractMergeSlideSource); not a model surface.
register({
  name: 'insertSlidePptx',
  validate(op, ctx) {
    plan(op, ctx.opened.deck.slides.length)
  },
  apply(op, ctx): OpRecord {
    const opened = ctx.opened
    const total = opened.deck.slides.length
    const slide = mergeSlideFromSource(
      opened,
      op.source as Parameters<typeof mergeSlideFromSource>[1],
    )
    if (!slide) throw new GuidedError('op "insertSlidePptx": the source page could not be merged.')
    promoteSlideBackground(slide, opened.deck.size)
    autofitGeneratedTextBoxes(slide)
    const at = op.at as number | undefined
    // The merge appends at index=total; move into place, then (replace) drop the displaced old page
    if (at != null && at < total && !moveSlide(opened, total, at)) {
      throw new GuidedError('op "insertSlidePptx": positioning the new page failed.')
    }
    if (op.replace && !deleteSlide(opened, (at as number) + 1)) {
      throw new GuidedError('op "insertSlidePptx": removing the replaced page failed.')
    }
    return { op, created: [slideDurableId(slide)], after: { index: at ?? total } }
  },
})

register({
  name: 'moveSlide',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    if (!moveSlide(ctx.opened, index, op.to as number)) {
      throw new GuidedError(`op "moveSlide": cannot move slide ${index} to ${op.to}.`)
    }
    return { op, before: { index }, after: { index: op.to } }
  },
})

register({
  name: 'setSlideLayout',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    if (op.layout != null || op.layoutPath != null) resolveLayoutPath(op, ctx)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    const layoutPath =
      op.layout != null || op.layoutPath != null ? resolveLayoutPath(op, ctx) : null
    const ok = layoutPath
      ? setSlideLayout(ctx.opened, index, layoutPath)
      : resetSlideLayout(ctx.opened, index)
    if (!ok) {
      throw new GuidedError(
        `op "setSlideLayout": layout ${layoutPath ? `"${layoutPath}"` : '(reset)'} could not be applied to slide ${index}.`,
      )
    }
    return { op, after: layoutPath }
  },
})

register({
  name: 'setSlideSize',
  validate(op) {
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const before = { ...ctx.opened.deck.size }
    if (!setSlideSize(ctx.opened, op.cx as number, op.cy as number)) {
      throw new GuidedError('op "setSlideSize": the deck size could not be changed.')
    }
    return { op, before, after: { cx: op.cx, cy: op.cy } }
  },
})

// ── background ──────────────────────────────────────────────────────────

/**
 * Full-page "backdrop" rectangles: design templates often use a text-free solid
 * rectangle covering the whole page as background; changing only the page
 * background would be hidden behind them — so repaint such rectangles along
 * with the background, or make them transparent when the new background is a
 * picture.
 */
function repaintFullBleedBackdrops(
  ctx: { opened: { deck: { size: { cx: number; cy: number } } } },
  slide: { elements: unknown[] },
  fill:
    | { type: 'solid'; color: string }
    | {
        type: 'gradient'
        stops: Array<{ pos: number; color: string }>
        angle?: number
        path?: 'circle'
      }
    | { type: 'none' },
): void {
  const indexes = call<number[]>('backdropIndexes', [slide.elements, ctx.opened.deck.size])
  for (const i of indexes) {
    const el = slide.elements[i] as TextElement
    el.fill = fill
    el.dirtyFill = true
  }
}

// One slide per op; multi-slide "apply to all" fans out to N ops in one
// transaction. Image backgrounds report the landed media part in
// after.mediaPath so later ops in the same batch reuse it (one part, N rels).
register({
  name: 'setBackground',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    const kind = op.kind
    if (kind === 'solid') {
      requireHexColor(op.color, 'setBackground', 'color')
    } else if (kind === 'gradient') {
      requireHexColor(op.from, 'setBackground', 'from')
      requireHexColor(op.to, 'setBackground', 'to')
      if (op.angleDeg !== undefined) requireFinite(op.angleDeg, 'setBackground', 'angleDeg')
    } else if (kind === 'image') {
      const source = op.source as
        { bytes?: unknown; ext?: unknown; mediaPath?: unknown } | undefined
      if (!source || (!source.bytes && !source.mediaPath)) {
        throw new GuidedError(
          'op "setBackground" image needs "source": {bytes, ext} or {mediaPath}.',
        )
      }
      if (source.bytes != null) {
        if (typeof source.ext !== 'string' || !source.ext) {
          const hint = dataUrlExt(source.bytes)
          if (hint) source.ext = hint
        }
        source.bytes = coerceBytes(source.bytes, 'setBackground', 'source.bytes')
        if (typeof source.ext !== 'string' || !source.ext) {
          throw new GuidedError('op "setBackground" image needs "source.ext".')
        }
      }
    } else if (kind !== 'reset' && kind !== 'graphics') {
      throw new GuidedError('op "setBackground" needs "kind": solid/gradient/image/reset/graphics.')
    }
  },
  apply(op, ctx): OpRecord {
    const { slide } = resolveSlide(ctx, op)
    if (op.kind === 'solid') {
      setSlideBackground(ctx.opened, slide, String(op.color))
      repaintFullBleedBackdrops(ctx, slide, { type: 'solid', color: String(op.color) })
      return { op, after: { kind: 'solid' } }
    }
    if (op.kind === 'gradient') {
      const { gradient, fill } = plan<{
        gradient: Parameters<typeof setSlideBackground>[2]
        fill: Parameters<typeof repaintFullBleedBackdrops>[2]
      }>(op)
      setSlideBackground(ctx.opened, slide, gradient)
      repaintFullBleedBackdrops(ctx, slide, fill)
      return { op, after: { kind: 'gradient' } }
    }
    if (op.kind === 'image') {
      const used = setSlideBackgroundImage(
        ctx.opened,
        slide,
        op.source as Parameters<typeof setSlideBackgroundImage>[2],
        op.tile === true,
      )
      if (!used) throw new GuidedError('op "setBackground": the image could not be landed.')
      repaintFullBleedBackdrops(ctx, slide, { type: 'none' })
      return { op, after: { kind: 'image', mediaPath: used } }
    }
    if (op.kind === 'reset') {
      resetSlideBackground(ctx.opened, slide)
      return { op, after: { kind: 'reset' } }
    }
    setSlideBgGraphicsHidden(ctx.opened, slide, op.hidden === true)
    return { op, after: { kind: 'graphics', hidden: op.hidden === true } }
  },
})

// ── per-slide toggles ───────────────────────────────────────────────────

register({
  name: 'setHidden',
  validate(op, ctx) {
    resolveSlide(ctx, op)
  },
  apply(op, ctx): OpRecord {
    const { slide } = resolveSlide(ctx, op)
    setSlideHidden(slide, op.hidden === true)
    return { op, after: op.hidden === true }
  },
})

register({
  name: 'setTransition',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide } = resolveSlide(ctx, op)
    setSlideTransition(slide, op.kind as SlideTransitionKind)
    return { op, after: op.kind }
  },
})

register({
  name: 'setAdvanceTime',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide } = resolveSlide(ctx, op)
    setSlideAdvanceTime(slide, plan<{ ms: number | null }>(op).ms)
    return { op, after: op.ms }
  },
})

// sourceId → spid mapping happens here (model concern): animations address
// shapes by spid in <p:timing>, but callers speak element ids.
register({
  name: 'setAnimations',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { slide } = resolveSlide(ctx, op)
    const anims = plan<SlideAnimation[]>(op, slide.elements, 'animationItems')
    setSlideAnimations(slide, anims)
    return { op, after: { count: anims.length } }
  },
})

// ── deck-level ──────────────────────────────────────────────────────────

register({
  name: 'findReplace',
  validate(op) {
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { count, changedSlides } = replaceAllInDeck(
      ctx.opened.deck,
      String(op.find),
      String(op.replace),
      {
        matchCase: op.matchCase as boolean | undefined,
        firstOnly: op.firstOnly as boolean | undefined,
        slideIndex: op.slideIndex as number | undefined,
        elementId: op.elementId as string | undefined,
        skipWithheld: ctx.withhold === true,
      },
    )
    if (!count) {
      throw new GuidedError(`op "findReplace": "${op.find}" was not found anywhere in the deck.`)
    }
    return { op, after: { count, changedSlides } }
  },
})

register({
  name: 'applyHeaderFooter',
  validate(op) {
    plan(op)
  },
  apply(op, ctx): OpRecord {
    if (!applyHeaderFooter(ctx.opened, op.settings as Parameters<typeof applyHeaderFooter>[1])) {
      throw new GuidedError('op "applyHeaderFooter": nothing changed (same settings as before).')
    }
    return { op, after: op.settings }
  },
})

// ── sections ────────────────────────────────────────────────────────────

const sectionOp = (
  name: string,
  applyFn: (op: Op, ctx: { opened: Parameters<typeof setSections>[0] }) => unknown,
  needs?: (op: Op) => void,
): void =>
  register({
    name,
    validate(op) {
      needs?.(op)
    },
    apply(op, ctx): OpRecord {
      const r = applyFn(op, ctx)
      if (!r) throw new GuidedError(`op "${name}": the section change was rejected.`)
      return { op, after: r }
    },
  })

sectionOp(
  'setSections',
  (op, ctx) => {
    setSections(ctx.opened, op.sections as SectionInfo[])
    return true
  },
  (op) => plan(op),
)
sectionOp('addSection', (op, ctx) =>
  addSection(ctx.opened, op.atSlideIndex as number, op.name as string),
)
sectionOp('renameSection', (op, ctx) =>
  renameSection(ctx.opened, op.id as string, op.name as string),
)
sectionOp('removeSection', (op, ctx) =>
  removeSection(ctx.opened, op.id as string, { keepSlides: true }),
)
sectionOp('moveSection', (op, ctx) =>
  moveSection(ctx.opened, op.id as string, op.dir as 'up' | 'down'),
)

// ── notes / comments ────────────────────────────────────────────────────

register({
  name: 'setNotes',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    if (!setSlideNotes(ctx.opened, index, String(op.text))) {
      throw new GuidedError(`op "setNotes": notes for slide ${index} could not be written.`)
    }
    return { op, after: op.text }
  },
})

register({
  name: 'addComment',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    const added = addSlideComment(ctx.opened, index, {
      author: String(op.author),
      text: String(op.text),
    })
    if (!added)
      throw new GuidedError(`op "addComment": the comment could not be added to slide ${index}.`)
    return { op, after: added }
  },
})

register({
  name: 'deleteComment',
  validate(op, ctx) {
    resolveSlide(ctx, op)
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const { index } = resolveSlide(ctx, op)
    if (
      !deleteSlideComment(ctx.opened, index, {
        authorId: op.authorId as number,
        idx: op.idx as number,
      })
    ) {
      throw new GuidedError(
        `op "deleteComment": no comment (author ${op.authorId}, #${op.idx}) on slide ${index}.`,
      )
    }
    return { op }
  },
})

// ── applyTheme ──────────────────────────────────────────────────────────
// Theme swap as entry surgery: bake unsaved edits first (dirty slices saved
// later would overwrite the surgery), patch theme parts + remap explicit
// colors, then give background-less slides the theme base color so dark
// themes don't leave white pages. The whole-deck reparse that refreshes
// resolved colors afterwards is a derived view rebuild and stays in the shim.
register({
  name: 'applyTheme',
  validate(op) {
    plan(op)
  },
  apply(op, ctx): OpRecord {
    const spec = plan<ThemeSpec>(op)
    commitSaved(ctx.opened)
    const patched = applyThemeToArchive(ctx.opened, spec)
    const remapped = remapDeckColors(ctx.opened, spec)
    let backgrounds = 0
    const lt1 = spec.colors.lt1
    if ((patched > 0 || remapped > 0) && lt1) {
      // The remap is entry surgery only — refresh the in-memory model from the
      // remapped bytes first, or materializing a background below would rewrite
      // exactly those slides from the stale model and undo the remap
      ctx.opened.deck.slides = reparseDeck(ctx.opened).deck.slides
      const slides = ctx.opened.deck.slides
      for (let i = 0; i < slides.length; i++) {
        const s = slides[i]!
        if (s.background) continue
        setSlideBackground(ctx.opened, s, `#${lt1.replace(/^#/, '')}`)
        materializeSlide(ctx.opened, i)
        backgrounds++
      }
    }
    return { op, after: { patched, remapped, backgrounds } }
  },
})
