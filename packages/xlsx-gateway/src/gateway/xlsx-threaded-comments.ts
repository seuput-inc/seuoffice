/// Keeps `xl/threadedComments/*.xml` in step with a note rewrite. Excel
/// stores a modern comment twice: the thread part holds the real text and
/// the legacy comments part only mirrors it behind a "[Threaded comment]"
/// notice. Rewriting the mirror alone leaves Excel showing the stale thread.

import { decodeXlsxEscapes } from './xlsx-escapes'

export interface LegacyCommentEntry {
  readonly author: string
  readonly text: string
}

export interface SheetThreadReply {
  readonly id: string
  readonly personId: string
  readonly author: string
  readonly dT: string
  readonly text: string
}

/// A threaded (modern) comment: the root's identity plus its replies. The
/// root text travels in the note's `text`.
export interface SheetThread {
  readonly id: string
  readonly personId: string
  readonly author: string
  readonly dT: string
  readonly done: boolean
  readonly replies: readonly SheetThreadReply[]
}

function unescapeXml(value: string): string {
  return value
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#(\d+);/g, (_, code: string) => String.fromCodePoint(Number(code)))
    .replace(/&#x([0-9a-fA-F]+);/g, (_, code: string) => String.fromCodePoint(parseInt(code, 16)))
    .replace(/&amp;/g, '&')
}

function attribute(tag: string, name: string): string | null {
  const found = new RegExp(`\\s${name}="([^"]*)"`).exec(tag)
  return found ? unescapeXml(found[1]!) : null
}

/// Stable person GUID derived from the display name, so the same user maps
/// to one `<person>` across sessions without storing anything (FNV-1a over
/// four seeds, laid out as a braced GUID like Excel's).
export function personIdFor(displayName: string): string {
  const words: string[] = []
  for (let seed = 0; seed < 4; seed += 1) {
    let hash = (0x811c9dc5 ^ (seed * 0x9e3779b9)) >>> 0
    for (const char of `${seed}:${displayName}`) {
      hash ^= char.codePointAt(0)!
      hash = Math.imul(hash, 0x01000193) >>> 0
    }
    words.push(hash.toString(16).padStart(8, '0').toUpperCase())
  }
  const hex = words.join('')
  return `{${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}}`
}

/// Legacy `<comment>` entries keyed by cell reference, so the untouched
/// mirror of a thread (author `tc={id}`, notice text) survives the rewrite.
export function parseLegacyComments(commentsXml: string): Map<string, LegacyCommentEntry> {
  const authors = [...commentsXml.matchAll(/<author>([\s\S]*?)<\/author>/g)].map((match) =>
    decodeXlsxEscapes(unescapeXml(match[1]!)),
  )
  const entries = new Map<string, LegacyCommentEntry>()
  for (const match of commentsXml.matchAll(/<comment\b([^>]*)>([\s\S]*?)<\/comment>/g)) {
    const ref = attribute(match[1]!, 'ref')
    if (ref === null) continue
    const authorId = Number(attribute(match[1]!, 'authorId') ?? -1)
    const text = [...match[2]!.matchAll(/<t\b[^>]*>([\s\S]*?)<\/t>/g)]
      .map((part) => decodeXlsxEscapes(unescapeXml(part[1]!)))
      .join('')
    entries.set(ref, { author: authors[authorId] ?? '', text })
  }
  return entries
}
