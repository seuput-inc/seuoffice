/**
 * A position-tracking XML reader for chapter XHTML, run by the Rust engine
 * (crates/epub-engine `xml_positions`). Offsets are UTF-16 offsets into the
 * string given; text nodes are the gaps between markup items, decoded (line
 * ends normalized, references resolved) with their raw source ranges kept.
 * The engine answers a document flat; this module rebuilds the tree with its
 * parents.
 */
import { callEpub, callEpubOptional } from './engine'

export interface XmlAttribute {
  name: string
  value: string
}

export interface XmlElement {
  type: 'element'
  /** Qualified name as written (`p`, `epub:switch`). */
  name: string
  /** Part after the prefix (`switch` for `epub:switch`). */
  local: string
  /** Decoded attribute values, in source order. */
  attributes: XmlAttribute[]
  /** Offset of `<` of the start tag. */
  start: number
  /** Offset just after the start tag's `>` (equals `end` for a self-closing tag). */
  startTagEnd: number
  /** Offset of `</` of the end tag (equals `end` for a self-closing tag). */
  endTagStart: number
  /** Offset just after the end tag (or the self-closing tag). */
  end: number
  selfClosing: boolean
  children: XmlNode[]
  parent: XmlElement | null
}

export interface XmlText {
  type: 'text'
  /** Raw source range; for CDATA it includes `<![CDATA[` and `]]>`. */
  start: number
  end: number
  /** Decoded character data. */
  value: string
  cdata: boolean
}

export interface XmlOther {
  type: 'comment' | 'pi'
  start: number
  end: number
}

export type XmlNode = XmlElement | XmlText | XmlOther

export interface XmlDocument {
  source: string
  root: XmlElement
  /** HTML named entities are resolved only when the chapter declares a doctype. */
  hasDoctype: boolean
}

export type XmlParseResult =
  { ok: true; doc: XmlDocument } | { ok: false; error: string; offset: number }

/** @internal A document as the engine answers it: elements in order, children by index. */
export interface WireDocument {
  root: number
  hasDoctype: boolean
  elements: Array<{
    name: string
    local: string
    attributes: XmlAttribute[]
    start: number
    startTagEnd: number
    endTagStart: number
    end: number
    selfClosing: boolean
    parent: number | null
    children: Array<number | XmlText | XmlOther>
  }>
}

/** @internal The tree of a document the engine answered for `source`. */
export function documentFromWire(source: string, wire: WireDocument): XmlDocument {
  return readWireDocument(source, wire).doc
}

/** @internal The tree and its elements, indexed as the engine numbered them. */
export function readWireDocument(
  source: string,
  wire: WireDocument,
): { doc: XmlDocument; elements: XmlElement[] } {
  const elements: XmlElement[] = wire.elements.map((e) => ({
    type: 'element',
    name: e.name,
    local: e.local,
    attributes: e.attributes,
    start: e.start,
    startTagEnd: e.startTagEnd,
    endTagStart: e.endTagStart,
    end: e.end,
    selfClosing: e.selfClosing,
    children: [],
    parent: null,
  }))
  wire.elements.forEach((e, i) => {
    const element = elements[i]!
    element.parent = e.parent === null ? null : elements[e.parent]!
    element.children = e.children.map((child) =>
      typeof child === 'number' ? elements[child]! : child,
    )
  })
  return { doc: { source, root: elements[wire.root]!, hasDoctype: wire.hasDoctype }, elements }
}

/**
 * Resolves an HTML named entity (`nbsp`, `eacute`, …) as an HTML parser does.
 * XHTML chapters with an XHTML doctype may use these.
 */
export function resolveHtmlEntity(name: string): string | undefined {
  return callEpubOptional<string>('resolveHtmlEntity', [name])
}

/** Decodes raw character data: line ends normalized, references resolved. */
export function decodeCharacterData(raw: string, withHtml: boolean): string {
  return callEpub<string>('decodeCharacterData', [raw, withHtml])
}

export function parseXml(source: string): XmlParseResult {
  const result = callEpub<
    { ok: true; doc: WireDocument } | { ok: false; error: string; offset: number }
  >('parseXml', [source])
  return result.ok ? { ok: true, doc: documentFromWire(source, result.doc) } : result
}

/** Re-reads a (possibly edited) chapter and reports whether it is well-formed XML. */
export function checkWellFormed(
  source: string,
): { ok: true } | { ok: false; error: string; offset: number } {
  return callEpub('checkWellFormed', [source])
}

/**
 * Source offset at which `k` decoded characters of `text` lie before it. An
 * offset that would fall inside one reference's expansion or between the two
 * halves of a surrogate pair moves forward past it.
 */
export function textRawOffset(doc: XmlDocument, text: XmlText, k: number): number {
  return callEpub<number>('textRawOffset', [
    doc.source,
    doc.hasDoctype,
    { start: text.start, end: text.end, cdata: text.cdata },
    k,
  ])
}
