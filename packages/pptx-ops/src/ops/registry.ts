/**
 * Canonical edit-op registry — the first slice of the unified write contract:
 * the model is the executor's private property, the op is the public contract.
 * Every op supplies plan-time validation and an apply that mutates the engine
 * model and returns a before/after record for the transaction journal.
 *
 * Guided errors are a contract, not a style choice: validation failures must
 * state what is wrong AND what to do (available ids included) — models
 * self-correct from "no element X on slide N. Available: [...]" but
 * blind-retry a bare failure.
 *
 * Addressing is transitional: { slide: index, el: parse-time element id }.
 * Durable identity (a16:creationId) is the separate step-0 line; the envelope
 * shape stays the same when it lands.
 *
 * Master/layout chrome shares this vocabulary: element ops that only mutate
 * the slide model accept target.part instead of target.slide, resolved
 * through a per-transaction parse cache; the executor serializes touched
 * parts back once per transaction (the flush also re-materializes every deck
 * slide, because slides resolve inherited styles against the chrome).
 */
import { utf8Length } from '@seuoffice/engine-wasm'
import { call, MAX_OPERATION_BYTES } from '../engine'
import {
  elementDurableId,
  listMasterParts,
  matchesElementRef,
  parseMasterPart,
  slideDurableId,
} from '@seuoffice/pptx-engine'
export { elementDurableId, matchesElementRef, slideDurableId }
import type { OpenedPptx, Slide, SlideBundle, SlideElement } from '@seuoffice/pptx-engine'

export class GuidedError extends Error {}

/** Color payloads go straight into srgbClr @val after a '#' strip — anything
    but 6/8 hex digits produces schema-invalid XML PowerPoint flags for repair. */
export function requireHexColor(value: unknown, opName: string, field: string): void {
  if (typeof value !== 'string' || !/^#?[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?$/.test(value.trim())) {
    throw new GuidedError(
      `op "${opName}": "${field}" must be a hex color "#RRGGBB" (or "#RRGGBBAA"), got ${JSON.stringify(value)}.`,
    )
  }
}

/** XML 1.0 forbids C0 controls (minus tab/LF/CR), U+FFFE/FFFF and lone
    surrogates even when escaped — one such byte makes the saved part
    unparseable and PowerPoint offers repair. */
// eslint-disable-next-line no-control-regex -- the forbidden chars are the subject
const XML_INVALID_RE = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\uFFFE\uFFFF]|\p{Cs}/u

/** Reject XML-forbidden characters in any string field of the op, at plan
    time: text payloads flow into XML verbatim (modulo entity escaping), and
    PDF-extracted text routinely carries \u000B. Scanned centrally so every
    op — current and future — is covered. */
export function assertXmlSafeStrings(op: Op): void {
  // Guard the host walk too. Both lone surrogates and cycles would be lost
  // or throw before an oversized request reached the WASM decoder.
  // Clipboard parts stay on the host during planning. Charge the binary
  // bytes they represent (four base64 characters per three bytes) against
  // the same budget as XML text. The actual WASM frame has its own hard cap.
  const paste = op.op === 'pasteSlide'
  const picture = paste && op.mode === 'picture'
  const bundle = paste && !picture ? (op.bundle as SlideBundle | undefined) : undefined
  let bytesLeft = MAX_OPERATION_BYTES
  const tooLarge = (): never => {
    throw new GuidedError(
      'Operation text and clipboard data exceed 64 MiB. Split the operation into smaller edits.',
    )
  }
  const charge = (text: string, binary = false) => {
    const encoded = binary && text.length % 4 === 0
    if (text.length > (encoded ? Math.floor(bytesLeft / 3) * 4 : bytesLeft)) tooLarge()
    bytesLeft -= encoded && !/[^A-Za-z0-9+/=]/.test(text) ? (text.length / 4) * 3 : utf8Length(text)
    if (bytesLeft < 0) tooLarge()
  }
  let remaining = 1_000_000
  const walk = (value: unknown, path: string, depth = 0, binary = false): void => {
    if (depth > 64 || --remaining < 0) {
      throw new GuidedError('Operation exceeds the nesting or field limit.')
    }
    if (typeof value === 'string') {
      charge(value, binary)
      if (XML_INVALID_RE.test(value)) {
        throw new GuidedError(
          `op "${op.op}": "${path}" contains characters XML 1.0 forbids (control chars like \\u000B or a lone surrogate) — ` +
            `strip them first (PDF-extracted text often carries \\u000B; replace it with \\n).`,
        )
      }
      return
    }
    if (Array.isArray(value)) {
      value.forEach((v, i) => walk(v, `${path}[${i}]`, depth + 1))
      return
    }
    if (value && typeof value === 'object' && !ArrayBuffer.isView(value)) {
      const parts = value === bundle?.parts || value === bundle?.chain?.parts
      for (const [k, v] of Object.entries(value)) {
        charge(k)
        walk(v, path ? `${path}.${k}` : k, depth + 1, parts)
      }
    }
  }
  for (const [k, v] of Object.entries(op)) {
    charge(k)
    walk(v, k, 0, picture && k === 'png')
  }
}

/** Numeric payloads written into XML attributes: NaN/Infinity would serialize verbatim. */
export function requireFinite(
  value: unknown,
  opName: string,
  field: string,
): asserts value is number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new GuidedError(`op "${opName}": "${field}" must be a finite number.`)
  }
}

const DATA_URL_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/bmp': 'bmp',
  'image/webp': 'webp',
  'image/tiff': 'tif',
  'video/mp4': 'mp4',
  'video/quicktime': 'mov',
  'video/webm': 'webm',
  'audio/mpeg': 'mp3',
  'audio/wav': 'wav',
  'audio/mp4': 'm4a',
}

/** File extension implied by a data URL's mime type, or null. */
export function dataUrlExt(value: unknown): string | null {
  if (typeof value !== 'string' || !value.startsWith('data:')) return null
  const semi = value.indexOf(';')
  const comma = value.indexOf(',')
  const end = semi > 0 && (comma < 0 || semi < comma) ? semi : comma
  if (end < 0) return null
  return DATA_URL_EXT[value.slice(5, end)] ?? null
}

/**
 * Media bytes arrive as Uint8Array from in-process callers, or as a base64 /
 * data-URL string from JSON surfaces — the AI tool channel cannot carry
 * binary, so without string support these ops are unreachable for the model.
 */
export function coerceBytes(value: unknown, opName: string, field: string): Uint8Array {
  if (value instanceof Uint8Array && value.length > 0) return value
  if (typeof value === 'string' && value) {
    const b64 = (value.startsWith('data:') ? value.slice(value.indexOf(',') + 1) : value).replace(
      /\s+/g,
      '',
    )
    if (/^[A-Za-z0-9+/]+={0,2}$/.test(b64)) {
      const buf = Buffer.from(b64, 'base64')
      if (buf.length > 0) return new Uint8Array(buf)
    }
  }
  throw new GuidedError(
    `op "${opName}" needs "${field}": image/media bytes (base64 string, data URL, or Uint8Array).`,
  )
}

export function validatePayload(op: Op): void {
  const error = call<string | undefined>('validatePayload', [op])
  if (error) throw new GuidedError(error)
}

export interface OpTarget {
  /** 0-based slide index, or the durable slide id ("s_<n>", from the part path — save never renames slide parts) */
  slide?: number | string
  /** master/layout part path ("ppt/slideMasters/slideMaster1.xml") — the op edits deck chrome instead of a slide */
  part?: string
  /** element id within the slide: the parse-time id or the durable id ("e_<guid8>" from a16:creationId, falling back to "e_<cNvPr id>" — both live in the file bytes and survive save→reopen/reparse) */
  el?: string
}

export interface Op {
  op: string
  target?: OpTarget
  [key: string]: unknown
}

/** One executed op with captured before/after — inverse ops derive from this. */
export interface OpRecord {
  op: Op
  before?: unknown
  after?: unknown
  /** ids minted by additive ops */
  created?: string[]
  /** Durable id of the slide the op acted on, stamped by the executor at apply
      time — post-txn consumers must use this, not target.slide: a numeric index
      drifts once a later structural op (delete/move/duplicate) shifts pages. */
  slideId?: string
}

export interface OpContext {
  opened: OpenedPptx
  /** Per-transaction parse cache for part-addressed (master/layout) targets. */
  parts: Map<string, Slide>
  /** Parts resolved during apply; the executor flushes these back to entries once per transaction. */
  touchedParts: Set<string>
  /** The ops come from an agent: text hidden from AI is not searched, rewritten or dropped (withhold-guard.ts). */
  withhold?: boolean
}

export interface OpDef {
  name: string
  /** Plan-time validation; throws GuidedError. Runs against the pre-transaction state. */
  validate(op: Op, ctx: OpContext): void
  /** Execution; mutates the model and returns the record. Throws GuidedError on failure. */
  apply(op: Op, ctx: OpContext): OpRecord
}

const REGISTRY = new Map<string, OpDef>()

export function register(def: OpDef): void {
  REGISTRY.set(def.name, def)
}

export function lookup(name: string): OpDef {
  const def = REGISTRY.get(name)
  if (!def) {
    throw new GuidedError(
      `unknown op "${name}". Supported ops: [${[...REGISTRY.keys()].join(', ')}].`,
    )
  }
  return def
}

export function opNames(): string[] {
  return [...REGISTRY.keys()]
}

// ── target resolution (guided) ──────────────────────────────────────────

function resolvePart(ctx: OpContext, op: Op, part: string): Slide {
  let slide = ctx.parts.get(part)
  if (!slide) {
    const known = listMasterParts(ctx.opened.archive)
    if (!known.some((p) => p.partPath === part)) {
      throw new GuidedError(
        `op "${op.op}": no master/layout part "${part}". Available: [${known.map((p) => p.partPath).join(', ')}].`,
      )
    }
    const parsed = parseMasterPart(ctx.opened.archive, part)
    if (!parsed) {
      throw new GuidedError(`op "${op.op}": part "${part}" could not be parsed.`)
    }
    slide = parsed
    ctx.parts.set(part, slide)
  }
  ctx.touchedParts.add(part)
  return slide
}

export interface ResolveOpts {
  types?: SlideElement['type'][]
  /** Ops that only mutate the slide model may opt in to master/layout part targets. */
  allowPart?: boolean
}

export function resolveSlide(
  ctx: OpContext,
  op: Op,
  opts: ResolveOpts = {},
): { index: number; slide: Slide } {
  const part = op.target?.part
  if (typeof part === 'string' && part) {
    if (!opts.allowPart) {
      throw new GuidedError(
        `op "${op.op}" cannot target a master/layout part — address a slide via target.slide.`,
      )
    }
    return { index: -1, slide: resolvePart(ctx, op, part) }
  }
  const ref = op.target?.slide
  const slides = ctx.opened.deck.slides
  const index = call<number | string>('resolveSlide', [
    { op: op.op, id: ref },
    slides.map((s) => s.path),
  ])
  if (typeof index === 'string') throw new GuidedError(index)
  return { index, slide: slides[index]! }
}

export function resolveElement(
  ctx: OpContext,
  op: Op,
  opts: ResolveOpts = {},
): { index: number; slide: Slide; el: SlideElement } {
  const { index, slide } = resolveSlide(ctx, op, opts)
  const where = op.target?.part ? `part "${op.target.part}"` : `slide ${index}`
  const i = call<number | string>('resolveElement', [
    { op: op.op, id: op.target?.el, where, types: opts.types },
    slide.elements.map(identity),
  ])
  if (typeof i === 'string') throw new GuidedError(i)
  return { index, slide, el: slide.elements[i]! }
}

// Only the identity fields cross the boundary. Return the original host
// object so engine writes retain the editor's object identity.
function identity(el: SlideElement) {
  return {
    id: el.id,
    type: el.type,
    nvId: (el as { nvId?: string | number }).nvId,
    xml: el.anchor?.originalXml,
  }
}

export function resolveGroup(op: Op, slideIdx: number, groups: SlideElement[]): string {
  const i = call<number | string>('resolveElement', [
    { op: op.op, id: op.group, where: `slide ${slideIdx}`, group: true },
    groups.map(identity),
  ])
  if (typeof i === 'string') throw new GuidedError(i)
  return groups[i]!.id
}

export function resolveGroupChildId(slide: Slide, groupId: string, ref: string): string {
  const group = slide.elements.find((x) => x.id === groupId && x.type === 'group')
  if (group?.type !== 'group') return ref
  return call('resolveChild', [identity(group), group.children.map(identity), ref])
}

/** A `link` value: url / slide / named show action, or null to remove. */
export function requireLinkTarget(opName: string, link: unknown, field = 'link'): void {
  const error = call<string | undefined>('validateLink', [{ name: opName, link, field }])
  if (error) throw new GuidedError(error)
}
