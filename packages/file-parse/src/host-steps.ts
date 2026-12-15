// The steps the Rust readers leave to the host (crates/seu-host), answered in
// callback slot 0 of each call: `{ name, input }` in, `{ ok }` or
// `{ error: { name, message } }` out. They are what a JavaScript library gives
// and Rust does not have: parse5's tree of an HTML page, the draw.io readers,
// and epub-engine's HTML reading (its own steps, EPUB_HOST_STEPS). Trees cross flat (elements in document order,
// a child naming its place), so no nesting reaches JSON, which the engine reads
// to 128 levels.
import { parse, type DefaultTreeAdapterTypes as T } from 'parse5'
import { EPUB_HOST_STEPS } from '@seuoffice/epub-engine/host-steps'
import { diagramFormatOf, readDiagramText } from './diagram'

interface SourceElement {
  node: T.Element
  startTag: [number, number]
  /** content between the start tag and the end tag (or the implied end) */
  inner: [number, number]
}

function isElement(node: T.Node): node is T.Element {
  return 'tagName' in node && typeof (node as T.Element).tagName === 'string'
}

/**
 * Elements with a source location, in document order, deduped by start-tag
 * offset (the adoption agency re-creates formatting elements that share one
 * start tag). An explicit stack rather than recursion: a hostile page nests
 * deeper than the call stack. Template contents are walked too.
 */
export function sourceElements(source: string): SourceElement[] {
  const doc = parse(source, { sourceCodeLocationInfo: true })
  const out: SourceElement[] = []
  const seen = new Set<number>()
  const stack: T.Node[] = [doc]
  while (stack.length > 0) {
    const node = stack.pop()!
    if (isElement(node)) {
      const loc = node.sourceCodeLocation
      if (loc?.startTag && !seen.has(loc.startTag.startOffset)) {
        seen.add(loc.startTag.startOffset)
        const startTag: [number, number] = [loc.startTag.startOffset, loc.startTag.endOffset]
        const innerEnd = loc.endTag ? loc.endTag.startOffset : Math.max(startTag[1], loc.endOffset)
        out.push({ node, startTag, inner: [startTag[1], innerEnd] })
      }
    }
    const children: T.Node[] = 'childNodes' in node ? [...node.childNodes] : []
    if (isElement(node) && node.tagName === 'template') {
      const content = (node as T.Template).content
      if (content) children.push(...content.childNodes)
    }
    for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]!)
  }
  return out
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

/** Every host step, by the name the Rust readers call it. */
export const HOST_STEPS: Readonly<Record<string, (input: unknown) => unknown>> = {
  'fileparse.htmlSourceElements': (input) =>
    sourceElements(stringField(input, 'source')).map((e) => ({
      tagName: e.node.tagName,
      attrs: e.node.attrs.map((attr) => ({ name: attr.name, value: attr.value })),
      startTag: e.startTag,
      inner: e.inner,
    })),
  'fileparse.diagramFormatOf': (input) => diagramFormatOf(stringField(input, 'filePath')),
  'fileparse.readDiagramText': (input) =>
    readDiagramText(
      stringField(input, 'fileName'),
      new Uint8Array(Buffer.from(stringField(input, 'bytesBase64'), 'base64')),
    ),
  // the host's zone east of UTC, in seconds, at an instant: the HWP reader writes memo dates in
  // local time, as Hangul does, and WASI has no zone
  'fileparse.localOffsetSeconds': (input) => {
    const ms =
      input !== null && typeof input === 'object' && 'ms' in input ? Number(input.ms) : Number.NaN
    if (!Number.isFinite(ms)) throw new TypeError('host step input has no number ms')
    return -new Date(ms).getTimezoneOffset() * 60
  },
  ...EPUB_HOST_STEPS,
}

/** The answer of one step: what it returned, or what it threw. */
export function runHostStep(
  steps: Readonly<Record<string, (input: unknown) => unknown>>,
  request: string,
): string {
  let answer: unknown
  try {
    const { name, input } = JSON.parse(request) as { name: string; input: unknown }
    const step = steps[name]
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

/** Callback slot 0 of a call into the engine. */
export function hostStep(request: string): string {
  return runHostStep(HOST_STEPS, request)
}
