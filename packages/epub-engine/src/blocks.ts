/**
 * The block map of one chapter: the editable blocks with their source ranges,
 * read by the Rust engine (crates/epub-engine `blocks`).
 *
 * A block is an element of an editable kind whose content is only inline
 * (text and inline elements). Mixed containers (text next to block-level
 * elements) are not blocks; the blocks inside them are. Flowing blocks (p,
 * h1–h6, li, a text-only blockquote, a text-only div) can be split, merged,
 * inserted and deleted; structural text blocks (td, th, figcaption, dt, dd)
 * only take text edits.
 *
 * A map crosses back to the engine as its source and block ids
 * (`chapterRef`): the engine reads the source again (it keeps the last few it
 * read) and names its blocks with those ids.
 */
import { callEpub } from './engine'
import type { RangeReplacement } from './ranges'
import {
  readWireDocument,
  type WireDocument,
  type XmlAttribute,
  type XmlDocument,
  type XmlElement,
} from './xml-positions'

export type BlockKind =
  | 'p'
  | 'h1'
  | 'h2'
  | 'h3'
  | 'h4'
  | 'h5'
  | 'h6'
  | 'li'
  | 'blockquote'
  | 'td'
  | 'th'
  | 'figcaption'
  | 'dt'
  | 'dd'
  | 'div'

export interface SourceRange {
  start: number
  end: number
}

export interface ChapterBlock {
  /** Engine id, unique in the chapter and stable while the chapter stays open. */
  id: string
  /** Tag name without prefix. */
  kind: BlockKind
  /** Qualified tag name as written. */
  tag: string
  attributes: XmlAttribute[]
  /** p, h1–h6, li, blockquote, div; false for td, th, figcaption, dt, dd. */
  flowing: boolean
  selfClosing: boolean
  /** The whole element. */
  outer: SourceRange
  /** The content between the tags (empty, at the `/>`, for a self-closing element). */
  inner: SourceRange
  element: XmlElement
}

export interface OpenChapter {
  broken: false
  source: string
  doc: XmlDocument
  blocks: ChapterBlock[]
  /** Counter for the next fresh block id. */
  nextId: number
}

export interface BrokenChapter {
  broken: true
  source: string
  error: string
  offset: number
}

export type ChapterMap = OpenChapter | BrokenChapter

/**
 * Inline elements whose content is not text of the block (pictures, formulas,
 * code). They stay one opaque unit: never searched for blocks, never counted
 * as block text, written as an empty placeholder in the notation.
 */
export const OPAQUE_ELEMENTS = new Set<string>(['svg', 'math', 'script', 'style', 'template'])

/** @internal An open chapter as the engine answers it. */
export interface WireChapter {
  broken: false
  doc: WireDocument
  blocks: Array<Omit<ChapterBlock, 'element'> & { element: number }>
  nextId: number
}

/** @internal A chapter map as the engine answers it; `source` is the text it was read from. */
export function chapterFromWire(
  source: string,
  wire: WireChapter | { broken: true; error: string; offset: number },
): ChapterMap {
  if (wire.broken) return { broken: true, source, error: wire.error, offset: wire.offset }
  const { doc, elements } = readWireDocument(source, wire.doc)
  const blocks = wire.blocks.map((b): ChapterBlock => ({
    id: b.id,
    kind: b.kind,
    tag: b.tag,
    attributes: b.attributes,
    flowing: b.flowing,
    selfClosing: b.selfClosing,
    outer: b.outer,
    inner: b.inner,
    element: elements[b.element]!,
  }))
  return { broken: false, source, doc, blocks, nextId: wire.nextId }
}

/** @internal What the engine reads a map back from. */
export interface ChapterRef {
  source: string
  ids: Array<[number, string]>
  nextId: number
}

const refs = new WeakMap<OpenChapter, ChapterRef>()

/** @internal The map as it crosses to the engine. */
export function chapterRef(map: OpenChapter): ChapterRef {
  let ref = refs.get(map)
  if (!ref || ref.source !== map.source || ref.nextId !== map.nextId) {
    ref = {
      source: map.source,
      ids: map.blocks.map((b): [number, string] => [b.outer.start, b.id]),
      nextId: map.nextId,
    }
    refs.set(map, ref)
  }
  return ref
}

export function isFlowingKind(kind: string): boolean {
  return callEpub<boolean>('isFlowingKind', [kind])
}

/** Reads a chapter and numbers its blocks `b1`, `b2`, … in reading order. */
export function openChapter(source: string): ChapterMap {
  return chapterFromWire(source, callEpub('openChapter', [source]))
}

/**
 * Re-reads a chapter after `replacements` (in the coordinates of
 * `previous.source`) turned it into `source`. A block whose start tag offset
 * was not inside a replaced range keeps its id; every other block gets a fresh
 * one.
 */
export function remapChapter(
  previous: OpenChapter,
  source: string,
  replacements: readonly RangeReplacement[],
): ChapterMap {
  return chapterFromWire(
    source,
    callEpub('remapChapter', [chapterRef(previous), source, replacements]),
  )
}

export function findBlock(map: OpenChapter, id: string): ChapterBlock | undefined {
  return map.blocks.find((b) => b.id === id)
}
