// The steps the Rust EPUB engine leaves to its host (crates/seu-host), answered
// in callback slot 0 of each call: `{ name, input }` in, `{ ok }` or
// `{ error: { name, message } }` out. They are what parse5 gives and Rust does
// not have: the HTML tree of a page that is not XML, the text of an HTML
// character reference, and the nodes of a chapter that is not XML. Trees cross
// flat (elements in document order, a child naming its place), so no nesting
// reaches JSON, which the engine reads to 128 levels. @seuoffice/file-parse
// answers the same steps for its readers (EPUB_HOST_STEPS).
import { parse, parseFragment, type DefaultTreeAdapterTypes as P5 } from 'parse5'

interface HtmlAttribute {
  name: string
  local: string
  uri: string | null
  value: string
}

interface HtmlElement {
  name: string
  local: string
  uri: string | null
  attributes: HtmlAttribute[]
  children: Array<HtmlElement | string>
}

type FlatChild = string | { element: number }

function splitName(name: string): { prefix: string; local: string } {
  const colon = name.indexOf(':')
  return colon < 0
    ? { prefix: '', local: name }
    : { prefix: name.slice(0, colon), local: name.slice(colon + 1) }
}

/** Parses markup the way a browser would and returns the same tree shape (the TypeScript xml.ts `parseHtml`). */
function parseHtml(text: string): HtmlElement {
  const document = parse(text)
  const html = document.childNodes.find(
    (node): node is P5.Element => 'tagName' in node && node.tagName === 'html',
  )
  const convert = (node: P5.Element): HtmlElement => ({
    name: node.tagName,
    local: splitName(node.tagName).local,
    uri: null,
    attributes: node.attrs.map((attr) => ({
      name: attr.prefix ? `${attr.prefix}:${attr.name}` : attr.name,
      local: splitName(attr.name).local,
      uri: attr.namespace ?? null,
      value: attr.value,
    })),
    children: (node.tagName === 'template'
      ? (node as P5.Template).content.childNodes
      : node.childNodes
    ).flatMap((child): Array<HtmlElement | string> => {
      if (child.nodeName === '#text') return [(child as P5.TextNode).value]
      if ('tagName' in child) return [convert(child)]
      return []
    }),
  })
  if (!html) throw new Error('html: no root element')
  return convert(html)
}

/** A string field of a step's input; a step given another shape throws. */
function stringField(input: unknown, key: string): string {
  const value =
    input !== null && typeof input === 'object' && key in input
      ? (input as Record<string, unknown>)[key]
      : undefined
  if (typeof value !== 'string') throw new TypeError(`host step input has no string ${key}`)
  return value
}

/** `epub.parseHtml`: the tree `parseHtml` builds, written flat. */
function parseHtmlFlat(input: unknown): unknown {
  const root = parseHtml(stringField(input, 'text'))
  const ids = new Map<HtmlElement, number>()
  const order: HtmlElement[] = []
  const stack: HtmlElement[] = [root]
  while (stack.length > 0) {
    const element = stack.pop()!
    ids.set(element, order.length)
    order.push(element)
    for (let i = element.children.length - 1; i >= 0; i--) {
      const child = element.children[i]!
      if (typeof child !== 'string') stack.push(child)
    }
  }
  return {
    elements: order.map((element) => ({
      name: element.name,
      local: element.local,
      uri: element.uri,
      attributes: element.attributes,
      children: element.children.map((child): FlatChild =>
        typeof child === 'string' ? child : { element: ids.get(child)! },
      ),
    })),
  }
}

/** `epub.parseFragmentText`: the text of the first node parse5 reads in `html`, or null. */
function parseFragmentText(input: unknown): unknown {
  const ref = stringField(input, 'html')
  {
    // the lines of the TypeScript xml-positions.ts that asked parse5
    const fragment = parseFragment(ref)
    const node = fragment.childNodes[0] as { nodeName: string; value?: string } | undefined
    const decoded = node?.nodeName === '#text' ? node.value : undefined
    return decoded ?? null
  }
}

type TextNode =
  { kind: 'element'; name: string; children: TextNode[] } | { kind: 'text'; value: string }

interface Parse5Node {
  nodeName: string
  value?: string
  childNodes?: Parse5Node[]
  content?: Parse5Node
}

function fromParse5(node: Parse5Node): TextNode | null {
  if (node.nodeName === '#text') return { kind: 'text', value: node.value ?? '' }
  if (node.nodeName.startsWith('#')) return null
  return {
    kind: 'element',
    name: node.nodeName,
    children: (node.childNodes ?? []).map(fromParse5).filter((n): n is TextNode => n !== null),
  }
}

/** `epub.chapterTextRoots`: the roots of a chapter that is not XML, as parse5 reads it, written flat. */
function chapterTextRoots(input: unknown): unknown {
  const source = stringField(input, 'text')
  let roots: TextNode[]
  {
    // the two lines of the TypeScript text.ts that read a chapter that is not XML
    const doc = parse(source) as unknown as Parse5Node
    roots = (doc.childNodes ?? []).map(fromParse5).filter((n): n is TextNode => n !== null)
  }
  const ids = new Map<TextNode, number>()
  const order: Array<Extract<TextNode, { kind: 'element' }>> = []
  const stack: TextNode[] = [...roots].reverse()
  while (stack.length > 0) {
    const node = stack.pop()!
    if (node.kind !== 'element') continue
    ids.set(node, order.length)
    order.push(node)
    for (let i = node.children.length - 1; i >= 0; i--) stack.push(node.children[i]!)
  }
  const child = (node: TextNode): FlatChild =>
    node.kind === 'text' ? node.value : { element: ids.get(node)! }
  return {
    elements: order.map((element) => ({
      name: element.name,
      children: element.children.map(child),
    })),
    roots: roots.map(child),
  }
}

/** Every step of the EPUB engine, by the name the engine calls it. */
export const EPUB_HOST_STEPS: Readonly<Record<string, (input: unknown) => unknown>> = {
  'epub.parseHtml': parseHtmlFlat,
  'epub.parseFragmentText': parseFragmentText,
  'epub.chapterTextRoots': chapterTextRoots,
}

/** Callback slot 0 of a call into the engine: the answer of one step, what it returned or threw. */
export function epubHostStep(request: string): string {
  let answer: unknown
  try {
    const { name, input } = JSON.parse(request) as { name: string; input: unknown }
    const step = Object.hasOwn(EPUB_HOST_STEPS, name) ? EPUB_HOST_STEPS[name] : undefined
    if (step === undefined) {
      throw Object.assign(new Error(`no host step ${name}`), { name: 'HostUnavailable' })
    }
    answer = { ok: step(input) ?? null }
  } catch (error) {
    const thrown = error instanceof Error ? error : new Error(String(error))
    answer = { error: { name: thrown.name, message: thrown.message } }
  }
  return JSON.stringify(answer)
}
