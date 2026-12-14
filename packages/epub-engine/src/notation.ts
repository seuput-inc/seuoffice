/**
 * Block text notation shared by the AI tools and book translation, written and
 * read by the Rust engine (crates/epub-engine `notation`).
 *
 * Bold is `<b>…</b>`, italic `<i>…</i>`, a line break `<br/>`. Every other
 * inline element becomes a placeholder numbered in order within the block:
 * `<xN>…</xN>` when it has content, `<xN/>` when it has none. `&`, `<` and `>`
 * in text are written `&amp;`, `&lt;`, `&gt;`. Decoding puts every placeholder
 * back as its original markup, character for character.
 *
 * Only attribute-less `strong`/`b`, `em`/`i` and `br` become `<b>`, `<i>` and
 * `<br/>`; with attributes they are placeholders like any other element, so
 * nothing they carry is lost. Elements with neither text nor child elements,
 * and opaque elements (svg, math, …), are empty placeholders restored verbatim.
 */
import { chapterRef, type ChapterBlock, type OpenChapter } from './blocks'
import { callEpub } from './engine'

export interface PlaceholderSource {
  /** Placeholder number, from 1. */
  n: number
  /** Qualified tag name of the original element. */
  tag: string
  /** Written `<xN/>`: the element had no text and no child elements, or is opaque. */
  empty: boolean
  /** Original start tag, verbatim. */
  startTag: string
  /** Original end tag, verbatim. */
  endTag: string
  /** Whole original element, verbatim. */
  outer: string
}

export interface MarkSource {
  startTag: string
  endTag: string
}

/** What decoding needs to restore a block's original markup. */
export interface NotationContext {
  placeholders: PlaceholderSource[]
  /** Original bold elements, in reading order. */
  bold: MarkSource[]
  /** Original italic elements, in reading order. */
  italic: MarkSource[]
  /** Original line break elements, verbatim, in reading order. */
  breaks: string[]
}

export interface BlockNotation {
  text: string
  context: NotationContext
}

export interface NotationOptions {
  /** Leave out ruby readings (`rt`, `rp`), keeping the base text. */
  dropRuby?: boolean
}

export type NotationResult = { ok: true; xhtml: string } | { ok: false; error: string }

/** @internal Parsed notation. `orig` points into the context's original marks. */
export type NotationNode =
  | { t: 'text'; v: string }
  | { t: 'b' | 'i'; orig: number | null; c: NotationNode[] }
  | { t: 'br'; orig: number | null }
  | { t: 'x'; n: number; c: NotationNode[] | null }

export function escapeNotationText(text: string): string {
  return callEpub<string>('escapeNotationText', [text])
}

/** @internal The block as a notation tree and the context to restore it. */
export function encodeBlock(
  map: OpenChapter,
  block: ChapterBlock,
  options: NotationOptions = {},
): { tree: NotationNode[]; context: NotationContext } {
  return callEpub('encodeBlock', [chapterRef(map), block.id, options])
}

/** @internal A notation tree written as notation text. */
export function serializeNotation(tree: readonly NotationNode[]): string {
  return callEpub<string>('serializeNotation', [tree])
}

/** The block's text in the notation, with what decoding needs to restore it. */
export function blockNotation(
  map: OpenChapter,
  block: ChapterBlock,
  options: NotationOptions = {},
): BlockNotation {
  return callEpub('blockNotation', [chapterRef(map), block.id, options])
}

/** @internal The text of a notation tree without its markup. */
export function notationPlainText(tree: readonly NotationNode[]): string {
  return callEpub<string>('notationPlainText', [tree])
}

/** The block's text without markup, as offsets into it count. */
export function blockPlainText(map: OpenChapter, block: ChapterBlock): string {
  return callEpub<string>('blockPlainText', [chapterRef(map), block.id])
}

/** Checks text sent back for a block: its placeholders must match the block's own. */
export function checkNotation(
  text: string,
  context: NotationContext,
): { ok: true } | { ok: false; error: string } {
  return callEpub('checkNotation', [text, context])
}

/** @internal A notation tree written as XHTML, placeholders restored from `context`. */
export function notationTreeToXhtml(
  tree: readonly NotationNode[],
  context: NotationContext,
): string {
  return callEpub<string>('notationTreeToXhtml', [tree, context])
}

/** @internal Notation text read and checked against `context`. */
export function parseBlockNotation(
  text: string,
  context: NotationContext,
): { ok: true; tree: NotationNode[] } | { ok: false; error: string } {
  return callEpub('parseBlockNotation', [text, context])
}

/** Notation text for an existing block, as the XHTML of its content. */
export function notationToXhtml(text: string, context: NotationContext): NotationResult {
  return callEpub('notationToXhtml', [text, context])
}

/** Notation text for a new block (no placeholders), as XHTML. */
export function newBlockNotationToXhtml(text: string): NotationResult {
  return callEpub('newBlockNotationToXhtml', [text])
}
