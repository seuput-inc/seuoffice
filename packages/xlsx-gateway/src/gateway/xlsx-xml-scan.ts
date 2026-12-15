import { callGateway } from './gateway-wasm'
/// A reader of the elements of a small XML part (the workbook, a relationships
/// part, [Content_Types].xml, a pivot definition) that reads it the way an XML
/// parser does, for the callers that edit the text in place and so cannot hand
/// it to one.
///
/// A pattern over the serialized text sees what is written, not what is meant:
/// a producer may write `name='x'`, `name = "x"`, `</definedName >`, a CDATA
/// section for a formula, a comment around an element, or bind the namespace to
/// a prefix. All of these name the same element, and a pattern that misses one
/// reads a record of withheld cells as "none". So every token is read whole:
/// comments, CDATA sections and processing instructions are skipped as units
/// (a closing tag inside them is not one), and an attribute run is consumed as
/// quoted strings (a `>` inside a value does not end the tag).

export function decodeXmlEntities(input: string): string {
  return input.includes('&') ? callGateway('decodeXml', [input]) : input
}

export interface XmlElement {
  /** the element's name as written, prefix included */
  readonly name: string
  /** the name without its prefix */
  readonly local: string
  /** the offset of the `<` that opens the element */
  readonly start: number
  /** the offset after the `>` of the opening tag */
  readonly openEnd: number
  /** the offset of the `<` of the end tag, `end` for an element written self-closed */
  readonly closeStart: number
  /** the offset after the element's last `>` */
  readonly end: number
  /** the attributes by name as written (`r:id`), their values decoded */
  readonly attributes: ReadonlyMap<string, string>
}

export function localNameOf(name: string): string {
  const colon = name.indexOf(':')
  return colon < 0 ? name : name.slice(colon + 1)
}

export function prefixOf(name: string): string {
  const colon = name.indexOf(':')
  return colon < 0 ? '' : name.slice(0, colon)
}

export function attributesOf(attributeText: string): Map<string, string> {
  return new Map(callGateway<[string, string][]>('attrs', [attributeText]))
}

/// The elements of `xml` whose name (prefix aside) is `local`, in document
/// order. An element with no end tag, or one an end tag of another name
/// closes first, ends where the part does.
export function xmlElements(xml: string, local: string): XmlElement[] {
  return scan(xml, local, false)
}

/// The elements `xmlElements` finds that are written with the prefix of the
/// part's root element (none, for a part that binds its namespace as the
/// default): an element of another namespace that happens to share the local
/// name is not the one meant.
export function rootNamespaceElements(xml: string, local: string): XmlElement[] {
  return scan(xml, local, true)
}

function scan(xml: string, local: string, rootOnly: boolean): XmlElement[] {
  type Entry = Omit<XmlElement, 'attributes' | 'local'> & { attributes: [string, string][] }
  return callGateway<Entry[]>('elements', [xml, local, rootOnly]).map((el) => ({
    ...el,
    local,
    attributes: new Map(el.attributes),
  }))
}
/// What the element holds as text: entities decoded, CDATA sections as they
/// are, comments and child elements dropped.
export function elementText(xml: string, element: XmlElement): string {
  return callGateway('elementText', [xml.slice(element.openEnd, element.closeStart)])
}

export function canonicalXmlSpelling(xml: string): string {
  return callGateway('canonical', [xml])
}

export class MalformedXmlError extends Error {}
