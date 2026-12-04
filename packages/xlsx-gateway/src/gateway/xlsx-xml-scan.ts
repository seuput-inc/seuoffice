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

const TOKEN =
  /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<!DOCTYPE[^>]*>|<(\/?)([^\s/>!?]+)((?:"[^"]*"|'[^']*'|[^>"'])*)>/g
const ATTRIBUTE = /([^\s=<>/"']+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g
const TEXT_RUN = /<!--[\s\S]*?-->|<!\[CDATA\[([\s\S]*?)\]\]>|([^<]+)/g

const NAMED_ENTITIES: Record<string, string> = {
  quot: '"',
  apos: "'",
  lt: '<',
  gt: '>',
  amp: '&',
}

/// Single-pass decode of the XML named entities plus numeric character
/// references (&#dd; / &#xhh;): producers may encode non-ASCII text as numeric
/// references, which sequential replaceAll would miss.
export function decodeXmlEntities(input: string): string {
  if (!input.includes('&')) return input
  return input.replace(
    /&(?:#x([0-9A-Fa-f]+)|#([0-9]+)|(quot|apos|lt|gt|amp));/g,
    (match, hex: string | undefined, dec: string | undefined, named: string | undefined) => {
      if (named !== undefined) return NAMED_ENTITIES[named] ?? match
      const code = hex !== undefined ? Number.parseInt(hex, 16) : Number(dec)
      return code <= 0x10ffff ? String.fromCodePoint(code) : match
    },
  )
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
  const attributes = new Map<string, string>()
  for (const match of attributeText.matchAll(ATTRIBUTE)) {
    attributes.set(match[1]!, decodeXmlEntities(match[2] ?? match[3] ?? ''))
  }
  return attributes
}

/// The elements of `xml` whose name (prefix aside) is `local`, in document
/// order. An element with no end tag, or one an end tag of another name
/// closes first, ends where the part does.
export function xmlElements(xml: string, local: string): XmlElement[] {
  const found: XmlElement[] = []
  const open: { name: string; start: number; openEnd: number; attributeText: string }[] = []
  const finish = (
    entry: { name: string; start: number; openEnd: number; attributeText: string },
    closeStart: number,
    end: number,
  ): void => {
    if (localNameOf(entry.name) !== local) return
    found.push({
      name: entry.name,
      local,
      start: entry.start,
      openEnd: entry.openEnd,
      closeStart,
      end,
      attributes: attributesOf(entry.attributeText),
    })
  }
  for (const match of xml.matchAll(TOKEN)) {
    if (match[2] === undefined) continue
    const end = match.index + match[0].length
    if (match[1] === '/') {
      let at = open.length - 1
      while (at >= 0 && open[at]!.name !== match[2]) at -= 1
      if (at < 0) continue
      const entry = open[at]!
      for (const unclosed of open.splice(at).slice(1)) finish(unclosed, match.index, match.index)
      finish(entry, match.index, end)
    } else if ((match[3] ?? '').endsWith('/')) {
      finish(
        { name: match[2], start: match.index, openEnd: end, attributeText: match[3]! },
        end,
        end,
      )
    } else {
      open.push({ name: match[2], start: match.index, openEnd: end, attributeText: match[3] ?? '' })
    }
  }
  for (const entry of open) finish(entry, xml.length, xml.length)
  return found.sort((left, right) => left.start - right.start)
}

/// The elements `xmlElements` finds that are written with the prefix of the
/// part's root element (none, for a part that binds its namespace as the
/// default): an element of another namespace that happens to share the local
/// name is not the one meant.
export function rootNamespaceElements(xml: string, local: string): XmlElement[] {
  const rootName = TOKEN_ROOT.exec(xml)?.[1]
  const prefix = rootName === undefined ? '' : prefixOf(rootName)
  return xmlElements(xml, local).filter((element) => prefixOf(element.name) === prefix)
}

/// The first start tag of the part's root element.
const TOKEN_ROOT = /<(?![?!])([^\s/>]+)/

/// What the element holds as text: entities decoded, CDATA sections as they
/// are, comments and child elements dropped.
export function elementText(xml: string, element: XmlElement): string {
  let text = ''
  for (const match of xml.slice(element.openEnd, element.closeStart).matchAll(TEXT_RUN)) {
    if (match[1] !== undefined) text += match[1]
    else if (match[2] !== undefined) text += decodeXmlEntities(match[2])
  }
  return text
}

/// Parts above this size are rewritten only when a cheap test finds a spelling
/// the patterns cannot read; a smaller one is always read token by token.
const LARGE_PART_CHARS = 2 * 1024 * 1024

/// What the cheap test looks for: a comment, a CDATA section, an end tag with
/// space before its `>`, a single-quoted value, space around `=`, and a `>`
/// inside a double-quoted value (`="` then text with no quote or `<` then `>`:
/// in a tag written canonically that run is always closed by the `"` first).
/// A false hit only costs the full rewrite; a miss would leave a spelling the
/// patterns cannot read, so the cells and the marks would move apart.
const NON_CANONICAL = /<!--|<!\[CDATA\[|<\/[^>\s]+\s+>|<[^<>]*(?:='|\s=|=\s)|="[^"<]*>/

/// The part written the way the patterns that edit the serialized text read
/// it: attributes as ` name="value"` (single quotes, spaces around `=` and a
/// `>` inside a value are other spellings of the same value), end tags as
/// `</name>`, no comments, CDATA sections as the text they hold. The document
/// a parser reads is the same, but for the comments; a part that is no XML
/// (a JSON part) or already written so comes back as it was.
export function canonicalXmlSpelling(xml: string): string {
  if (!xml.trimStart().startsWith('<')) return xml
  if (xml.length > LARGE_PART_CHARS && !NON_CANONICAL.test(xml)) return xml
  const out: string[] = []
  let last = 0
  for (const match of xml.matchAll(TOKEN)) {
    out.push(xml.slice(last, match.index))
    last = match.index + match[0].length
    const token = match[0]
    if (token.startsWith('<!--')) continue
    if (token.startsWith('<![CDATA[')) {
      out.push(
        token
          .slice('<![CDATA['.length, -']]>'.length)
          .replaceAll('&', '&amp;')
          .replaceAll('<', '&lt;')
          .replaceAll('>', '&gt;'),
      )
    } else if (match[2] === undefined) {
      out.push(token)
    } else if (match[1] === '/') {
      out.push(`</${match[2]}>`)
    } else {
      out.push(canonicalStartTag(token, match[2], match[3] ?? ''))
    }
  }
  out.push(xml.slice(last))
  return out.join('')
}

function canonicalStartTag(token: string, name: string, attributeText: string): string {
  const selfClosing = attributeText.trimEnd().endsWith('/')
  const attributes = selfClosing ? attributeText.trimEnd().slice(0, -1) : attributeText
  // anything between the attributes that is not one: leave the tag as written
  if (attributes.replace(ATTRIBUTE, '').trim() !== '') return token
  // The sheet list is read quote-aware and its elements are reused as they
  // are, so a `>` in a sheet's name stays as it was written.
  const keepGreaterThan = localNameOf(name) === 'sheet'
  let written = ''
  for (const attribute of attributes.matchAll(ATTRIBUTE)) {
    let value = (attribute[2] ?? attribute[3] ?? '').replaceAll('"', '&quot;')
    if (!keepGreaterThan) value = value.replaceAll('>', '&gt;')
    written += ` ${attribute[1]}="${value}"`
  }
  return `<${name}${written}${selfClosing ? '/' : ''}>`
}

/// `xml` with the text of every element named in `locals` (a prefix aside)
/// replaced by what `edit` makes of it, for the elements it changes: the rest
/// keep their bytes, comments and CDATA sections included. The text handed to
/// `edit` is what the element holds (entities decoded, CDATA as it is,
/// comments dropped) and what it returns is written escaped.
export function rewriteElementTexts(
  xml: string,
  locals: ReadonlySet<string>,
  edit: (text: string) => string,
): string {
  const stop = new RegExp(
    `<!--[\\s\\S]*?-->|<!\\[CDATA\\[([\\s\\S]*?)\\]\\]>|<\\?[\\s\\S]*?\\?>|<(\\/?)(?:[\\w.-]+:)?(${[...locals].join('|')})(?=[\\s/>])((?:"[^"]*"|'[^']*'|[^>"'])*)>`,
    'g',
  )
  const out: string[] = []
  let copied = 0
  let last = 0
  let open: { openEnd: number; text: string } | null = null
  for (const match of xml.matchAll(stop)) {
    if (open !== null) open.text += decodeXmlEntities(xml.slice(last, match.index))
    last = match.index + match[0].length
    if (match[3] === undefined) {
      if (open !== null && match[1] !== undefined) open.text += match[1]
    } else if (match[2] === '/') {
      if (open === null) continue
      const edited = edit(open.text)
      if (edited !== open.text) {
        out.push(xml.slice(copied, open.openEnd), escapeText(edited))
        copied = match.index
      }
      open = null
    } else if (!(match[4] ?? '').endsWith('/')) {
      open = { openEnd: last, text: '' }
    }
  }
  out.push(xml.slice(copied))
  return out.join('')
}

function escapeText(text: string): string {
  return text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}

/// The relationships namespace of the transitional format and of the strict one.
const RELATIONSHIP_NAMESPACE_URIS: ReadonlySet<string> = new Set([
  'http://schemas.openxmlformats.org/officeDocument/2006/relationships',
  'http://purl.oclc.org/ooxml/officeDocument/relationships',
])

export interface ScopedElement {
  readonly local: string
  /** The namespace the element's own name is in, when one is bound. */
  readonly namespace: string | undefined
  /** Qualified attribute names with their decoded values. */
  readonly attributes: ReadonlyMap<string, string>
  /** The element's `id` in the relationships namespace, under whatever
   * prefix the scope binds to it. */
  readonly relationshipId: string | undefined
}

export class MalformedXmlError extends Error {}

/// The elements of `xml` in document order whose local name `keep` accepts,
/// each with the namespace bindings in scope at it. A prefix may be bound on
/// any element, rebound lower down, or bound only on the element that uses
/// it, so bindings follow the element nesting. Strict reading throws
/// MalformedXmlError on anything that is not well-formed: an unterminated tag,
/// comment or attribute, an end tag that closes another element, an element
/// left open, or no single root.
export function scopedElements(
  xml: string,
  strict: boolean,
  keep: (local: string) => boolean,
): ScopedElement[] {
  const malformed = () => new MalformedXmlError('not well-formed XML')
  const open: string[] = []
  // one frame of declarations per open element, plus the element being read
  const frames: Array<Array<[string, string]>> = []
  const found: ScopedElement[] = []
  let roots = 0
  let cursor = 0
  const bound = (prefix: string): string | undefined => {
    for (let frame = frames.length - 1; frame >= 0; frame -= 1) {
      const declarations = frames[frame]!
      for (let index = declarations.length - 1; index >= 0; index -= 1) {
        if (declarations[index]![0] === prefix) return declarations[index]![1]
      }
    }
    return undefined
  }
  for (;;) {
    const next = xml.indexOf('<', cursor)
    const start = next < 0 ? xml.length : next
    if (strict && !referencesAreDefined(xml.slice(cursor, start))) throw malformed()
    if (next < 0) break
    const special: Array<[string, string]> = [
      ['<!--', '-->'],
      ['<![CDATA[', ']]>'],
      ['<?', '?>'],
      ['<!', '>'],
    ]
    const skip = special.find(([opening]) => xml.startsWith(opening, start))
    if (skip) {
      const end = xml.indexOf(skip[1], start + skip[0].length)
      if (end < 0) {
        if (strict) throw malformed()
        break
      }
      cursor = end + skip[1].length
      continue
    }
    let at = start + 1
    let quote = ''
    for (; at < xml.length; at += 1) {
      const char = xml[at]!
      if (quote !== '') {
        if (char === quote) quote = ''
      } else if (char === '"' || char === "'") quote = char
      else if (char === '>') break
    }
    if (at >= xml.length) {
      if (strict) throw malformed()
      break
    }
    cursor = at + 1
    const closing = xml[start + 1] === '/'
    let body = xml.slice(start + 1 + (closing ? 1 : 0), at)
    const selfClosing = !closing && body.endsWith('/')
    if (selfClosing) body = body.slice(0, -1)
    const nameEnd = body.search(/\s/)
    const name = nameEnd < 0 ? body : body.slice(0, nameEnd)
    const rest = nameEnd < 0 ? '' : body.slice(nameEnd)
    if (name === '') {
      if (strict) throw malformed()
      continue
    }
    if (closing) {
      if (strict) {
        if (open.pop() !== name || rest.trim() !== '') throw malformed()
        frames.pop()
      } else {
        const index = open.lastIndexOf(name)
        if (index >= 0) {
          open.length = index
          frames.length = index
        }
      }
      continue
    }
    if (open.length === 0) {
      roots += 1
      if (strict && roots > 1) throw malformed()
    }
    const colon = name.lastIndexOf(':')
    const local = colon < 0 ? name : name.slice(colon + 1)
    const kept = keep(local)
    let attributes = new Map<string, string>()
    // strict reading checks every tag's attributes, collected or not
    if (kept || strict || rest.includes('xmlns')) {
      const read = readAttributes(rest, strict)
      if (read === null && strict) throw malformed()
      attributes = read ?? attributes
    }
    const declarations: Array<[string, string]> = []
    for (const [key, value] of attributes) {
      if (key === 'xmlns') declarations.push(['', value])
      else if (key.startsWith('xmlns:')) declarations.push([key.slice('xmlns:'.length), value])
    }
    frames.push(declarations)
    if (kept) {
      let relationshipId: string | undefined
      for (const [key, value] of attributes) {
        if (!key.endsWith(':id')) continue
        const prefix = key.slice(0, -':id'.length)
        if (prefix.includes(':') || prefix === 'xmlns') continue
        const uri = bound(prefix)
        // an `r` nobody declares is read the conventional way
        if (uri === undefined ? prefix === 'r' : RELATIONSHIP_NAMESPACE_URIS.has(uri)) {
          relationshipId = value
          break
        }
      }
      found.push({
        local,
        namespace: bound(colon < 0 ? '' : name.slice(0, colon)),
        attributes,
        relationshipId,
      })
    }
    if (selfClosing) frames.pop()
    else open.push(name)
  }
  if (strict && (open.length > 0 || roots === 0)) throw malformed()
  return found
}

/// The attributes of a start tag after its name, or null when one is cut
/// short or unquoted. Strict reading also refuses an attribute given twice and
/// a value holding `<` or a reference XML does not define.
function readAttributes(text: string, strict: boolean): Map<string, string> | null {
  const attributes = new Map<string, string>()
  const pattern = /\s*([^\s=]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/y
  let at = 0
  while (text.slice(at).trim() !== '') {
    pattern.lastIndex = at
    const match = pattern.exec(text)
    if (match === null) return null
    const raw = match[2] ?? match[3] ?? ''
    if (strict && (attributes.has(match[1]!) || raw.includes('<') || !referencesAreDefined(raw))) {
      return null
    }
    attributes.set(match[1]!, decodeXmlEntities(raw))
    at = pattern.lastIndex
  }
  return attributes
}

/// Whether every `&` in `text` starts one of the five entities XML defines or
/// a character reference to a character XML allows.
function referencesAreDefined(text: string): boolean {
  for (let at = text.indexOf('&'); at >= 0; at = text.indexOf('&', at + 1)) {
    const end = text.indexOf(';', at)
    if (end < 0) return false
    const name = text.slice(at + 1, end)
    if (['amp', 'lt', 'gt', 'quot', 'apos'].includes(name)) continue
    const number = /^#x[0-9A-Fa-f]+$/.test(name)
      ? Number.parseInt(name.slice(2), 16)
      : /^#[0-9]+$/.test(name)
        ? Number.parseInt(name.slice(1), 10)
        : Number.NaN
    const allowed =
      number === 0x9 ||
      number === 0xa ||
      number === 0xd ||
      (number >= 0x20 && number <= 0xd7ff) ||
      (number >= 0xe000 && number <= 0xfffd) ||
      (number >= 0x10000 && number <= 0x10ffff)
    if (!allowed) return false
  }
  return true
}
