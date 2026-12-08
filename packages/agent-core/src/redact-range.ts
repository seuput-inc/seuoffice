/**
 * The model-facing text of a document *range*.
 *
 * ## Why this lives here and not in an app
 *
 * Two editors learned this lesson the same way: a selection is quoted back to
 * the model alongside the blocks around it, so a reader who marked a phone
 * number and then selected across it got the number in the request. Each app
 * fixed its own copy, and a fifth copy would have been a fifth place to forget.
 *
 * It is a subpath export rather than part of the barrel because the barrel
 * reaches `electron`, and this runs in a renderer.
 *
 * ## The shape
 *
 * Deliberately plain: a ProseMirror node as JSON, no schema, no editor. That
 * way it is testable without a schema and does not depend on which version an
 * app has pinned. Offsets are ProseMirror's, so a caller passes its own
 * `textBetween` range straight in.
 *
 * Total on purpose. Anything it does not recognise passes through, because a
 * throw here would be a silent leak — the caller's fallback would be the
 * unredacted text.
 */

import { OLD_REDACT_NS } from './old-names'
import { placeholderSource } from './redact-core'

export const DEFAULT_REDACT_MARK = 'redaction'

export interface WithheldMark {
  /** TipTap serialises a mark's type as its schema object rather than the name */
  type?: string | { name?: string }
  attrs?: Record<string, unknown>
}

export interface WithheldNode {
  type?: string | { name?: string }
  text?: string
  /** a picture's `src` and inlined `dataUrl` live here — what must not travel */
  attrs?: Record<string, unknown>
  marks?: readonly WithheldMark[]
  content?: readonly WithheldNode[]
}

export interface RedactRangeOptions {
  /** the mark name that means "withheld from the model" */
  markName: string
  /** how a label becomes the text the model does see */
  marker: (label: string) => string
  /** what stands between two blocks */
  blockSeparator?: string
  /** what stands in for a node that has no text of its own */
  leafText?: string
  /** a node whose content must not travel: a picture's src, an atom's payload */
  isLeaf?: (node: WithheldNode) => boolean
}

const DEFAULT_BLOCK_SEPARATOR = '\n'
const DEFAULT_LEAF_TEXT = ' '

function nameOf(value: string | { name?: string } | undefined): string | undefined {
  return typeof value === 'string' ? value : value?.name
}

function markNameOf(mark: WithheldMark, wanted: string): boolean {
  return nameOf(mark.type) === wanted
}

function labelOf(node: WithheldNode, wanted: string): string {
  const mark = (node.marks ?? []).find((m: WithheldMark) => markNameOf(m, wanted))
  const label = mark?.attrs?.label
  return typeof label === 'string' ? label : 'private'
}

/** A node's size in ProseMirror's counting: one token each side, content between. */
export function withheldNodeSize(node: WithheldNode, isLeaf: (n: WithheldNode) => boolean): number {
  if (typeof node.text === 'string') return node.text.length
  if (isLeaf(node)) return 1
  // ProseMirror omits `content` when a node has none, and an empty container
  // (an empty paragraph above the selection, i.e. most Word files) still costs
  // its open and close tokens — two, not the one an atom costs. Counting it as
  // an atom shifted every following offset by one.
  return (
    2 +
    (Array.isArray(node.content)
      ? node.content.reduce((sum, child) => sum + withheldNodeSize(child, isLeaf), 0)
      : 0)
  )
}

/**
 * The text of `from..to` as the model may read it.
 *
 * A withheld span overlapping the range contributes its whole marker rather
 * than the slice inside it: the words are gone either way, and a fragment of a
 * marker reads as a typo the model would try to repair.
 *
 * A separator belongs only between two blocks the range actually spans — a
 * range starting at a block boundary gets no leading one and one stopping
 * inside a block gets no trailing one, which is what `textBetween` does.
 */
export function redactTextBetween(
  node: WithheldNode,
  from: number,
  to: number,
  options: RedactRangeOptions,
): string {
  const {
    markName,
    marker,
    blockSeparator = DEFAULT_BLOCK_SEPARATOR,
    leafText = DEFAULT_LEAF_TEXT,
    isLeaf = () => false,
  } = options
  if (to <= from) return ''
  const blocks = node.content
  if (!Array.isArray(blocks)) return ''
  // resolved once, so the walk below cannot read an option the caller omitted
  const resolved: Required<RedactRangeOptions> = {
    markName,
    marker,
    blockSeparator,
    leafText,
    isLeaf,
  }
  const size = (n: WithheldNode) => withheldNodeSize(n, resolved.isLeaf)
  const out: string[] = []
  // a top-level block's position: 0, then the size of the one before it
  let blockPos = 0
  blocks.forEach((block) => {
    // one separator per block boundary the range strictly crosses — the rule
    // textBetween itself applies. Counting boundaries rather than
    // contributions keeps an empty paragraph between two selected ones
    // costing its line break, and keeps a boundary the range only touches
    // (at `from` or at `to`) costing nothing.
    if (blockPos > from && blockPos < to) out.push(blockSeparator)
    // a block's inline content starts one past the block itself
    if (blockPos + 1 < to) walkInline(block, blockPos + 1, from, to, out, resolved, size)
    blockPos += size(block)
  })
  return out.join('')
}

/** the inline children of one block, whose content starts at `contentStart` */
function walkInline(
  block: WithheldNode,
  contentStart: number,
  from: number,
  to: number,
  out: string[],
  options: Required<RedactRangeOptions>,
  size: (n: WithheldNode) => number,
): void {
  const { markName, marker, leafText, isLeaf } = options
  // this node's own extent starts one before its content (its open token)
  const selfStart = contentStart - 1
  if ((block.marks ?? []).some((m: WithheldMark) => markNameOf(m, markName))) {
    // the whole marker, but only when the marked node itself overlaps the
    // range — a marked node the selection never reaches contributes nothing
    if (selfStart < to && selfStart + size(block) > from) out.push(marker(labelOf(block, markName)))
    return
  }
  const children = block.content
  if (!Array.isArray(children)) {
    if (typeof block.text === 'string' && contentStart < to) {
      out.push(
        block.text.slice(
          Math.max(0, from - contentStart),
          Math.min(block.text.length, to - contentStart),
        ),
      )
    }
    return
  }
  // a text child at `pos` occupies [pos, pos + len): its own position is the
  // first character, not one before it
  let pos = contentStart
  for (const child of children) {
    const start = pos
    if ((child.marks ?? []).some((m: WithheldMark) => markNameOf(m, markName))) {
      if (start < to && start + size(child) > from) out.push(marker(labelOf(child, markName)))
    } else if (isLeaf(child)) {
      // a leaf the range never reaches contributes nothing, same as text
      if (start < to && start + size(child) > from) out.push(leafText)
    } else if (typeof child.text === 'string') {
      if (start + child.text.length > from && start < to) {
        out.push(
          child.text.slice(Math.max(0, from - start), Math.min(child.text.length, to - start)),
        )
      }
    } else {
      // a container's open token sits at `start`; its content starts one past it
      walkInline(child, start + 1, from, to, out, options, size)
    }
    pos = start + size(child)
  }
}

/**
 * The prefix the "withheld from the model" label is written under, and the
 * namespaces bound to it.
 *
 * Both file carriers write into it — a `go:redact` element in a docx run's rPr
 * and the same element inside a pptx `<a:ext>` — and an undeclared prefix is a
 * parse error rather than a warning: Word and PowerPoint both offer to repair
 * the file, and repair drops the run carrying the mark, so the span quietly
 * becomes readable by a model again on the next open.
 *
 * It lives here rather than in either engine because the two of them need it,
 * and a per-app stack has to build with only the core and one app present.
 */
export const REDACT_PREFIX = 'go'
export const REDACT_EL = `${REDACT_PREFIX}:redact`

/** The namespace this product owns for the label. */
export const OWN_REDACT_NS = 'https://github.com/SeuPut0705/seuoffice/redaction/2026'

/**
 * Every namespace a saved label may be under. A file keeps the one it was
 * saved with, so a reader honours each, and a check that every trace of the
 * mark was read counts each.
 */
export const REDACT_NAMESPACES: readonly string[] = [OWN_REDACT_NS, OLD_REDACT_NS]

/**
 * The namespace a label is written under: still the old one. A version
 * installed before OWN_REDACT_NS existed knows the mark's namespace only by
 * the old URI (the deck reader's check that every mark was read, the shell's
 * "does this file withhold anything" gate), so there a mark under the new URI
 * that it cannot read would pass both unnoticed.
 *
 * Switch this to OWN_REDACT_NS only when a version that reads both
 * (REDACT_NAMESPACES) has been the stable release for at least 14 days.
 * Until then the old URI is written.
 */
export const REDACT_NS_WRITTEN = OLD_REDACT_NS

// ---- ProseMirror JSON tree walkers (total; never throw) ----

export interface WithheldTreeOptions {
  /** Mark name identifying withheld spans (defaults to `'redaction'`). */
  readonly markName?: string
  /** Formatter turning a withheld label into model-visible text (defaults to `placeholderSource`). */
  readonly marker?: (label: string) => string
  /** Block separator between top-level/nested block siblings (defaults to `'\n'`). */
  readonly blockSeparator?: string
  /** Optional whole-node withheld label extractor (e.g. docs' protected block node). */
  readonly extraLabel?: (node: WithheldNode) => string | undefined
  /** Optional character budget cap for UI-thread previews/excerpts. */
  readonly maxChars?: number
}

/** True when `node` carries the withheld mark. */
export function isWithheldNode(
  node: WithheldNode,
  markName: string = DEFAULT_REDACT_MARK,
): boolean {
  return (node.marks ?? []).some((m) => markNameOf(m, markName))
}

/** Label on `node`'s withheld mark, or `null` when not marked. */
export function withheldLabelOf(
  node: WithheldNode,
  markName: string = DEFAULT_REDACT_MARK,
): string | null {
  const mark = (node.marks ?? []).find((m) => markNameOf(m, markName))
  if (!mark) return null
  const label = mark.attrs?.label
  return typeof label === 'string' && label.length > 0 ? label : 'private'
}

/**
 * Extract model-facing plain text from a ProseMirror JSON tree, replacing every
 * withheld mark/node with its marker and separating blocks with `blockSeparator`.
 * Total: never throws on malformed or partial trees.
 */
export function modelTextOfNode(node: WithheldNode, options: WithheldTreeOptions = {}): string {
  const markName = options.markName ?? DEFAULT_REDACT_MARK
  const marker = options.marker ?? placeholderSource
  const blockSep = options.blockSeparator ?? DEFAULT_BLOCK_SEPARATOR
  const maxChars = options.maxChars
  const parts: string[] = []
  let written = 0

  const push = (chunk: string): boolean => {
    if (!chunk) return true
    if (maxChars !== undefined) {
      const remaining = maxChars - written
      if (remaining <= 0) return false
      const slice = chunk.length > remaining ? chunk.slice(0, remaining) : chunk
      parts.push(slice)
      written += slice.length
      return written < maxChars
    }
    parts.push(chunk)
    written += chunk.length
    return true
  }

  const walk = (current: WithheldNode): boolean => {
    const extra = options.extraLabel?.(current)
    if (extra !== undefined) return push(marker(extra))
    if (isWithheldNode(current, markName)) return push(marker(labelOf(current, markName)))
    if (typeof current.text === 'string') return push(current.text)
    if (!Array.isArray(current.content)) return true
    let hasPrev = false
    for (const child of current.content) {
      const isBlockChild = Array.isArray(child.content) && typeof child.text !== 'string'
      if (hasPrev && isBlockChild && !push(blockSep)) return false
      if (!walk(child)) return false
      hasPrev = true
    }
    return true
  }

  walk(node)
  return parts.join('')
}

/** Collect all distinct withheld labels in document order across a ProseMirror JSON tree. */
export function collectRedactedLabels(
  node: WithheldNode,
  options: WithheldTreeOptions = {},
): string[] {
  const markName = options.markName ?? DEFAULT_REDACT_MARK
  const seen = new Set<string>()
  const walk = (current: WithheldNode): void => {
    const extra = options.extraLabel?.(current)
    if (extra !== undefined) {
      seen.add(extra)
      return
    }
    const label = withheldLabelOf(current, markName)
    if (label !== null) {
      seen.add(label)
      return
    }
    if (Array.isArray(current.content)) {
      for (const child of current.content) walk(child)
    }
  }
  walk(node)
  return [...seen]
}

/** Count withheld nodes/spans in a ProseMirror JSON tree. */
export function countRedactedNodes(node: WithheldNode, options: WithheldTreeOptions = {}): number {
  const markName = options.markName ?? DEFAULT_REDACT_MARK
  let count = 0
  const walk = (current: WithheldNode): void => {
    if (options.extraLabel?.(current) !== undefined || isWithheldNode(current, markName)) {
      count += 1
      return
    }
    if (Array.isArray(current.content)) {
      for (const child of current.content) walk(child)
    }
  }
  walk(node)
  return count
}
